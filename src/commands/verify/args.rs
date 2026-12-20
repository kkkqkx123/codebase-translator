use clap::Parser;
use tracing::{debug, info, warn};

use crate::{
    commands::Command,
    config::{global::GlobalConfig, project::ProjectConfig},
    core::error::{Result, TranslateError},
    core::reader::read_text_file,
    scanner::r#trait::{ScanOptions, Scanner},
    scanner::FSScanner,
};

use super::{
    FilterOptions, MatchCollector, MatchFilter, OutputFormat, OutputFormatter, StatisticsGenerator,
};

#[derive(Parser, Debug)]
pub struct VerifyArgs {
    #[arg(default_value = ".", value_name = "PATH")]
    pub path: String,

    /// Filter by pattern name
    #[arg(long, value_name = "PATTERN")]
    pub pattern: Option<String>,

    /// Filter by file extension
    #[arg(long, value_name = "EXT")]
    pub extension: Option<String>,

    /// Filter by category (comment, docstring, error)
    #[arg(long, value_name = "CATEGORY")]
    pub category: Option<String>,

    /// Search for specific text
    #[arg(long, value_name = "TEXT")]
    pub search: Option<String>,

    #[arg(short, long, default_value = "table", value_name = "FORMAT")]
    pub format: OutputFormat,

    #[arg(short, long, value_name = "FILE")]
    pub output: Option<String>,

    /// Show detailed match information (--detailed=false to disable)
    #[arg(
        short = 'd',
        long,
        default_value = "true",
        default_missing_value = "true",
        num_args = 0..=1,
        value_name = "BOOL",
        action = clap::ArgAction::Set
    )]
    pub detailed: bool,

    /// Show all potential matches, including ones filtered out by the real
    /// translation pipeline (each match is annotated with TRANSLATE yes/no)
    #[arg(short = 'a', long)]
    pub all: bool,

    /// Show statistics summary (--show-stats=false to disable)
    #[arg(
        long,
        default_value = "true",
        default_missing_value = "true",
        num_args = 0..=1,
        value_name = "BOOL",
        action = clap::ArgAction::Set
    )]
    pub show_stats: bool,
}

impl Command for VerifyArgs {
    fn execute(&self, _global_config: &GlobalConfig, project_config: &ProjectConfig) -> Result<()> {
        info!(
            path = %self.path,
            "Starting verification of extraction rules"
        );

        let root_path = std::path::Path::new(&self.path);

        if !root_path.exists() {
            return Err(TranslateError::Io(format!(
                "Path does not exist: {}",
                self.path
            )));
        }

        debug!("Configuring scan options");
        let scan_options = ScanOptions {
            root_path: self.path.clone(),
            include_patterns: project_config.include.patterns.clone(),
            exclude_patterns: project_config.exclude.patterns.clone(),
            follow_symlinks: false,
            respect_gitignore: project_config.exclude.respect_gitignore,
            gitignore_patterns: project_config.exclude.gitignore_patterns.clone(),
            gitignore_path: None,
        };

        debug!("Creating file scanner");
        let scanner = FSScanner::new();
        debug!("Starting directory scan");
        let file_entries = scanner.scan(scan_options)?;
        let total_files = file_entries.len();

        info!(files_found = total_files, "Scanned files");

        debug!("Creating parser for verification");
        // Use the exact same parser construction as the translate pipeline
        // (ParserFactory::create honors [extraction] switches and the filter
        // length bounds) to ensure verify accurately reflects what will be
        // translated.
        let parser = crate::parser::ParserFactory::create(project_config)?;

        let mut all_matches = Vec::new();

        debug!("Processing files for extraction");
        for (index, entry) in file_entries.iter().enumerate() {
            debug!(
                file = %entry.path.display(),
                progress = format!("{}/{}", index + 1, total_files),
                "Processing file"
            );

            // Mirror the translate pipeline's skip rules (workflow/file_processor.rs)
            // so verify agrees with what translation would actually process and
            // never aborts on oversized or binary files:
            let max_file_size = project_config.limits.max_file_size;
            if max_file_size > 0 {
                let file_size = std::fs::metadata(&entry.path)
                    .map(|m| m.len())
                    .unwrap_or(0);
                if file_size > max_file_size {
                    info!(
                        file = %entry.path.display(),
                        file_size = file_size,
                        max_file_size = max_file_size,
                        "Skipping file larger than limits.max_file_size"
                    );
                    continue;
                }
            }

            let content_bytes = match std::fs::read(&entry.path) {
                Ok(bytes) => bytes,
                Err(e) => {
                    warn!(
                        file = %entry.path.display(),
                        error = %e,
                        "Failed to read file, skipping"
                    );
                    continue;
                }
            };

            // Binary files are skipped by the translate pipeline before
            // decoding; do the same here instead of failing the whole run.
            if crate::core::binary::is_likely_binary(&content_bytes) {
                debug!(
                    file = %entry.path.display(),
                    "Skipping binary file detected by content sniffing"
                );
                continue;
            }

            let file = read_text_file(&entry.path)?;
            let content = file.content_string().map_err(|e| {
                TranslateError::Parse(format!(
                    "Failed to decode file {}: {}",
                    entry.path.display(),
                    e
                ))
            })?;

            let units = parser.parse_file(&file)?;
            // Default: keep only units that will be translated (matches the
            // real translation pipeline). With --all, keep every potential
            // match and let the output annotate each one.
            let units_to_verify: Vec<_> = units
                .into_iter()
                .filter(|u| self.all || u.should_translate)
                .collect();
            // Report paths relative to the scan root: JSON/CSV output embeds
            // the path verbatim, and absolute paths leak the caller's
            // filesystem layout. Fall back to the scanner's absolute path
            // when relative_path is empty.
            let report_path = if entry.relative_path.as_os_str().is_empty() {
                entry.path.clone()
            } else {
                entry.relative_path.clone()
            };
            let matches =
                MatchCollector::collect_from_units(report_path, units_to_verify, &content);
            debug!(
                file = %entry.path.display(),
                matches = matches.len(),
                "Extracted matches from file"
            );
            all_matches.extend(matches);
        }

        info!(total_matches = all_matches.len(), "Extracted matches");

        debug!("Applying filters");
        let filter_options = FilterOptions::new()
            .with_pattern_name(self.pattern.clone().unwrap_or_default())
            .with_extension(self.extension.clone().unwrap_or_default())
            .with_category(self.category.clone().unwrap_or_default())
            .with_search_text(self.search.clone().unwrap_or_default());

        let filtered_matches = MatchFilter::filter(all_matches, &filter_options);

        info!(
            filtered_matches = filtered_matches.len(),
            "Filtered matches"
        );

        debug!("Generating statistics");
        let summary = StatisticsGenerator::generate(&filtered_matches, total_files);

        debug!("Formatting output");
        let output = OutputFormatter::format(
            &filtered_matches,
            &summary,
            self.format,
            self.detailed,
            self.show_stats,
        )?;

        if let Some(output_path) = &self.output {
            debug!(
                output_path = %output_path,
                "Writing results to file"
            );
            std::fs::write(output_path, output).map_err(|e| {
                TranslateError::Io(format!("Failed to write output to {}: {}", output_path, e))
            })?;
            info!(
                output_path = %output_path,
                "Results written to file"
            );
        } else {
            debug!("Outputting results to console");
            quiet_print!("{}", output);
        }

        info!("Verification completed successfully");
        Ok(())
    }

    fn get_project_path(&self) -> Option<&str> {
        // If path is a file, return its parent directory for logger initialization
        // This ensures the log directory is created in the correct location
        let path = std::path::Path::new(&self.path);
        if path.is_file() {
            path.parent().map(|p| p.to_str()).unwrap_or(Some("."))
        } else {
            Some(&self.path)
        }
    }
}
