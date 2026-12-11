# Workflow Module Design

## 概述

Workflow 模块提供翻译工作流的编排和执行，协调扫描、解析、翻译、写入、缓存与统计等模块，实现端到端的翻译流程。

## 设计目的

1. **流程编排**：协调各模块，完成扫描到写回的完整流程
2. **错误处理**：单文件失败不中断整体流程，统一汇总失败统计
3. **进度跟踪**：向 Reporter 上报文件总数、进度与错误
4. **并发控制**：按项目并发配置与写入并发上限控制文件级并行

## 核心组件

### 1. TranslationWorkflow

**位置**：`src/workflow/executor.rs`

**职责**：
- 工作流执行器
- 扫描文件、构建组件、逐文件处理并汇总统计

**关键字段**：
```rust
pub struct TranslationWorkflow {
    global_config: GlobalConfig,
    project_config: ProjectConfig,
    workflow_config: WorkflowConfig,
    reporter: Option<Arc<dyn Reporter>>,
}
```

**构造与执行**：
```rust
impl TranslationWorkflow {
    pub fn new(
        global_config: GlobalConfig,
        project_config: ProjectConfig,
        workflow_config: WorkflowConfig,
    ) -> Self;

    pub fn from_configs_with_path(
        global_config: GlobalConfig,
        project_config: ProjectConfig,
        root_path: impl Into<String>,
    ) -> Self;

    pub fn with_reporter(mut self, reporter: Arc<dyn Reporter>) -> Self;

    pub fn execute(&self) -> Result<WorkflowResult>;   // 同步方法
}
```

**执行流程**：
1. 使用 `FSScanner` 扫描 `root_path`（include/exclude/gitignore 来自 `WorkflowConfig`）
2. `reporter.report_total_files(files.len())`
3. 通过 `WorkflowBuilder::new(global, project, root).build_with_reporter()` 构建组件
4. 文件为空时直接 `stats.finalize()` 并返回
5. 构建 `FileProcessor` 并启用延迟缓存（`with_deferred_cache`）
6. 按 `min(workflow.concurrency, writer.max_concurrent_writes)` 决定是否用 Rayon 线程池并行
7. 逐结果合并 `TranslationStats`，上报进度；失败文件记录错误并继续
8. `cache.flush()` 一次性落盘缓存
9. 合并 `SharedStats` 中的 translator / LLM provider 统计
10. `stats.finalize()`、`reporter.finalize(&stats)`
11. `success = failed_files == 0 && stats.failed_files == 0`

> `execute` 不是 `async fn`。异步翻译/写入由 `TranslationService` 内部 Runtime
> 和 `FileWriter` 的 async API 承担，工作流本身是同步调度层。

### 2. WorkflowBuilder

**位置**：`src/workflow/builder.rs`

**职责**：
- 组装工作流所需的全部组件
- 校验/警告不支持的 include 扩展名

**关键结构**：
```rust
pub struct WorkflowBuilder {
    global_config: GlobalConfig,
    project_config: ProjectConfig,
    root_path: String,
    reporter: Option<Arc<dyn Reporter>>,
}

pub struct WorkflowComponents {
    pub cache: DirectoryCache,
    pub translator: crate::translator::service::TranslationService,
    pub parser: crate::parser::ParserCoordinator,
    pub writer: crate::writer::FileWriter,
    pub detector: Detector,
    pub encoder: Encoder,
    pub shared_stats: Arc<SharedStats>,
}
```

**关键 API**：
```rust
impl WorkflowBuilder {
    pub fn new(
        global_config: GlobalConfig,
        project_config: ProjectConfig,
        root_path: impl Into<String>,
    ) -> Self;

    pub fn with_reporter(mut self, reporter: Arc<dyn Reporter>) -> Self;
    pub fn build(&self) -> Result<WorkflowComponents>;
    pub fn build_with_reporter(&self) -> Result<(WorkflowComponents, Arc<dyn Reporter>)>;

    pub fn global_config(&self) -> &GlobalConfig;
    pub fn project_config(&self) -> &ProjectConfig;
    pub fn root_path(&self) -> &str;
    pub fn reporter(&self) -> Option<&Arc<dyn Reporter>>;
}
```

**组件来源**：
- `cache`：`CacheFactory::create_directory(&project.cache, root_path)`
- `translator`：`create_translation_service_with_stats(...)`
- `parser`：`ParserFactory::create(&project_config)`
- `writer`：`WriterFactory::from_project_config(&project_config, Some(root_path))`
- `detector` / `encoder`：按 `project.encoding` 构建
- `shared_stats`：`Arc<SharedStats>`

### 3. FileProcessor

**位置**：`src/workflow/file_processor.rs`

**职责**：
- 单文件处理：大小/二进制检查、缓存、编码、解析、翻译、写回、缓存提交

**关键结构**：
```rust
pub struct FileProcessor<'a> {
    cache: &'a DirectoryCache,
    translator: &'a TranslationService,
    parser: &'a ParserCoordinator,
    writer: &'a FileWriter,
    detector: &'a Detector,
    encoder: &'a Encoder,
    project_config: &'a ProjectConfig,
    reporter: Option<Arc<dyn Reporter>>,
    defer_cache: bool,
}
```

**关键 API**：
```rust
impl<'a> FileProcessor<'a> {
    pub fn new(
        cache: &'a DirectoryCache,
        translator: &'a TranslationService,
        parser: &'a ParserCoordinator,
        writer: &'a FileWriter,
        detector: &'a Detector,
        encoder: &'a Encoder,
        project_config: &'a ProjectConfig,
        reporter: Option<Arc<dyn Reporter>>,
    ) -> Self;

    pub fn with_deferred_cache(mut self) -> Self;

    pub fn process(
        &self,
        file_path: &Path,
        modified_time: i64,
    ) -> Result<FileProcessResult>;   // 同步方法
}
```

**单文件流程**：
1. **大小限制**：超过 `project.limits.max_file_size` 直接跳过
2. **二进制嗅探**：`core::binary::is_likely_binary` 命中则跳过
3. **缓存检查**：计算文件哈希与配置哈希，`is_valid(mtime) && is_translated` 命中则跳过
4. **扩展名支持**：`parser.can_parse(path)` 不支持则跳过
5. **编码检测**：非 UTF-8 时通过 `encoder.to_utf8` 转换
6. **解析**：`parser.parse_file(&File)` 得到 `TranslationUnit`
7. **过滤**：解析阶段已通过 `ContentFilter` 过滤；`should_translate=false` 的单元不送翻译
8. **空内容处理**：全部为空/过滤时保存缓存并返回
9. **翻译**：`translator.translate_batch_with_result(...)`，回填 `unit.translated`
10. **写回**：`writer.write(&file, &units)`（预览模式只打印）
11. **缓存提交**：仅在内容实际落盘后，以**写回后**文件哈希与 mtime 保存缓存
12. **延迟缓存**：`defer_cache=true` 时调用 `cache.set_deferred`，由工作流统一 `flush`

### 4. WorkflowConfig

**位置**：`src/workflow/executor.rs`

**关键字段**：
```rust
pub struct WorkflowConfig {
    pub root_path: String,
    pub include_patterns: Vec<String>,
    pub exclude_patterns: Vec<String>,
    pub follow_symlinks: bool,
    pub respect_gitignore: bool,
    pub gitignore_patterns: Vec<String>,
    pub concurrency: usize,
}
```

**默认值**：
- `root_path = "."`
- `include_patterns = ["**/*"]`
- `exclude_patterns = []`
- `follow_symlinks = false`
- `respect_gitignore = true`
- `concurrency = 1`

`From<&ProjectConfig>` 从项目配置派生 include/exclude/gitignore/concurrency。

> 工作流配置不保存 `source_lang` / `target_lang` / `max_retries`；
> 语言来自 `ProjectConfig.translate`，重试由 `BatchOptions` 控制。

### 5. WorkflowResult

**关键字段**：
```rust
pub struct WorkflowResult {
    pub success: bool,
    pub stats: TranslationStats,
    pub files_processed: usize,
    pub failed_files: usize,
    pub duration_secs: f64,
}
```

> 当前结果**不包含** `report: String`；报告通过 Reporter 生成。

### 6. FileProcessResult

**位置**：`src/workflow/file_processor.rs`

**类型**：结构体（不是枚举）

```rust
pub struct FileProcessResult {
    pub total_units: usize,
    pub translated_units: usize,
    pub cached_files: usize,
    pub skipped_units: usize,
    pub errors: usize,
    pub was_written: bool,
    pub api_calls: usize,
    pub cache_misses: usize,
}
```

提供：
- `merge(&mut self, other: &FileProcessResult)`
- `From<FileProcessResult> for TranslationStats`（工作流用它合并统计）

## 技术选型

### 异步运行时
- **Tokio**：翻译请求与文件写入的异步执行
- 工作流通过 `TranslationService::runtime()` 复用同一 Runtime，避免逐文件新建

### 并发控制
- **Rayon**：文件级并行（`par_iter` + 固定线程池）
- **Tokio Semaphore**：翻译请求并发限制（在 Translator 模块）

### 错误处理
- **thiserror**：`TranslateError`
- **Result<T, E>**：显式错误传播
- 单文件失败只影响该文件，工作流继续执行

## 关键设计要点

### 1. 工作流阶段

```
扫描文件
  → 构建组件（缓存/翻译/解析/写入/编码）
  → 逐文件：
      大小限制 → 二进制嗅探 → 缓存检查 → 扩展名检查
      → 编码检测/转换 → 解析/过滤 → 翻译 → 写回 → 缓存提交
  → flush 缓存 → 合并统计 → finalize → 生成/打印报告
```

### 2. 并发策略

```rust
let concurrency = self.workflow_config.concurrency
    .max(1)
    .min(self.project_config.writer.max_concurrent_writes.max(1));

let file_results = if concurrency > 1 && files.len() > 1 {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(concurrency)
        .build()?;
    pool.install(|| files.par_iter().map(&process_entry).collect::<Vec<_>>())
} else {
    files.iter().map(process_entry).collect::<Vec<_>>()
};
```

**要点**：
- 并发上限同时受 `translate.concurrency` 与 `writer.max_concurrent_writes` 约束
- 串行路径不需要线程池

### 3. 错误恢复

- 单个文件 `process` 返回 `Err` 时，工作流记录错误、累加失败计数并继续
- 文件内部对缓存写入失败采用“记录警告、继续流程”的策略
- 只要存在失败文件，最终 `success=false`

### 4. 进度跟踪

```rust
if let Some(ref reporter) = self.reporter {
    reporter.report_progress(idx + 1, files.len());
}
```

文件级进度按完成顺序上报；错误额外调用 `reporter.report_error`。

### 5. 资源清理

- `WorkflowComponents` 持有 `DirectoryCache`，工作流结束时调用 `flush`
- `TranslationService` 的 `Drop` 会 `block_on` 关闭翻译器
- 不依赖 `tokio::spawn` 做清理，避免 Runtime 已退出时丢任务

### 6. 配置验证

- 根路径、include/exclude、并发在扫描/构建阶段由各组件校验
- `ParserFactory` 会检查不支持的文件扩展名并发出警告
- 语言/提供商/日志配置由 `ConfigLoader` 在加载阶段校验

## 使用示例

### 构建并执行工作流

```rust
use std::sync::Arc;
use codebase_translate::config::ConfigLoader;
use codebase_translate::reporter::create_reporter;
use codebase_translate::workflow::{TranslationWorkflow, WorkflowBuilder};

let (global_config, project_config) = ConfigLoader::new()
    .with_project_search_root("/workspace/my-project")
    .load()?;

// 方式一：先构建组件（可单独复用/检查）
let builder = WorkflowBuilder::new(
    global_config.clone(),
    project_config.clone(),
    "/workspace/my-project",
);
let components = builder.build()?;
let _ = (&components.parser, &components.writer);

// 方式二：直接运行工作流
let reporter = create_reporter();
let workflow = TranslationWorkflow::from_configs_with_path(
    global_config,
    project_config,
    "/workspace/my-project",
).with_reporter(reporter);

let result = workflow.execute()?;
println!(
    "success={}, processed={}, failed={}, duration={:.2}s",
    result.success, result.files_processed, result.failed_files, result.duration_secs
);
```

### 自定义工作流配置

```rust
use codebase_translate::workflow::{TranslationWorkflow, WorkflowConfig};

let config = WorkflowConfig {
    root_path: "/workspace".to_string(),
    include_patterns: vec!["**/*.rs".to_string()],
    exclude_patterns: vec!["**/target/**".to_string()],
    follow_symlinks: false,
    respect_gitignore: true,
    gitignore_patterns: vec![],
    concurrency: 4,
};

let workflow = TranslationWorkflow::new(global_config, project_config, config);
let result = workflow.execute()?;
```

## 性能考量

1. **并发优化**：
   - 文件级并行受写入并发上限约束
   - 翻译请求由 Translator 模块信号量限流
2. **I/O 优化**：
   - 缓存延迟写入，工作流结束统一 flush
   - 写回使用原子重命名
3. **内存优化**：
   - 单文件处理完成后释放文件内容
   - 统计通过 `Arc<SharedStats>` 共享
4. **错误处理**：
   - 单文件失败不拖垮整体
   - 失败详情进入统计与报告

## 扩展性

1. **新的工作流阶段**：预处理（格式化）、后处理（修复）、验证（编译检查）
2. **高级并发**：动态并发调整、基于负载的调度、优先级队列
3. **插件系统**：自定义处理器、中间件、钩子
4. **分布式执行**：多机器协作、任务分发、结果聚合