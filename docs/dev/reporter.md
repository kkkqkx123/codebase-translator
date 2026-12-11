# Reporter Module Design

## 概述

Reporter 模块提供进度跟踪和统计报告功能，支持文本与 JSON 报告格式，实时显示翻译进度，并收集文件、翻译单元、API 调用与提供商级别的统计信息。

## 设计目的

1. **进度跟踪**：实时显示翻译进度，提供用户反馈
2. **统计收集**：收集文件数、单元数、API 调用、缓存命中与提供商延迟等统计
3. **多格式报告**：支持文本和 JSON 格式输出
4. **错误记录**：记录错误和跳过的文件，便于问题排查

## 核心组件

### 1. Reporter Trait

**位置**：`src/reporter/trait.rs`

**职责**：
- 定义报告器接口
- 提供统一的进度、事件与报告方法

**关键方法**：
```rust
pub trait Reporter: Send + Sync {
    // 进度跟踪（默认实现只做日志/进度更新）
    fn report_total_files(&self, count: usize);
    fn report_file(&self, path: &Path, units: usize);
    fn report_progress(&self, current: usize, total: usize);

    // 事件记录
    fn report_error(&self, path: &Path, error: &TranslateError);
    fn report_skipped(&self, path: &Path);
    fn report_api_call(&self, count: usize);
    fn report_cache_hit(&self);
    fn report_cache_miss(&self);

    // 提供商统计
    fn report_translator_call(
        &self,
        translator_type: &str,
        latency_ms: u64,
        success: bool,
        chars: usize,
    );

    fn report_llm_provider_call(
        &self,
        provider_id: &str,
        provider_name: &str,
        model: &str,
        latency_ms: u64,
        success: bool,
        chars: usize,
    );

    // 报告生成
    fn final_report(
        &self,
        stats: &TranslationStats,
        format: ReportFormat,
    ) -> Result<String, TranslateError>;

    fn save_report(
        &self,
        path: &Path,
        stats: &TranslationStats,
        format: ReportFormat,
    ) -> Result<(), TranslateError>;

    fn save_report_with_template(
        &self,
        dir: &Path,
        template: &str,
        stats: &TranslationStats,
        format: ReportFormat,
    ) -> Result<PathBuf, TranslateError>;

    // 查询
    fn get_stats(&self) -> Option<TranslationStats>;
    fn has_errors(&self) -> bool;
    fn get_progress(&self) -> f64;

    // 完成
    fn finalize(&self, stats: &TranslationStats);
}
```

### 2. TranslationStats

**位置**：`src/reporter/stats/translation.rs`

**职责**：
- 收集一次运行的全部统计信息
- 可序列化为 JSON 报告

**关键字段**：
```rust
pub struct TranslationStats {
    pub start_time: DateTime<Utc>,
    pub end_time: Option<DateTime<Utc>>,
    pub total_files: usize,
    pub processed_files: usize,
    pub skipped_files: usize,
    pub failed_files: usize,
    pub total_units: usize,
    pub translated_units: usize,
    pub api_call_count: usize,
    pub error_count: usize,
    pub cache_hit_count: usize,
    pub cache_miss_count: usize,
    pub errors: Vec<ErrorRecord>,
    pub total_duration_ms: u64,
    pub avg_speed_files_per_sec: f64,
    pub translator_stats: HashMap<String, TranslatorStats>,
    pub llm_provider_stats: HashMap<String, LLMProviderStats>,
}
```

**重要变化**：
- 字段是普通 `usize` / `Vec` / `HashMap`，**不是** `AtomicUsize`
- 线程安全由外层 `SharedStats` 的 `Arc<RwLock<TranslationStats>>` 保证
- 记录方法：`record_processed`、`record_skipped`、`record_failed`、`record_total_files`、
  `record_units`、`record_translated`、`record_api_call`、`record_cache_hit`、
  `record_cache_miss`、`record_translator_call`、`record_llm_provider_call`
- `finalize` 填充 `end_time`、`total_duration_ms`、`avg_speed_files_per_sec`
- `merge(&other)` 合并另一个统计对象

**线程安全包装**：
```rust
pub struct SharedStats {
    inner: Arc<RwLock<TranslationStats>>,
}

impl SharedStats {
    pub fn new() -> Self;
    pub fn record_processed(&self);
    pub fn record_skipped(&self);
    pub fn record_failed(&self, file_path: &str, error: &str);
    pub fn record_total_files(&self, count: usize);
    pub fn record_units(&self, count: usize);
    pub fn record_translated(&self, count: usize);
    pub fn record_api_call(&self, count: usize);
    pub fn record_cache_hit(&self);
    pub fn record_cache_miss(&self);
    pub fn finalize(&self);
    pub fn has_errors(&self) -> bool;
    pub fn get_stats(&self) -> TranslationStats;
    pub fn reset(&self);
}
```

### 3. DefaultReporter

**位置**：`src/reporter/default.rs`

**职责**：
- 默认报告器实现
- 组合进度跟踪、事件日志与报告生成器

**关键结构**：
```rust
pub struct DefaultReporter {
    progress_tracker: ProgressTracker,
    event_logger: EventLogger,
    report_generator: DefaultReportGenerator,
    shared_stats: Option<Arc<SharedStats>>,
    final_stats: Arc<RwLock<Option<TranslationStats>>>,
}
```

**构造方式**：
```rust
DefaultReporter::new()
DefaultReporter::with_shared_stats(Arc<SharedStats>)
create_reporter() -> Arc<dyn Reporter>
create_reporter_with_stats(Arc<SharedStats>) -> Arc<dyn Reporter>
```

**行为**：
- `report_*` 方法同时写事件日志；若绑定了 `SharedStats`，还会更新统计
- `finalize` 保存最终统计供 `get_stats` 返回
- 报告生成委托给 `DefaultReportGenerator`

### 4. ProgressTracker

**位置**：`src/reporter/progress.rs`

**职责**：
- 跟踪翻译进度
- 计算进度百分比

**关键 API**：
```rust
pub struct ProgressTracker {
    total_files: AtomicUsize,
    processed_files: AtomicUsize,
}

impl ProgressTracker {
    pub fn new() -> Self;
    pub fn set_total(&self, total: usize);
    pub fn update(&self, current: usize);   // 设置已处理数量（不是增量）
    pub fn get_total(&self) -> usize;
    pub fn get_current(&self) -> usize;
    pub fn get_percentage(&self) -> f64;    // 0.0 - 100.0
    pub fn reset(&self);
}
```

**进度计算**：
```rust
if total == 0 {
    0.0
} else {
    (current as f64 / total as f64) * 100.0
}
```

### 5. EventLogger

**位置**：`src/reporter/logger.rs`

**职责**：
- 以 `tracing` 事件记录分类日志
- 自身不保存事件集合

**关键 API**：
```rust
pub struct EventLogger;

impl EventLogger {
    pub fn new() -> Self;
    pub fn log_total_files(&self, count: usize);
    pub fn log_file_processed(&self, path: &Path, units: usize);
    pub fn log_progress(&self, current: usize, total: usize);
    pub fn log_error(&self, path: &Path, error: &TranslateError);
    pub fn log_skipped(&self, path: &Path);
    pub fn log_api_call(&self, count: usize);
    pub fn log_cache_hit(&self);
    pub fn log_cache_miss(&self);
    pub fn log_translator_call(
        &self,
        translator_type: &str,
        latency_ms: u64,
        success: bool,
        chars: usize,
    );
    pub fn log_llm_provider_call(
        &self,
        provider_id: &str,
        provider_name: &str,
        model: &str,
        latency_ms: u64,
        success: bool,
        chars: usize,
    );
    pub fn log_report_generation(&self, format: &str);
    pub fn log_report_saved(&self, path: &Path);
}
```

> 当前实现**没有** `LogEvent` 枚举；事件直接写入 tracing。

### 6. ReportGenerator

**位置**：`src/reporter/generator.rs`

**职责**：
- 生成格式化的报告
- 支持文本和 JSON 输出

**关键类型**：
```rust
pub enum ReportFormat {
    Text,
    Json,
}

pub trait ReportGenerator: Send + Sync {
    fn generate(
        &self,
        stats: &TranslationStats,
        format: ReportFormat,
    ) -> Result<String, TranslateError>;

    fn save(
        &self,
        path: &Path,
        stats: &TranslationStats,
        format: ReportFormat,
    ) -> Result<(), TranslateError>;

    fn save_with_template(
        &self,
        dir: &Path,
        template: &str,
        stats: &TranslationStats,
        format: ReportFormat,
    ) -> Result<PathBuf, TranslateError>;
}

pub struct DefaultReportGenerator;
```

`save_with_template` 支持 `{timestamp}`（`%Y%m%d_%H%M%S`）与 `{format}`（`txt`/`json`）。

**文本报告示例**（字段与当前生成器一致）：
```
============================================================
Translation Report
============================================================

Time:
  Start:      2026-01-01 10:00:00
  End:        2026-01-01 10:02:00
  Duration:   120.000s
  Speed:      0.8 files/s

Files:
  Total:      100
  Processed:  95
  Skipped:    3
  Failed:     2

Translation Units:
  Total:      5000
  Translated: 4500
  Progress:   90.0%

API Calls:
  Total:      100

Cache:
  Hits:       400
  Misses:     4600
  Hit Rate:   8.0%

Errors (2)
  1. src/file1.rs: Translation timeout
  2. src/file2.rs: API rate limit exceeded

Translator Statistics:
  deeplx:
    Calls:      60 (success: 60, failed: 0)
    Characters: 250000
    Latency:    avg 200.0ms, min 120.0ms, max 310.0ms
============================================================
```

**JSON 报告**：
JSON 输出直接序列化 `TranslationStats`，字段与上面的结构体一致（包括
`translator_stats`、`llm_provider_stats`、`errors`、耗时与速度）。

## 技术选型

### 并发原语
- **RwLock**（`SharedStats`）：统计对象整体读写分离
- **AtomicUsize**（`ProgressTracker`）：进度计数
- **Arc**：跨任务共享统计/报告器

### 序列化
- **Serde + serde_json**：JSON 报告
- **chrono**：时间戳与耗时计算

## 关键设计要点

### 1. 统计收集

统计不由 Reporter 单独维护，而是由工作流/文件处理器通过 `SharedStats` 更新：

```rust
impl TranslationStats {
    pub fn record_processed(&mut self) {
        self.processed_files += 1;
    }

    pub fn record_translated(&mut self, count: usize) {
        self.translated_units += count;
    }

    pub fn record_api_call(&mut self, count: usize) {
        self.api_call_count += count;
    }

    pub fn record_cache_hit(&mut self) {
        self.cache_hit_count += 1;
    }

    pub fn record_cache_miss(&mut self) {
        self.cache_miss_count += 1;
    }
}
```

### 2. 翻译器统计

```rust
pub struct TranslatorStats {
    pub translator_type: String,
    pub total_calls: usize,
    pub successful_calls: usize,
    pub failed_calls: usize,
    pub total_chars: usize,
    pub total_latency_ms: u64,
    pub average_latency_ms: f64,
    pub min_latency_ms: Option<f64>,
    pub max_latency_ms: Option<f64>,
}

impl TranslationStats {
    pub fn record_translator_call(
        &mut self,
        translator_type: &str,
        latency_ms: u64,
        success: bool,
        chars: usize,
    ) {
        let stats = self.translator_stats
            .entry(translator_type.to_string())
            .or_insert_with(|| TranslatorStats::new(translator_type.to_string()));
        stats.record_call(latency_ms, success, chars);
    }
}
```

LLM 提供商使用 `LLMProviderStats`，额外包含 `provider_id`、`provider_name`、`model`。

### 3. 错误记录

```rust
pub struct ErrorRecord {
    pub file_path: String,
    pub error: String,
    pub time: DateTime<Utc>,
}

impl TranslationStats {
    pub fn record_failed(&mut self, file_path: &str, error: &str) {
        self.failed_files += 1;
        self.error_count += 1;
        self.errors.push(ErrorRecord {
            file_path: file_path.to_string(),
            error: error.to_string(),
            time: Utc::now(),
        });
    }
}
```

> 错误记录当前没有容量上限。

### 4. 进度计算

```rust
impl ProgressTracker {
    pub fn get_percentage(&self) -> f64 {
        let total = self.total_files.load(Ordering::Relaxed);
        let current = self.processed_files.load(Ordering::Relaxed);
        if total == 0 { 0.0 } else { (current as f64 / total as f64) * 100.0 }
    }
}
```

### 5. 报告生成

```rust
impl DefaultReportGenerator {
    fn generate_text_report(&self, stats: &TranslationStats) -> Result<String, TranslateError>;
    fn generate_json_report(&self, stats: &TranslationStats) -> Result<String, TranslateError>;
}

impl ReportGenerator for DefaultReportGenerator {
    fn generate(&self, stats: &TranslationStats, format: ReportFormat) -> Result<String, TranslateError> {
        match format {
            ReportFormat::Text => self.generate_text_report(stats),
            ReportFormat::Json => self.generate_json_report(stats),
        }
    }
}
```

文本报告要求 `stats` 已 `finalize`（否则报 `TranslateError::Parse("Stats should be finalized")`）。

## 使用示例

### 创建报告器

```rust
use std::sync::Arc;
use codebase_translate::reporter::{DefaultReporter, SharedStats};

let stats = Arc::new(SharedStats::new());
let reporter = DefaultReporter::with_shared_stats(stats.clone());
```

### 记录事件

```rust
use codebase_translate::reporter::Reporter;

reporter.report_total_files(100);
reporter.report_file(&path, units.len());
reporter.report_progress(current, total);

reporter.report_translator_call("deeplx", 250, true, 1000);
reporter.report_cache_hit();
reporter.report_cache_miss();
reporter.report_error(&path, &error);
```

### 生成报告

```rust
use codebase_translate::reporter::ReportFormat;

stats.finalize();
reporter.finalize(&stats.get_stats());

let text_report = reporter.final_report(&stats.get_stats(), ReportFormat::Text)?;
println!("{}", text_report);

let json_report = reporter.final_report(&stats.get_stats(), ReportFormat::Json)?;

reporter.save_report(Path::new("report.txt"), &stats.get_stats(), ReportFormat::Text)?;
reporter.save_report(Path::new("report.json"), &stats.get_stats(), ReportFormat::Json)?;
```

## 性能考量

1. **统计更新**：
   - 单次运行内使用 `SharedStats` 的写锁更新
   - 文件处理并行时统计写入是串行的，但开销远小于 I/O/网络
2. **进度**：
   - 原子计数，按需计算百分比
3. **报告生成**：
   - 仅在结束时生成，避免运行期序列化开销
4. **内存效率**：
   - 事件日志直接进入 tracing，不在内存中累积

## 扩展性

1. **新的报告格式**：Markdown、HTML、CSV
2. **新的统计指标**：内存、CPU、网络流量
3. **高级报告**：时间线、热力图、趋势分析
4. **集成第三方**：Grafana、Prometheus、ELK Stack