# Logger Module Design

## 概述

Logger 模块提供结构化日志功能，基于 tracing 框架实现，支持多种输出目标、格式和日志级别，为翻译系统提供可观测性支持。

## 设计目的

1. **结构化日志**：提供结构化字段输出，便于解析和分析
2. **灵活配置**：支持 stdout、stderr、文件三种输出目标（默认 stderr）和 pretty/compact/json 格式
3. **性能优化**：文件输出使用非阻塞追加器，避免阻塞主流程
4. **可观测性**：提供详细的执行过程和错误信息

## 核心组件

### 1. 日志初始化

**位置**：`src/logger.rs`

**职责**：
- 初始化全局日志系统
- 配置日志级别和格式
- 设置输出目标和过滤器

**关键 API**：
```rust
pub fn init(config: &LoggingConfig, project_dir: Option<&Path>) -> Result<()>;
```

**初始化流程**：
1. 验证配置（级别、格式、输出目标）
2. 解析日志级别
3. 创建 `EnvFilter`
4. 选择输出目标（stdout/stderr/file）
5. 选择日志格式（pretty/compact/json）
6. 注册全局订阅者；若已初始化则视为成功

### 2. 日志配置

**LoggingConfig**（定义在 `src/config/global.rs`）：
```rust
pub struct LoggingConfig {
    pub level: String,          // trace/debug/info/warn/error
    pub output: String,         // stdout/stderr/file
    pub format: String,         // pretty/compact/json
    pub file: Option<String>,   // 可选，默认 .translator/translator.log
    pub span_events: bool,      // 仅文件输出生效
}
```

项目配置可用 `LoggingConfigPatch` 覆盖全局日志配置，补丁字段均为 `Option`，
因此可以显式把某字段改回默认值。

### 3. 配置解析

**位置**：`src/logger.rs` 内嵌的 `mod config`

**关键函数**：
```rust
pub fn parse_level(level: &str) -> Level {
    match level.to_lowercase().as_str() {
        "trace" => Level::TRACE,
        "debug" => Level::DEBUG,
        "info" => Level::INFO,
        "warn" => Level::WARN,
        "error" => Level::ERROR,
        _ => Level::INFO,
    }
}

pub fn validate_config(config: &LoggingConfig) -> Result<()> {
    // 校验 format ∈ {pretty, compact, json}
    // 校验 output ∈ {stdout, stderr, file}
    // output=file 但未指定 file 时使用默认路径，而不是报错
}
```

**默认日志路径**：`.translator/translator.log`（常量 `DEFAULT_LOG_FILE`）。

### 4. 日志格式

**支持的格式**：

1. **Pretty**（默认）
2. **Compact**
3. **JSON**

stdout/stderr 输出默认关闭 target 字段（`with_target(false)`）；文件输出保留
target（`with_target(true)`），便于排查模块来源。

stdout/stderr 层按 TTY 状态决定 ANSI 着色：交互终端开启、重定向/管道关闭
（`std::io::IsTerminal` 检测），保证 CI 重定向的日志不含转义码；文件输出恒为无 ANSI。

### 5. 全局守卫

```rust
pub static LOG_GUARD: OnceLock<Box<dyn Any + Send + Sync>> = OnceLock::new();
```

**目的**：
- 保持 `tracing_appender::non_blocking` 的 guard 存活
- 防止日志写入线程过早关闭
- 仅文件输出需要设置；已设置时忽略重复设置

## 技术选型

### 日志框架
- **tracing**：结构化日志和诊断 API
- **tracing-subscriber**：格式化器、过滤器、registry
- **tracing-appender**：文件非阻塞追加器
- **EnvFilter**：按模块设置日志级别

## 关键设计要点

### 1. 输出目标

**Stdout / Stderr**：
- 使用 `tracing_subscriber::fmt::layer()` + `with_writer`
- 不使用 appender，写入是同步的
- span 事件固定为 `FmtSpan::NONE`
- ANSI 按 `std::io::IsTerminal` 的 TTY 检测结果开关
- 默认输出目标为 **stderr**：stdout 保留给命令结果数据（cache 统计、detect/verify
  报告、dry-run 预览），日志走 stderr，二者重定向/管道时互不污染

**File**：
```rust
let file_path_str = get_log_file_path(config, project_dir);
let file_path = Path::new(&file_path_str);

if let Some(parent) = file_path.parent() {
    if !parent.exists() {
        std::fs::create_dir_all(parent)?;
    }
}

let log_file = std::fs::OpenOptions::new()
    .create(true)
    .append(true)
    .open(&file_path_str)?;

let (non_blocking, guard) = tracing_appender::non_blocking(log_file);
let _ = LOG_GUARD.set(Box::new(guard));
```

- 使用简单的追加文件，不使用滚动文件（规避 Windows 文件锁问题）
- `span_events = true` 时使用 `FmtSpan::CLOSE`，否则 `FmtSpan::NONE`
- 文件输出禁用 ANSI

### 2. 环境过滤器

```rust
// RUST_LOG 非空时完全接管过滤（依赖库日志旁路）
let filter = match std::env::var("RUST_LOG") {
    Ok(value) if !value.trim().is_empty() => EnvFilter::new(value),
    _ => EnvFilter::new(format!("codebase_translate={}", level))
        .add_directive(format!("translator={}", level).parse()?),
};
```

**设计要点**：
- 主 crate 名：`codebase_translate`
- 二进制名：`translator`
- 两者使用同一级别
- 设置 `RUST_LOG` 环境变量（如 `RUST_LOG=debug`）可查看 reqwest/hyper 等依赖库
  日志，用于网络问题排查；未设置时保持内置双 target 过滤，普通运行不受噪音影响

### 3. Span 事件

```rust
let span_events = if config.span_events {
    FmtSpan::CLOSE
} else {
    FmtSpan::NONE
};
```

**注意**：`span_events` 目前只对文件输出生效；stdout/stderr 固定关闭。

### 4. 路径解析

```rust
pub fn get_log_file_path(config: &LoggingConfig, project_dir: Option<&Path>) -> String {
    let file_path = config
        .file
        .clone()
        .unwrap_or_else(|| DEFAULT_LOG_FILE.to_string());
    resolve_log_path(&file_path, project_dir)
}
```

**规则**：
- 绝对路径保持原样
- 相对路径在提供 `project_dir` 时拼接为 `project_dir/相对路径`
- 未提供 `project_dir` 时保持相对路径
- `file` 未配置时默认 `.translator/translator.log`

### 5. 初始化幂等性

```rust
match tracing_subscriber::registry()
    .with(filter)
    .with(fmt_layer)
    .try_init()
{
    Ok(_) => Ok(()),
    Err(_) => Ok(()), // 已初始化，视为成功，便于测试
}
```

**设计要点**：
- 允许重复调用
- 测试友好（测试应使用 `--test-threads=1` 避免并发初始化）

## 使用示例

### 配置文件

```toml
[logging]
level = "info"
output = "file"
format = "compact"
file = "logs/translate.log"
span_events = true
```

### 初始化

```rust
use std::path::Path;
use codebase_translate::logger::init;
use codebase_translate::config::global::LoggingConfig;

let config = LoggingConfig {
    level: "info".to_string(),
    output: "file".to_string(),
    format: "compact".to_string(),
    file: Some("translate.log".to_string()),
    span_events: true,
};

init(&config, Some(Path::new("/project/path")))?;
```

### 使用日志

```rust
use tracing::{info, debug, warn, error};

info!("Starting translation workflow");
debug!("Processing file: {}", file_path);
warn!("Cache miss for file: {}", file_path);
error!("Translation failed: {}", error);
```

### 结构化字段

```rust
info!(
    file_path = %file_path,
    units_count = units.len(),
    "File processed successfully"
);

error!(
    error = %err,
    file_path = %file_path,
    "Translation failed"
);
```

## 性能考量

1. **非阻塞文件写入**：
   - 仅文件输出使用 `tracing_appender::non_blocking`
   - 避免阻塞调用线程
2. **级别过滤**：
   - `EnvFilter` 在产生事件时过滤，减少不必要的格式化
3. **stdout/stderr**：
   - 同步写入，适合 CLI 交互场景
4. **缓冲**：
   - 由 tracing-subscriber 与 appender 内部处理批量写入

## 测试支持

```rust
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_level_valid() {
        assert_eq!(parse_level("trace"), tracing::Level::TRACE);
        assert_eq!(parse_level("debug"), tracing::Level::DEBUG);
        assert_eq!(parse_level("info"), tracing::Level::INFO);
    }

    #[test]
    fn test_validate_config_stdout() {
        let config = LoggingConfig {
            level: "info".to_string(),
            output: "stdout".to_string(),
            format: "pretty".to_string(),
            file: None,
            span_events: false,
        };
        assert!(validate_config(&config).is_ok());
    }
}
```

**测试要点**：
- 使用 `--test-threads=1` 避免并发初始化
- 验证配置解析和路径解析

## 扩展性

1. **新的输出目标**：syslog、ELK、数据库、消息队列
2. **新的格式**：自定义格式化器、彩色输出、模板化
3. **高级功能**：日志采样、过滤规则、聚合
4. **监控集成**：Metrics 导出、分布式追踪、告警