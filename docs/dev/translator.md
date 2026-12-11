# Translator Module Design

## 概述

Translator 模块提供翻译服务，支持多个翻译提供商（DeepLX、LLM、Tencent），实现多提供商负载均衡、健康阈值、失败重试和速率限制，并在同步接口内部管理 Tokio 异步运行时。

## 设计目的

1. **多提供商支持**：集成多个翻译服务，提高可用性和灵活性
2. **负载均衡**：在多个提供商之间轮询分配请求
3. **失败重试/故障转移**：自动重试失败请求，并在提供商不可用时切换
4. **速率限制**：遵守 API 速率限制，避免被封禁
5. **并发处理**：按字符限额分批并发翻译

## 核心组件

### 1. Translator Trait

**位置**：`src/translator/trait.rs`

**职责**：
- 定义翻译器接口
- 提供统一的批量/单条翻译方法

**关键方法**：
```rust
#[async_trait]
pub trait Translator: Send + Sync {
    async fn translate(
        &self,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
    ) -> Result<Vec<String>>;

    async fn translate_single(
        &self,
        text: &str,
        source_lang: &str,
        target_lang: &str,
    ) -> Result<String>;

    fn name(&self) -> &str;
    async fn is_available(&self) -> bool;
    fn supported_source_langs(&self) -> Vec<&str>;
    fn supported_target_langs(&self) -> Vec<&str>;
    fn max_input_chars(&self) -> usize;

    fn can_handle(&self, text_len: usize) -> bool {
        let max = self.max_input_chars();
        max == 0 || text_len <= max
    }

    async fn close(&self) -> Result<()> { Ok(()) }
    fn set_reporter(&mut self, reporter: Arc<dyn Reporter>);
    fn reporter(&self) -> Option<Arc<dyn Reporter>>;
}
```

### 2. TranslatorImpl

**职责**：
- 静态分发翻译器实现，避免 `dyn` 开销

```rust
pub enum TranslatorImpl {
    DeepLX(DeepLXTranslator),
    LLM(MultiProviderTranslator),
    Tencent(TencentTranslator),
}

impl Translator for TranslatorImpl {
    async fn translate(
        &self,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
    ) -> Result<Vec<String>> {
        match self {
            Self::DeepLX(t) => t.translate(texts, source_lang, target_lang).await,
            Self::LLM(t) => t.translate(texts, source_lang, target_lang).await,
            Self::Tencent(t) => t.translate(texts, source_lang, target_lang).await,
        }
    }
}
```

同时提供 `ProviderType`（`deeplx` / `llm` / `tencent`）与
`TranslatorImpl::from_config(TranslatorConfig)`。

### 3. BatchTranslator

**位置**：`src/translator/batch.rs`

**职责**：
- 批量翻译协调器
- 多提供商轮询与故障转移
- 速率限制、并发控制、字符限额拆分
- 格式占位符保护（`FormatGuard`）
- 提供商统计上报

**关键结构**：
```rust
pub struct BatchTranslator {
    translators: Vec<TranslatorEntry>,
    current_index: AtomicU64,
    rate_limiter: Arc<RwLock<Option<RateLimiter<...>>>>,
    semaphore: Arc<Semaphore>,
    max_retries: usize,
    limit_policy: LimitPolicy,
    shared_stats: Option<Arc<SharedStats>>,
    batch_size: usize,
}
```

`TranslatorEntry` 维护健康状态与连续失败计数：
- 连续失败达到 `BatchOptions.failure_threshold` 后标记不可用
- 成功调用后恢复健康

**构造方式**：
- `BatchTranslator::new(translators, options)`
- `BatchTranslator::new_with_stats(translators, options, shared_stats)`
- `create_batch_translator(...)` 便捷函数

**关键选项**（`BatchOptions`）：
```rust
pub struct BatchOptions {
    pub rate_limit: u32,              // 默认 10
    pub workers: usize,               // 默认 5
    pub max_retries: usize,           // 默认 3
    pub limit_policy: Option<LimitPolicy>,
    pub batch_size: usize,            // 默认 50
    pub health_check_enabled: bool,   // 默认 true
    pub failure_threshold: u32,       // 默认 3
}
```

**负载均衡策略**：
- 健康提供商之间简单轮询（`current_index`）
- 全部不可用时返回错误，由上层决定是否中止

### 4. DeepLXTranslator

**位置**：`src/translator/deeplx.rs`

**职责**：
- DeepLX 翻译服务实现（基于 DeepL 的免费/自建服务）

**配置**（`src/translator/common.rs`）：
```rust
pub struct DeepLXConfig {
    pub api_url: String,
    pub api_key: Option<String>,
    pub proxy_url: Option<String>,
    pub max_retries: usize,
}
```

DeepLX 同时提供 `default_limit_policy()`，用于批量拆分和速率限制。

### 5. MultiProviderTranslator

**位置**：`src/translator/llm/`

**职责**：
- LLM 多提供商翻译器
- 按容量与速率在多个模型/端点之间路由
- 提供商健康阈值与自动故障转移

**关键结构**：
```rust
pub struct MultiProviderTranslator {
    router: ProviderRouter,
    max_retries: usize,
    reporter: Option<Arc<dyn Reporter>>,
}
```

**选择策略**（`src/translator/llm/routing.rs`）：
```rust
pub enum SelectionStrategy {
    RoundRobin,
    RateBasedRandom,                 // 按 rate_limit 加权随机
    #[default]
    SmoothRateBasedRoundRobin,      // 按 rate_limit 平滑加权轮询
}
```

**路由规则**：
1. 短文本（低于容量阈值）：在所有健康提供商之间分发
2. 长文本：仅在 `max_tokens` 容量足够的提供商之间分发
3. 不健康提供商被排除

### 6. TencentTranslator

**位置**：`src/translator/tencent.rs`

**职责**：
- 腾讯云机器翻译实现
- 支持术语库、句子库和未翻译文本模式

**配置**（`src/translator/common.rs`）：
```rust
pub struct TencentConfig {
    pub secret_id: String,
    pub secret_key: String,
    pub region: String,
    pub endpoint: String,
    pub project_id: i64,
    pub proxy_url: Option<String>,
    pub timeout: u64,
    pub max_retries: usize,
    pub untranslated_text: Vec<String>,
    pub term_repo_id_list: Vec<String>,
    pub sent_repo_id_list: Vec<String>,
}
```

### 7. TranslationService

**位置**：`src/translator/service.rs`

**职责**：
- 同步翻译服务
- 在内部持有专用 Tokio Runtime，对外暴露同步 API

**关键结构**：
```rust
pub struct TranslationService {
    runtime: tokio::runtime::Runtime,
    batch_translator: Option<Arc<BatchTranslator>>,
    translator: Option<Arc<TranslatorImpl>>,
}
```

**主要 API**（全部为同步方法）：
```rust
impl TranslationService {
    pub fn new(config: TranslatorConfig) -> Result<Self>;
    pub fn with_batch_translator(batch_translator: Arc<BatchTranslator>) -> Result<Self>;
    pub fn runtime(&self) -> &tokio::runtime::Runtime;

    pub fn translate_batch(
        &self,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
    ) -> Result<Vec<String>>;

    pub fn translate_batch_with_result(
        &self,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
    ) -> Result<BatchResult>;

    pub fn translate_single(
        &self,
        text: &str,
        source_lang: &str,
        target_lang: &str,
    ) -> Result<String>;

    pub fn is_available(&self) -> bool;
    pub fn name(&self) -> String;
    pub fn max_input_chars(&self) -> usize;
    pub fn can_handle(&self, text_len: usize) -> bool;
}
```

> 当前实现**没有** `translate_units` 方法；工作流在 `FileProcessor` 中直接调用
> `translate_batch_with_result` 并回填 `TranslationUnit.translated`。

## 技术选型

### HTTP 客户端
- **reqwest**：异步 HTTP 客户端（连接池、代理、TLS）

### 速率限制
- **governor**：令牌桶速率限制（`RateLimiter<NotKeyed>`）

### 并发控制
- **Tokio Semaphore**：限制同时在途的请求数（`BatchOptions.workers`）

### 重试逻辑
- **自定义重试**：`max_retries` + 提供商切换；失败后延迟再试

### 异步隔离
- **Tokio Runtime**：`TranslationService` 内部 `block_on`，对上提供同步接口

## 关键设计要点

### 1. 批量处理

- 按 `LimitPolicy.max_char_count` / `split_max_chars` 将文本拆分为请求块
- 单条超长文本会按字符限额切分，翻译后再按顺序拼接
- `batch_size` 控制每个上游请求携带的文本条数
- `FormatGuard` 在提交前保护 `%s`、`{}`、`${...}` 等格式占位符，避免翻译破坏格式

```rust
pub struct LimitPolicy {
    pub rate_limit: u32,
    pub max_char_count: usize,
    pub split_max_chars: usize,
}

impl LimitPolicy {
    pub fn from_char_count(max_char_count: usize) -> Self;
    pub fn from_token_count(max_tokens: usize) -> Self;
}
```

### 2. 速率限制

```rust
let quota = Quota::per_second(NonZeroU32::new(rate_limit.max(1)).unwrap());
let limiter = RateLimiter::direct(quota);
limiter.until_ready().await;
```

`set_rate_limit` 可在运行时替换 limiter，`0` 表示关闭限速。

### 3. 健康检查

```rust
impl TranslatorEntry {
    fn is_healthy(&self) -> bool;
    fn mark_healthy(&self);
    fn mark_unhealthy(&self);
}
```

- `health_check_enabled = false` 时不因失败禁用提供商
- 失败计数达到 `failure_threshold` 后标记不可用
- 成功调用清零失败计数

### 4. 提供商选择

```rust
fn select_healthy_translator(&self) -> Option<&TranslatorEntry> {
    // 在健康提供商之间轮询
    let healthy = self.translators.iter().filter(|t| t.is_healthy()).collect::<Vec<_>>();
    if healthy.is_empty() {
        return None;
    }
    let index = self.current_index.fetch_add(1, Ordering::Relaxed) as usize % healthy.len();
    Some(healthy[index])
}
```

### 5. 错误处理

翻译失败最终映射到统一的 `TranslateError`（见 `src/core/error.rs`），
批量结果中通过 `BatchResult.errors` 保留每个失败单元的详细信息：

```rust
pub struct BatchResult {
    pub total_count: usize,
    pub success_count: usize,
    pub failed_count: usize,
    pub results: Vec<TranslateResponse>,
    pub errors: Vec<String>,
    pub processing_time: u64,
    pub total_chars: usize,
    pub total_tokens: u64,
    pub average_latency_ms: f64,
    pub total_batches: usize,   // 实际上游 API 调用批次数
}
```

### 6. 统计收集

`BatchTranslator` 在每次上游调用后上报：
- `SharedStats::record_translator_call(translator_type, latency_ms, success, chars)`
- LLM 路径同时上报 `record_llm_provider_call(provider_id, provider_name, model, ...)`

`FileProcessor` 使用 `BatchResult.total_batches` 作为真实 API 调用次数。

## 使用示例

### 创建翻译服务

```rust
use codebase_translate::config::ConfigLoader;
use codebase_translate::translator::create_translation_service;

let (global_config, project_config) = ConfigLoader::new()
    .with_project_search_root("./my-project")
    .load()?;

let service = create_translation_service(&global_config, &project_config)?;
```

### 批量翻译（同步）

```rust
let texts = vec![
    "Hello, world!".to_string(),
    "How are you?".to_string(),
];

let translations = service.translate_batch(&texts, "en", "zh")?;
```

### 带完整结果

```rust
use codebase_translate::translator::common::BatchResult;

let result: BatchResult = service.translate_batch_with_result(&texts, "auto", "zh")?;
if result.failed_count > 0 {
    eprintln!("失败 {} 条: {:?}", result.failed_count, result.errors);
}
```

### 单条翻译

```rust
let translated = service.translate_single("Hello", "en", "zh")?;
```

## 性能考量

1. **并发控制**：
   - 信号量限制在途请求数
   - 避免过多连接
2. **批量优化**：
   - 按字符数分组，减少 API 调用
   - `total_batches` 反映真实请求数
3. **连接池**：
   - `reqwest::Client` 复用 HTTP 连接
4. **内存效率**：
   - 文本按需克隆/切片
   - 统计通过 `Arc` 共享

## 扩展性

1. **新的提供商**：Google Translate、Microsoft Translator、自定义 API
2. **高级策略**：基于成本/质量的选择、A/B 测试
3. **缓存增强**：翻译结果缓存、分布式缓存
4. **监控和告警**：性能监控、错误率监控、自动告警