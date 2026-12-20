use clap::Parser;
use std::path::PathBuf;
use tracing::{info, warn};

use crate::{
    config::{global::GlobalConfig, project::ProjectConfig},
    core::error::{Result, TranslateError},
    reporter::{create_reporter, ReportFormat},
    workflow::TranslationWorkflow,
};

use crate::{NAME, VERSION};

use super::Command;

#[derive(Parser, Debug)]
pub struct TranslateArgs {
    #[arg(default_value = ".", value_name = "PATH")]
    pub path: String,

    #[arg(short, long, value_name = "LANG")]
    pub target_lang: Option<String>,

    #[arg(short, long, value_name = "LANGS")]
    pub source_langs: Option<String>,

    #[arg(short, long, value_name = "PROVIDER")]
    pub provider: Option<String>,

    /// Include patterns (glob), repeatable or comma-separated
    #[arg(long, value_delimiter = ',', value_name = "PATTERNS")]
    pub include: Vec<String>,

    /// Exclude patterns (glob), repeatable or comma-separated
    #[arg(long, value_delimiter = ',', value_name = "PATTERNS")]
    pub exclude: Vec<String>,

    #[arg(long, value_name = "N")]
    pub concurrency: Option<usize>,

    #[arg(long, value_name = "N")]
    pub batch_size: Option<usize>,

    #[arg(long, help = "Show what would be changed without writing files")]
    pub dry_run: bool,

    /// Translation report file format (written to `<path>/.translator/`)
    #[arg(
        long,
        value_enum,
        default_value = "text",
        value_name = "FORMAT",
        help = "Report file format"
    )]
    pub report_format: ReportFormat,
}

impl Command for TranslateArgs {
    fn execute(&self, global_config: &GlobalConfig, project_config: &ProjectConfig) -> Result<()> {
        info!(name = NAME, version = VERSION, "Starting application");

        let mut project_config = project_config.clone();
        let mut global_config = global_config.clone();

        if let Some(lang) = &self.target_lang {
            let normalized = lang.trim().to_lowercase();
            project_config.translate.target_lang = normalized;
        }
        if let Some(langs) = &self.source_langs {
            project_config.translate.source_langs = langs
                .split(',')
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
        }
        // CLI overrides bypass the loader's validation (which normalizes and
        // validates the on-disk config), so re-validate the language settings
        // here. This keeps `--target-lang AUTO` or a typo'd source code from
        // degrading into runtime misbehavior, and keeps CLI casing consistent
        // with the config-file path so both produce the same config_hash
        // (cache entries stay shared across equivalent invocations).
        if let Err(e) = project_config.translate.validate_lang() {
            return Err(TranslateError::Config(e));
        }
        if let Some(prov) = &self.provider {
            let provider = prov.parse().map_err(TranslateError::InvalidArgument)?;
            project_config.translate.provider = provider;
            // An explicitly selected provider means "use only this provider for
            // this run": scope the global multi-provider pool down to a single
            // entry so that `resolve_provider_names` (which prefers
            // `enabled_providers`) honors the CLI choice. `global_config` is a
            // run-local copy, so the on-disk global config is never modified.
            global_config.enabled_providers = vec![provider.to_string()];
        }
        if !self.include.is_empty() {
            project_config.include.patterns = self.include.clone();
        }
        if !self.exclude.is_empty() {
            project_config.exclude.patterns = self.exclude.clone();
        }
        if let Some(concurrency) = self.concurrency {
            project_config.translate.concurrency = concurrency.max(1);
        }
        if let Some(batch_size) = self.batch_size {
            project_config.translate.batch_size = batch_size.max(1);
        }
        if self.dry_run {
            project_config.writer.preview_only = true;
        }
        // `project_config` is moved into the workflow below; keep the preview
        // flag around for the report/error handling afterwards.
        let preview_only = project_config.writer.preview_only;

        info!(
            path = %self.path,
            "Translating directory"
        );
        info!(
            target_lang = %project_config.translate.target_lang,
            provider = %project_config.translate.provider,
            "Translation configuration"
        );

        let reporter = create_reporter();

        let workflow =
            TranslationWorkflow::from_configs_with_path(global_config, project_config, &self.path)
                .with_reporter(reporter.clone());
        let result = workflow.execute()?;

        // Save translation report to target project's .translator directory.
        // Preview (dry run) mode must stay side-effect free, so the report
        // file is only written for real translation runs; the preview itself
        // has already been printed to stdout by the writer.
        let report_dir = PathBuf::from(&self.path).join(".translator");
        let mut saved_report_path: Option<PathBuf> = None;
        if preview_only {
            info!(
                path = %report_dir.display(),
                "Preview mode: skipping report file generation"
            );
        } else {
            match reporter.save_report_with_template(
                &report_dir,
                "report_{timestamp}.{format}",
                &result.stats,
                self.report_format,
            ) {
                Ok(path) => {
                    saved_report_path = Some(path.clone());
                    info!(path = %path.display(), "Translation report saved");
                }
                Err(e) => {
                    // The report is the only record of per-file failures, so
                    // a failed save must stay visible even under quiet/error
                    // logging (info would be filtered out).
                    warn!(error = %e, "Failed to save translation report");
                }
            }
        }

        if !result.success {
            // Surface the first concrete failure next to the summary; without
            // it the reason only exists in WARN logs (dry-run keeps no report
            // file at all).
            let first_failure = result.stats.errors.first().map(|e| {
                format!("{}: {}", e.file_path, e.error)
            });
            let message = if preview_only {
                let mut message = format!(
                    "{} file(s) failed during translation preview",
                    result.stats.failed_files
                );
                if let Some(failure) = &first_failure {
                    message.push_str(&format!("; first failure: {}", failure));
                }
                message
            } else {
                // Point at the concrete report file when one was written;
                // fall back to the report directory if saving failed.
                let location = saved_report_path
                    .unwrap_or(report_dir)
                    .display()
                    .to_string();
                let mut message = format!(
                    "{} file(s) failed during translation; see {}",
                    result.stats.failed_files, location
                );
                if let Some(failure) = &first_failure {
                    message.push_str(&format!("\nFirst failure: {}", failure));
                }
                message
            };
            return Err(TranslateError::Translation(message));
        }

        // Terminal summary (success path only; failures are carried by the
        // Error above). Successful runs otherwise print nothing on stdout
        // (logs go to stderr/file and the full report only to
        // `.translator/report_*.txt`), which makes a completed run look
        // indistinguishable from a silent no-op on the terminal.
        if preview_only {
            if result.stats.total_units == 0 {
                quiet_print!(
                    "Preview: nothing to translate ({} file(s) scanned, 0 matching units; content may be filtered out or already in the target language)",
                    result.stats.total_files
                );
            } else {
                quiet_print!(
                    "Preview complete: {} file(s) scanned, {} unit(s) would be translated, no files modified",
                    result.stats.total_files, result.stats.translated_units
                );
            }
        } else if result.stats.processed_files == 0 && result.stats.skipped_files > 0 {
            quiet_print!(
                "Nothing to translate: {} file(s) up to date (cache hits: {})",
                result.stats.total_files, result.stats.cache_hit_count
            );
        } else {
            quiet_print!(
                "Translation complete: {} file(s) processed, {}/{} unit(s) translated, {} API call(s), cache {}/{} hit(s)",
                result.stats.processed_files,
                result.stats.translated_units,
                result.stats.total_units,
                result.stats.api_call_count,
                result.stats.cache_hit_count,
                result.stats.cache_hit_count + result.stats.cache_miss_count
            );
            if let Some(path) = &saved_report_path {
                quiet_print!("Report: {}", path.display());
            }
        }

        Ok(())
    }

    fn get_project_path(&self) -> Option<&str> {
        Some(&self.path)
    }
}
