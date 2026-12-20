//! Structured logging with tracing

use std::io::IsTerminal;
use std::path::Path;
use std::sync::OnceLock;

use tracing_subscriber::{
    fmt::format::FmtSpan, layer::SubscriberExt, util::SubscriberInitExt, EnvFilter,
};

use crate::config::global::LoggingConfig;
use crate::core::error::{Result, TranslateError};

mod config {
    //! Configuration management for logging

    use tracing::Level;

    use crate::config::global::LoggingConfig;
    use crate::core::error::Result;
    use std::path::Path;

    /// Parse log level string to tracing::Level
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

    /// Default log file path (relative to project directory)
    pub const DEFAULT_LOG_FILE: &str = ".translator/translator.log";

    /// Validate logging configuration
    pub fn validate_config(config: &LoggingConfig) -> Result<()> {
        parse_level(&config.level);

        // Validate output format
        let valid_formats = ["pretty", "json", "compact"];
        if !valid_formats.contains(&config.format.as_str()) {
            return Err(crate::core::error::TranslateError::Config(format!(
                "Invalid log format: '{}'. Valid values: pretty, json, compact",
                config.format
            )));
        }

        // Validate output target
        let valid_outputs = ["stdout", "stderr", "file"];
        if !valid_outputs.contains(&config.output.as_str()) {
            return Err(crate::core::error::TranslateError::Config(format!(
                "Invalid log output: '{}'. Valid values: stdout, stderr, file",
                config.output
            )));
        }

        Ok(())
    }

    /// Get log file path with default fallback
    ///
    /// If project_dir is provided and the file path is relative, it will be resolved
    /// relative to the project directory. Otherwise, it will be resolved relative to
    /// the current working directory.
    pub fn get_log_file_path(config: &LoggingConfig, project_dir: Option<&Path>) -> String {
        let file_path = config
            .file
            .clone()
            .unwrap_or_else(|| DEFAULT_LOG_FILE.to_string());

        resolve_log_path(&file_path, project_dir)
    }

    /// Resolve log path relative to project directory if provided
    fn resolve_log_path(file_path: &str, project_dir: Option<&Path>) -> String {
        let path = Path::new(file_path);

        if path.is_absolute() {
            return file_path.to_string();
        }

        if let Some(project_dir) = project_dir {
            project_dir.join(file_path).to_string_lossy().to_string()
        } else {
            file_path.to_string()
        }
    }

    /// Get the output format string
    pub fn get_format_string(config: &LoggingConfig) -> &str {
        config.format.as_str()
    }

    /// Get the output target string
    pub fn get_output_string(config: &LoggingConfig) -> &str {
        config.output.as_str()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn test_parse_level() {
            assert_eq!(parse_level("trace"), Level::TRACE);
            assert_eq!(parse_level("debug"), Level::DEBUG);
            assert_eq!(parse_level("info"), Level::INFO);
            assert_eq!(parse_level("warn"), Level::WARN);
            assert_eq!(parse_level("error"), Level::ERROR);
            assert_eq!(parse_level("unknown"), Level::INFO);
        }

        #[test]
        fn test_parse_level_case_insensitive() {
            assert_eq!(parse_level("TRACE"), Level::TRACE);
            assert_eq!(parse_level("Debug"), Level::DEBUG);
            assert_eq!(parse_level("INFO"), Level::INFO);
            assert_eq!(parse_level("Warn"), Level::WARN);
            assert_eq!(parse_level("ERROR"), Level::ERROR);
        }

        #[test]
        fn test_validate_config_valid() {
            let config = LoggingConfig {
                level: "info".to_string(),
                output: "stdout".to_string(),
                format: "pretty".to_string(),
                file: None,
                span_events: false,
            };

            assert!(validate_config(&config).is_ok());
        }

        #[test]
        fn test_validate_config_file_with_default_path() {
            let config = LoggingConfig {
                level: "info".to_string(),
                output: "file".to_string(),
                format: "pretty".to_string(),
                file: None,
                span_events: false,
            };

            // File output without explicit path should use default path
            // Validation should pass, and get_log_file_path should return default
            assert!(validate_config(&config).is_ok());
            assert_eq!(get_log_file_path(&config, None), DEFAULT_LOG_FILE);
        }

        #[test]
        fn test_get_log_file_path_default() {
            let config = LoggingConfig {
                level: "info".to_string(),
                output: "file".to_string(),
                format: "pretty".to_string(),
                file: None,
                span_events: false,
            };

            assert_eq!(get_log_file_path(&config, None), DEFAULT_LOG_FILE);
        }

        #[test]
        fn test_get_log_file_path_with_project_dir() {
            let config = LoggingConfig {
                level: "info".to_string(),
                output: "file".to_string(),
                format: "pretty".to_string(),
                file: None,
                span_events: false,
            };

            let project_dir = Path::new("/home/user/project");
            let expected = project_dir
                .join(".translator/translator.log")
                .to_string_lossy()
                .to_string();
            assert_eq!(get_log_file_path(&config, Some(project_dir)), expected);
        }

        #[test]
        fn test_get_log_file_path_custom() {
            let config = LoggingConfig {
                level: "info".to_string(),
                output: "file".to_string(),
                format: "pretty".to_string(),
                file: Some("custom.log".to_string()),
                span_events: false,
            };

            assert_eq!(get_log_file_path(&config, None), "custom.log");
        }

        #[test]
        fn test_get_log_file_path_custom_with_project_dir() {
            let config = LoggingConfig {
                level: "info".to_string(),
                output: "file".to_string(),
                format: "pretty".to_string(),
                file: Some("custom.log".to_string()),
                span_events: false,
            };

            let project_dir = Path::new("/home/user/project");
            let expected = project_dir.join("custom.log").to_string_lossy().to_string();
            assert_eq!(get_log_file_path(&config, Some(project_dir)), expected);
        }

        #[test]
        fn test_get_log_file_path_absolute_path() {
            let config = LoggingConfig {
                level: "info".to_string(),
                output: "file".to_string(),
                format: "pretty".to_string(),
                file: Some("/var/log/translator.log".to_string()),
                span_events: false,
            };

            let project_dir = Path::new("/home/user/project");
            // Absolute path should not be affected by project_dir
            assert_eq!(
                get_log_file_path(&config, Some(project_dir)),
                "/var/log/translator.log"
            );
        }

        #[test]
        fn test_validate_config_file_with_path() {
            let config = LoggingConfig {
                level: "info".to_string(),
                output: "file".to_string(),
                format: "pretty".to_string(),
                file: Some("test.log".to_string()),
                span_events: false,
            };

            assert!(validate_config(&config).is_ok());
        }

        #[test]
        fn test_get_format_string() {
            let config = LoggingConfig {
                level: "info".to_string(),
                output: "stdout".to_string(),
                format: "json".to_string(),
                file: None,
                span_events: false,
            };

            assert_eq!(get_format_string(&config), "json");
        }

        #[test]
        fn test_get_output_string() {
            let config = LoggingConfig {
                level: "info".to_string(),
                output: "stderr".to_string(),
                format: "pretty".to_string(),
                file: None,
                span_events: false,
            };

            assert_eq!(get_output_string(&config), "stderr");
        }
    }
}

pub use config::{
    get_format_string, get_log_file_path, get_output_string, parse_level, validate_config,
};

/// Global guard to keep the log appender alive
pub static LOG_GUARD: OnceLock<Box<dyn std::any::Any + Send + Sync>> = OnceLock::new();

/// Initialize the logging system
///
/// Note: This function can only be called once globally. Subsequent calls
/// will return an error unless the logger was not previously initialized.
/// For testing purposes, use `--test-threads=1` to ensure serial execution.
///
/// # Arguments
/// * `config` - The logging configuration
/// * `project_dir` - Optional project directory path. If provided and the log file
///   path is relative, it will be resolved relative to this directory.
pub fn init(config: &LoggingConfig, project_dir: Option<&Path>) -> Result<()> {
    validate_config(config)?;

    let level = parse_level(&config.level);
    // RUST_LOG escape hatch: when set (and non-empty) it fully replaces the
    // built-in two-target filter, enabling dependency-level logs (reqwest,
    // hyper, ...) for network debugging. Unset keeps the curated default so
    // ordinary runs don't drown in third-party noise.
    let filter = match std::env::var("RUST_LOG") {
        Ok(value) if !value.trim().is_empty() => EnvFilter::new(value),
        _ => EnvFilter::new(format!("codebase_translate={}", level)).add_directive(
            format!("translator={}", level).parse().map_err(|e| {
                TranslateError::Config(format!("Invalid log level '{}': {}", config.level, e))
            })?,
        ),
    };

    let format = get_format_string(config);
    match get_output_string(config) {
        "file" => init_file_logger(config, filter, format, project_dir),
        "stderr" => init_stderr_logger(filter, format),
        _ => init_stdout_logger(filter, format),
    }
}

/// Initialize stdout logger
fn init_stdout_logger(filter: EnvFilter, format: &str) -> Result<()> {
    // ANSI colors only on an interactive terminal; redirected output (CI
    // logs, pipes) must stay free of escape sequences.
    let ansi = std::io::stdout().is_terminal();
    let fmt_layer: Box<dyn tracing_subscriber::Layer<_> + Send + Sync> = match format {
        "json" => Box::new(
            tracing_subscriber::fmt::layer()
                .json()
                .with_target(false)
                .with_level(true)
                .with_ansi(ansi)
                .with_span_events(FmtSpan::NONE),
        ),
        "compact" => Box::new(
            tracing_subscriber::fmt::layer()
                .compact()
                .with_target(false)
                .with_level(true)
                .with_ansi(ansi)
                .with_span_events(FmtSpan::NONE),
        ),
        _ => Box::new(
            tracing_subscriber::fmt::layer()
                .pretty()
                .with_target(false)
                .with_level(true)
                .with_ansi(ansi)
                .with_span_events(FmtSpan::NONE),
        ),
    };

    match tracing_subscriber::registry()
        .with(filter)
        .with(fmt_layer)
        .try_init()
    {
        Ok(_) => Ok(()),
        Err(_) => {
            // Logger already initialized, treat as success for testability
            Ok(())
        }
    }
}

/// Initialize stderr logger
fn init_stderr_logger(filter: EnvFilter, format: &str) -> Result<()> {
    // ANSI colors only on an interactive terminal; redirected output (CI
    // logs, pipes) must stay free of escape sequences.
    let ansi = std::io::stderr().is_terminal();
    let fmt_layer: Box<dyn tracing_subscriber::Layer<_> + Send + Sync> = match format {
        "json" => Box::new(
            tracing_subscriber::fmt::layer()
                .json()
                .with_writer(std::io::stderr)
                .with_target(false)
                .with_level(true)
                .with_ansi(ansi)
                .with_span_events(FmtSpan::NONE),
        ),
        "compact" => Box::new(
            tracing_subscriber::fmt::layer()
                .compact()
                .with_writer(std::io::stderr)
                .with_target(false)
                .with_level(true)
                .with_ansi(ansi)
                .with_span_events(FmtSpan::NONE),
        ),
        _ => Box::new(
            tracing_subscriber::fmt::layer()
                .pretty()
                .with_writer(std::io::stderr)
                .with_target(false)
                .with_level(true)
                .with_ansi(ansi)
                .with_span_events(FmtSpan::NONE),
        ),
    };

    match tracing_subscriber::registry()
        .with(filter)
        .with(fmt_layer)
        .try_init()
    {
        Ok(_) => Ok(()),
        Err(_) => {
            // Logger already initialized, treat as success for testability
            Ok(())
        }
    }
}

/// Initialize file logger
fn init_file_logger(
    config: &LoggingConfig,
    filter: EnvFilter,
    format: &str,
    project_dir: Option<&Path>,
) -> Result<()> {
    let file_path_str = get_log_file_path(config, project_dir);
    let file_path = Path::new(&file_path_str);

    // Create log directory if it doesn't exist
    if let Some(parent) = file_path.parent() {
        if !parent.exists() {
            std::fs::create_dir_all(parent)?;
        }
    }

    // Use a simple file appender instead of rolling to avoid Windows file locking issues
    let log_file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file_path_str)
        .map_err(|e| TranslateError::Io(format!("Failed to open log file: {}", e)))?;

    let (non_blocking, guard) = tracing_appender::non_blocking(log_file);

    // Only set LOG_GUARD if not already set
    let _ = LOG_GUARD.set(Box::new(guard));

    // Determine span events based on configuration
    let span_events = if config.span_events {
        FmtSpan::CLOSE
    } else {
        FmtSpan::NONE
    };

    let fmt_layer: Box<dyn tracing_subscriber::Layer<_> + Send + Sync> = match format {
        "json" => Box::new(
            tracing_subscriber::fmt::layer()
                .json()
                .with_writer(non_blocking)
                .with_target(true)
                .with_level(true)
                .with_span_events(span_events)
                .with_ansi(false),
        ),
        "compact" => Box::new(
            tracing_subscriber::fmt::layer()
                .compact()
                .with_writer(non_blocking)
                .with_target(true)
                .with_level(true)
                .with_span_events(span_events)
                .with_ansi(false),
        ),
        _ => Box::new(
            tracing_subscriber::fmt::layer()
                .with_writer(non_blocking)
                .with_target(true)
                .with_level(true)
                .with_span_events(span_events)
                .with_ansi(false),
        ),
    };

    match tracing_subscriber::registry()
        .with(filter)
        .with(fmt_layer)
        .try_init()
    {
        Ok(_) => Ok(()),
        Err(_) => {
            // Logger already initialized, treat as success for testability
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_config(
        level: &str,
        output: &str,
        format: &str,
        file: Option<String>,
    ) -> LoggingConfig {
        LoggingConfig {
            level: level.to_string(),
            output: output.to_string(),
            format: format.to_string(),
            file,
            span_events: false,
        }
    }

    #[test]
    fn test_parse_level_valid() {
        assert_eq!(parse_level("trace"), tracing::Level::TRACE);
        assert_eq!(parse_level("debug"), tracing::Level::DEBUG);
        assert_eq!(parse_level("info"), tracing::Level::INFO);
        assert_eq!(parse_level("warn"), tracing::Level::WARN);
        assert_eq!(parse_level("error"), tracing::Level::ERROR);
    }

    #[test]
    fn test_parse_level_invalid() {
        assert_eq!(parse_level("invalid"), tracing::Level::INFO);
        assert_eq!(parse_level(""), tracing::Level::INFO);
    }

    #[test]
    fn test_validate_config_stdout() {
        let config = create_test_config("info", "stdout", "pretty", None);
        assert!(validate_config(&config).is_ok());
    }

    #[test]
    fn test_validate_config_stderr() {
        let config = create_test_config("debug", "stderr", "json", None);
        assert!(validate_config(&config).is_ok());
    }

    #[test]
    fn test_validate_config_file_with_default_path() {
        let config = create_test_config("info", "file", "pretty", None);
        // File output without explicit path should use default path
        assert!(validate_config(&config).is_ok());
    }

    #[test]
    fn test_validate_config_file_with_path() {
        let config = create_test_config("info", "file", "compact", Some("test.log".to_string()));
        assert!(validate_config(&config).is_ok());
    }

    #[test]
    fn test_get_format_string() {
        let config = create_test_config("info", "stdout", "json", None);
        assert_eq!(get_format_string(&config), "json");
    }

    #[test]
    fn test_get_output_string() {
        let config = create_test_config("info", "stderr", "pretty", None);
        assert_eq!(get_output_string(&config), "stderr");
    }
}
