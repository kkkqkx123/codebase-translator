//! Translation workflow executor
//!
//! Orchestrates the complete translation workflow from file scanning to completion.

use crate::{
    config::{global::GlobalConfig, project::ProjectConfig},
    core::error::{Result, TranslateError},
    core::models::FileEntry,
    reporter::{Reporter, TranslationStats},
    scanner::r#trait::{ScanOptions, Scanner},
    scanner::FSScanner,
    workflow::file_processor::FileProcessor,
    workflow::WorkflowBuilder,
};
use rayon::prelude::*;
use std::sync::Arc;
use tracing::{debug, info, warn};

/// Configuration for the translation workflow
#[derive(Debug, Clone)]
pub struct WorkflowConfig {
    /// Root path to scan
    pub root_path: String,
    /// Include patterns
    pub include_patterns: Vec<String>,
    /// Exclude patterns
    pub exclude_patterns: Vec<String>,
    /// Whether to follow symlinks
    pub follow_symlinks: bool,
    /// Whether to respect gitignore
    pub respect_gitignore: bool,
    /// Gitignore patterns
    pub gitignore_patterns: Vec<String>,
    /// Number of files processed in parallel
    pub concurrency: usize,
}

impl Default for WorkflowConfig {
    fn default() -> Self {
        Self {
            root_path: ".".to_string(),
            include_patterns: vec!["**/*".to_string()],
            exclude_patterns: vec![],
            follow_symlinks: false,
            respect_gitignore: true,
            gitignore_patterns: vec![],
            concurrency: 1,
        }
    }
}

impl From<&ProjectConfig> for WorkflowConfig {
    fn from(config: &ProjectConfig) -> Self {
        Self {
            root_path: ".".to_string(),
            include_patterns: config.get_include_patterns(),
            exclude_patterns: config.get_exclude_patterns(),
            follow_symlinks: config.exclude.follow_symlinks,
            respect_gitignore: config.exclude.respect_gitignore,
            gitignore_patterns: config.exclude.gitignore_patterns.clone(),
            concurrency: config.translate.concurrency.max(1),
        }
    }
}

/// Result of a workflow execution
#[derive(Debug, Default)]
pub struct WorkflowResult {
    /// Whether every discovered file was processed successfully
    pub success: bool,
    /// Total statistics
    pub stats: TranslationStats,
    /// Number of files processed
    pub files_processed: usize,
    /// Number of files that failed
    pub failed_files: usize,
    /// Duration of execution
    pub duration_secs: f64,
}

/// Translation workflow executor
pub struct TranslationWorkflow {
    global_config: GlobalConfig,
    project_config: ProjectConfig,
    workflow_config: WorkflowConfig,
    reporter: Option<Arc<dyn Reporter>>,
}

impl TranslationWorkflow {
    /// Create a new translation workflow
    pub fn new(
        global_config: GlobalConfig,
        project_config: ProjectConfig,
        workflow_config: WorkflowConfig,
    ) -> Self {
        Self {
            global_config,
            project_config,
            workflow_config,
            reporter: None,
        }
    }

    /// Create a workflow from config with a specific root path
    pub fn from_configs_with_path(
        global_config: GlobalConfig,
        project_config: ProjectConfig,
        root_path: impl Into<String>,
    ) -> Self {
        let mut workflow_config = WorkflowConfig::from(&project_config);
        workflow_config.root_path = root_path.into();

        Self {
            global_config,
            project_config,
            workflow_config,
            reporter: None,
        }
    }

    /// Set the reporter for this workflow
    pub fn with_reporter(mut self, reporter: Arc<dyn Reporter>) -> Self {
        self.reporter = Some(reporter);
        self
    }

    /// Execute the complete translation workflow
    pub fn execute(&self) -> Result<WorkflowResult> {
        let start_time = std::time::Instant::now();
        let mut result = WorkflowResult {
            success: true,
            ..Default::default()
        };

        info!(
            root_path = %self.workflow_config.root_path,
            include_patterns = self.workflow_config.include_patterns.len(),
            exclude_patterns = self.workflow_config.exclude_patterns.len(),
            respect_gitignore = self.workflow_config.respect_gitignore,
            follow_symlinks = self.workflow_config.follow_symlinks,
            "Starting translation workflow"
        );

        info!(
            path = %self.workflow_config.root_path,
            "Step 1: Scanning directory"
        );

        let files = self.scan_files()?;
        info!(files_count = files.len(), "File scan completed");

        if let Some(ref reporter) = self.reporter {
            reporter.report_total_files(files.len());
        }

        let builder = WorkflowBuilder::new(
            self.global_config.clone(),
            self.project_config.clone(),
            self.workflow_config.root_path.clone(),
        );

        let (components, workflow_reporter) = builder.build_with_reporter()?;

        if files.is_empty() {
            info!("No files found to translate");
            result.stats.finalize();
            if let Some(ref reporter) = self.reporter {
                reporter.finalize(&result.stats);
            }
            return Ok(result);
        }

        let processor = FileProcessor::new(
            &components.cache,
            &components.translator,
            &components.parser,
            &components.writer,
            &components.detector,
            &components.encoder,
            &self.project_config,
            self.reporter.clone().or(Some(workflow_reporter)),
        )
        .with_deferred_cache();

        // Progress is reported from inside the processing closure so the
        // counter advances as files finish (real-time progress), instead of
        // being replayed after the whole run completes.
        let processed_count = std::sync::atomic::AtomicUsize::new(0);
        let total_files = files.len();
        let progress_reporter = self.reporter.clone();
        let process_entry = |file_entry: &FileEntry| {
            let modified_time = file_entry
                .modified
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;

            let outcome = processor.process(&file_entry.path, modified_time);

            let finished = processed_count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            if let Some(ref reporter) = progress_reporter {
                reporter.report_progress(finished, total_files);
            }

            (file_entry.clone(), outcome)
        };

        let concurrency = self
            .workflow_config
            .concurrency
            .max(1)
            .min(self.project_config.writer.max_concurrent_writes.max(1));
        let file_results: Vec<(FileEntry, Result<crate::workflow::FileProcessResult>)> =
            if concurrency > 1 && files.len() > 1 {
                let pool = rayon::ThreadPoolBuilder::new()
                    .num_threads(concurrency)
                    .build()
                    .map_err(|e| {
                        TranslateError::Config(format!("Failed to create thread pool: {}", e))
                    })?;
                pool.install(|| files.par_iter().map(&process_entry).collect::<Vec<_>>())
            } else {
                files.iter().map(process_entry).collect::<Vec<_>>()
            };

        for (idx, (file_entry, outcome)) in file_results.into_iter().enumerate() {
            debug!(
                index = idx + 1,
                total = files.len(),
                file = %file_entry.path.display(),
                "Processed file"
            );

            // Progress was already reported inside `process_entry` as each
            // file finished; this loop only merges statistics.

            match outcome {
                Ok(file_result) => {
                    result.stats.merge(&file_result.into());
                    result.files_processed += 1;
                }
                Err(e) => {
                    warn!(
                        error = %e,
                        file = %file_entry.path.display(),
                        "Failed to process file, continuing"
                    );
                    result.stats.error_count += 1;
                    // Record the failure itself, not just a count: the
                    // terminal summary and the report file surface
                    // per-file causes from this list. Previously only the
                    // count was incremented, so "Errors (N)" sections were
                    // empty and the summary could not name any cause.
                    result.stats.errors.push(crate::reporter::stats::ErrorRecord {
                        file_path: file_entry.path.display().to_string(),
                        error: e.to_string(),
                        time: chrono::Utc::now(),
                    });
                    result.stats.failed_files += 1;
                    result.failed_files += 1;
                    result.success = false;
                    if let Some(ref reporter) = self.reporter {
                        reporter.report_error(&file_entry.path, &e);
                    }
                }
            }
        }

        if let Err(e) = components.cache.flush() {
            warn!(error = %e, "Failed to flush translation cache");
        }

        let elapsed = start_time.elapsed();
        result.duration_secs = elapsed.as_secs_f64();

        info!(
            duration_ms = elapsed.as_millis(),
            files_processed = result.files_processed,
            "Workflow execution completed"
        );

        // Merge translator statistics from SharedStats
        let translator_stats = components.shared_stats.get_all_translator_stats();
        for stat in translator_stats {
            result
                .stats
                .translator_stats
                .insert(stat.translator_type.clone(), stat);
        }

        // Merge LLM provider statistics from SharedStats
        let llm_provider_stats = components.shared_stats.get_all_llm_provider_stats();
        for stat in llm_provider_stats {
            result
                .stats
                .llm_provider_stats
                .insert(stat.provider_id.clone(), stat);
        }

        // Finalize stats before passing to reporter
        result.stats.finalize();

        if let Some(ref reporter) = self.reporter {
            reporter.finalize(&result.stats);
        }

        // Print summary
        info!("========================================");
        info!(
            duration_secs = result.duration_secs,
            "Translation completed"
        );
        info!(
            total_files = result.stats.total_files,
            processed_files = result.stats.processed_files,
            skipped_files = result.stats.skipped_files,
            "Files"
        );
        info!(
            total_units = result.stats.total_units,
            translated_units = result.stats.translated_units,
            "Units"
        );
        info!(error_count = result.stats.error_count, "Errors");
        info!("========================================");

        result.success = result.failed_files == 0 && result.stats.failed_files == 0;

        Ok(result)
    }

    /// Scan directory for files to translate
    fn scan_files(&self) -> Result<Vec<FileEntry>> {
        let scanner = FSScanner::new();

        let opts = ScanOptions {
            root_path: self.workflow_config.root_path.clone(),
            include_patterns: self.workflow_config.include_patterns.clone(),
            exclude_patterns: self.workflow_config.exclude_patterns.clone(),
            follow_symlinks: self.workflow_config.follow_symlinks,
            respect_gitignore: self.workflow_config.respect_gitignore,
            gitignore_patterns: self.workflow_config.gitignore_patterns.clone(),
            gitignore_path: None,
        };

        scanner.scan(opts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_workflow_config_default() {
        let config = WorkflowConfig::default();

        assert_eq!(config.root_path, ".");
        assert_eq!(config.include_patterns, vec!["**/*"]);
        assert!(config.exclude_patterns.is_empty());
        assert!(!config.follow_symlinks);
        assert!(config.respect_gitignore);
        assert!(config.gitignore_patterns.is_empty());
    }

    #[test]
    fn test_workflow_result_default() {
        let result = WorkflowResult::default();

        assert_eq!(result.files_processed, 0);
        assert_eq!(result.duration_secs, 0.0);
        assert_eq!(result.stats.total_files, 0);
    }

    #[test]
    fn test_workflow_config_from_applies_builtin_excludes_and_default_includes() {
        let mut config = ProjectConfig::default();
        config.include.patterns = Vec::new();
        config.exclude.patterns = vec!["vendor/**".to_string()];

        let wf = WorkflowConfig::from(&config);

        // Empty include falls back to default patterns (not "match everything").
        assert!(!wf.include_patterns.is_empty());
        // Built-in exclusions are merged in even with a custom exclude list.
        assert!(wf.exclude_patterns.iter().any(|p| p == "target/**"));
        assert!(wf.exclude_patterns.iter().any(|p| p == ".git/**"));
        assert!(wf.exclude_patterns.iter().any(|p| p == "vendor/**"));
    }
}
