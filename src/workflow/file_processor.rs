//! File processor for translation workflow
//!
//! Handles the processing of individual files including parsing,
//! translation, caching, and writing.

use crate::{
    cache::{CacheEntry, DirectoryCache},
    config::{calculate_config_hash, project::ProjectConfig},
    core::error::{Result, TranslateError},
    core::models::File,
    encoding::{Detector, Encoder},
    parser::coordinator::ParserCoordinator,
    reporter::{Reporter, TranslationStats},
    translator::service::TranslationService,
    utils::hash::calculate_hash,
    writer::file::FileWriter,
};
use std::path::Path;
use std::sync::Arc;
use tracing::{debug, info, warn};

/// Result of processing a single file
#[derive(Debug, Default)]
pub struct FileProcessResult {
    /// Total number of translation units
    pub total_units: usize,
    /// Number of units that were translated
    pub translated_units: usize,
    /// Number of files from cache (cache hit)
    pub cached_files: usize,
    /// Number of units skipped (should_translate = false)
    pub skipped_units: usize,
    /// Number of errors
    pub errors: usize,
    /// Whether the file was written
    pub was_written: bool,
    /// Number of API calls made
    pub api_calls: usize,
    /// Number of cache misses
    pub cache_misses: usize,
}

impl FileProcessResult {
    /// Merge another result into this one
    pub fn merge(&mut self, other: &FileProcessResult) {
        self.total_units += other.total_units;
        self.translated_units += other.translated_units;
        self.cached_files += other.cached_files;
        self.skipped_units += other.skipped_units;
        self.errors += other.errors;
        self.api_calls += other.api_calls;
        self.cache_misses += other.cache_misses;
    }
}

impl From<FileProcessResult> for TranslationStats {
    fn from(result: FileProcessResult) -> Self {
        let mut stats = TranslationStats::new();
        stats.total_files = 1;
        stats.total_units = result.total_units;
        stats.translated_units = result.translated_units;
        stats.processed_files = if result.cached_files > 0 { 0 } else { 1 };
        stats.cache_hit_count = result.cached_files;
        stats.cache_miss_count = result.cache_misses;
        stats.skipped_files = if result.cached_files > 0
            || (result.skipped_units > 0 && result.translated_units == 0)
        {
            1
        } else {
            0
        };
        stats.error_count = result.errors;
        stats.api_call_count = result.api_calls;

        stats
    }
}

/// Processor for individual files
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

impl<'a> FileProcessor<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        cache: &'a DirectoryCache,
        translator: &'a TranslationService,
        parser: &'a ParserCoordinator,
        writer: &'a FileWriter,
        detector: &'a Detector,
        encoder: &'a Encoder,
        project_config: &'a ProjectConfig,
        reporter: Option<Arc<dyn Reporter>>,
    ) -> Self {
        Self {
            cache,
            translator,
            parser,
            writer,
            detector,
            encoder,
            project_config,
            reporter,
            defer_cache: false,
        }
    }

    /// Defer cache file writes until the workflow flushes them.
    ///
    /// This is used by the parallel workflow so each translated file does not
    /// rewrite the whole cache file.
    pub fn with_deferred_cache(mut self) -> Self {
        self.defer_cache = true;
        self
    }

    /// Process a single file
    pub fn process(&self, file_path: &Path, modified_time: i64) -> Result<FileProcessResult> {
        let mut result = FileProcessResult::default();

        debug!(
            file = %file_path.display(),
            "Processing file"
        );

        // Skip oversized files before reading them into memory.
        let max_file_size = self.project_config.limits.max_file_size;
        if max_file_size > 0 {
            let file_size = std::fs::metadata(file_path).map(|m| m.len()).unwrap_or(0);
            if file_size > max_file_size {
                info!(
                    file = %file_path.display(),
                    file_size = file_size,
                    max_file_size = max_file_size,
                    "Skipping file larger than limits.max_file_size"
                );
                if let Some(ref reporter) = self.reporter {
                    reporter.report_skipped(file_path);
                }
                return Ok(result);
            }
        }

        let content = std::fs::read(file_path)?;

        // Skip binary files (magic number / NUL byte sniffing) before
        // spending memory on encoding detection and scanning.
        if crate::core::binary::is_likely_binary(&content) {
            debug!(
                file = %file_path.display(),
                "Skipping binary file detected by content sniffing"
            );
            if let Some(ref reporter) = self.reporter {
                reporter.report_skipped(file_path);
            }
            return Ok(result);
        }

        let file_hash = calculate_hash(&content);

        // Calculate config hash for cache validation
        let config_hash = calculate_config_hash(self.project_config);

        let cached_entry = self.cache.get(&file_hash, &config_hash)?;

        if let Some(entry) = cached_entry {
            if entry.is_valid(modified_time) && entry.is_translated {
                info!(
                    file = %file_path.display(),
                    "Cache hit - file already translated"
                );
                result.cached_files = 1;
                if let Some(ref reporter) = self.reporter {
                    reporter.report_cache_hit();
                    reporter.report_skipped(file_path);
                }
                return Ok(result);
            } else {
                debug!(
                    file = %file_path.display(),
                    "Cache expired or file modified, re-translating"
                );
            }
        } else {
            debug!(
                file = %file_path.display(),
                "Cache miss"
            );
            result.cache_misses = 1;
            if let Some(ref reporter) = self.reporter {
                reporter.report_cache_miss();
            }
        }

        let path_str = file_path.to_string_lossy();
        if !self.parser.can_parse(path_str.as_ref()) {
            debug!(
                file = %file_path.display(),
                "Skipping file with unsupported extension"
            );
            if let Some(ref reporter) = self.reporter {
                reporter.report_skipped(file_path);
            }
            return Ok(result);
        }

        let encoding_result = self.detector.detect_bytes(&content)?;
        let encoding = encoding_result.encoding;

        let utf8_content = if encoding != "UTF-8" {
            info!(
                file = %file_path.display(),
                original_encoding = %encoding,
                "Converting encoding to UTF-8"
            );
            self.encoder.to_utf8(&content, &encoding)?.into_bytes()
        } else {
            content.clone()
        };

        let output_encoding = if self.project_config.encoding.convert_to_utf8 {
            "UTF-8".to_string()
        } else {
            encoding.clone()
        };
        let file = File::new(
            file_path.to_path_buf(),
            utf8_content.clone(),
            output_encoding,
        );
        let mut units = self.parser.parse_file(&file)?;
        result.total_units = units.len();

        if let Some(ref reporter) = self.reporter {
            reporter.report_file(file_path, result.total_units);
        }

        info!(
            file = %file_path.display(),
            total_units = result.total_units,
            translatable_units = units.iter().filter(|u| u.should_translate).count(),
            "File parsed"
        );

        // Save a cache entry keyed by the file content that is now on disk.
        let save_cache = |hash: &str, mtime: i64| -> Result<()> {
            info!(file = %file_path.display(), "Saving cache entry");
            let mut cache_entry = CacheEntry::new(
                hash,
                file_path.to_string_lossy(),
                mtime,
                self.project_config.cache.mode.to_string(),
                self.cache.project_fingerprint(),
                &config_hash,
            );
            cache_entry.mark_as_translated();
            if self.defer_cache {
                self.cache.set_deferred(&cache_entry)?;
            } else {
                self.cache.set(&cache_entry)?;
            }

            // Keep a non-translated alias for the pre-translation content hash.
            // It preserves observability of the original file without causing a
            // stale hit if the file is ever reverted to its old content.
            if hash != file_hash.as_str() {
                let alias = CacheEntry::new(
                    file_hash.as_str(),
                    file_path.to_string_lossy(),
                    mtime,
                    self.project_config.cache.mode.to_string(),
                    self.cache.project_fingerprint(),
                    &config_hash,
                );
                if self.defer_cache {
                    self.cache.set_deferred(&alias)?;
                } else {
                    self.cache.set(&alias)?;
                }
            }

            info!(file = %file_path.display(), "Cache entry saved successfully");
            Ok(())
        };

        // Dry run (preview_only) must stay side-effect free: files that are
        // not going to be modified must not be committed to the cache as
        // "translated". Skipping the cache write here keeps a dry run from
        // leaving any entries behind (files that ARE previewed return early
        // at the preview branch below, which never reaches the cache).
        let save_cache_unless_preview = |hash: &str, mtime: i64| -> Result<()> {
            if self.project_config.writer.preview_only {
                debug!(
                    file = %file_path.display(),
                    "Preview mode: skipping cache entry for file without changes"
                );
                return Ok(());
            }
            save_cache(hash, mtime)
        };

        if units.is_empty() {
            debug!("No translatable content found");
            if let Some(ref reporter) = self.reporter {
                reporter.report_skipped(file_path);
            }
            // Save cache even for files with no translatable content
            if let Err(e) = save_cache_unless_preview(&file_hash, modified_time) {
                warn!(error = %e, "Failed to save cache entry");
            }
            return Ok(result);
        }

        let units_to_translate: Vec<_> = units.iter().filter(|u| u.should_translate).collect();
        let num_to_translate = units_to_translate.len();

        if num_to_translate == 0 {
            debug!("All units filtered, nothing to translate");
            result.skipped_units = units.len();
            if let Some(ref reporter) = self.reporter {
                reporter.report_skipped(file_path);
            }
            // Save cache even for files with no units to translate
            if let Err(e) = save_cache_unless_preview(&file_hash, modified_time) {
                warn!(error = %e, "Failed to save cache entry");
            }
            return Ok(result);
        }

        // Filter out empty content to avoid sending empty strings to LLM
        let texts: Vec<String> = units_to_translate
            .iter()
            .filter(|u| !u.content.trim().is_empty())
            .map(|u| u.content.clone())
            .collect();

        // Update count after filtering empty content
        let num_non_empty = texts.len();
        if num_non_empty < num_to_translate {
            let empty_count = num_to_translate - num_non_empty;
            warn!(
                file = %file_path.display(),
                empty_count = empty_count,
                "Filtered out translation units with empty content"
            );
        }

        debug!(units_count = texts.len(), "Translating units");

        // Skip translation if all content is empty after filtering
        if num_non_empty == 0 {
            warn!(
                file = %file_path.display(),
                "All translation units have empty content, skipping translation"
            );
            result.skipped_units = units.len();
            if let Some(ref reporter) = self.reporter {
                reporter.report_skipped(file_path);
            }
            // Save cache even for files with empty content
            if let Err(e) = save_cache_unless_preview(&file_hash, modified_time) {
                warn!(error = %e, "Failed to save cache entry");
            }
            return Ok(result);
        }

        if num_non_empty > 0 {
            info!(
                file = %file_path.display(),
                units_to_translate = num_non_empty,
                empty_filtered = num_to_translate - num_non_empty,
                "Translating units"
            );
        }

        // Multi-source handling: a single explicit source language is sent as-is;
        // multiple languages (or "auto"/empty) are sent as "auto" so the provider
        // detects the source per text. The local LanguageFilter already gated
        // which texts reach here based on the full source_langs set.
        let source_langs = self.project_config.get_source_langs();
        let source_lang_owned =
            if source_langs.len() == 1 && !source_langs[0].eq_ignore_ascii_case("auto") {
                source_langs[0].clone()
            } else {
                "auto".to_string()
            };
        let source_lang = source_lang_owned.as_str();

        let batch_result = self.translator.translate_batch_with_result(
            &texts,
            source_lang,
            &self.project_config.translate.target_lang,
        )?;

        // API calls count actual upstream requests (batches), not translation units
        result.api_calls = batch_result.total_batches;
        if let Some(ref reporter) = self.reporter {
            reporter.report_api_call(batch_result.total_batches);
        }

        info!(
            file = %file_path.display(),
            translated_units = batch_result.results.len(),
            api_calls = batch_result.total_batches,
            "Translation completed"
        );

        if batch_result.failed_count > 0 {
            let details = batch_result
                .errors
                .iter()
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
                .join("; ");
            return Err(TranslateError::Translation(format!(
                "{} of {} translation units failed for {}: {}",
                batch_result.failed_count,
                batch_result.total_count,
                file_path.display(),
                details
            )));
        }

        // Match translation results to units, skipping empty content
        let mut translate_idx = 0;
        for unit in units.iter_mut() {
            if unit.should_translate && !unit.content.trim().is_empty() {
                if let Some(translated) = batch_result
                    .results
                    .get(translate_idx)
                    .map(|r| r.translated_text.as_str())
                {
                    unit.set_translated(translated.to_string());
                    translate_idx += 1;
                }
            }
        }

        if translate_idx != num_non_empty {
            return Err(TranslateError::Translation(format!(
                "translation result count mismatch for {}: expected {}, got {}",
                file_path.display(),
                num_non_empty,
                translate_idx
            )));
        }

        // Update translated count to reflect actual non-empty translations
        result.translated_units = batch_result.success_count;

        // Check if any units were actually translated (content changed)
        let has_translations = units.iter().any(|u| {
            u.translated
                .as_ref()
                .map(|t| t != &u.content)
                .unwrap_or(false)
        });

        if !has_translations {
            debug!("No actual translations produced, skipping file write");
            if let Err(e) = save_cache_unless_preview(&file_hash, modified_time) {
                warn!(error = %e, "Failed to save cache entry");
            }
            return Ok(result);
        }

        if self.project_config.writer.preview_only {
            info!(
                file = %file_path.display(),
                "Dry run mode - showing preview"
            );
            self.translator
                .runtime()
                .block_on(async { self.writer.write(&file, &units).await })?;
            return Ok(result);
        }

        info!(
            file = %file_path.display(),
            "Writing file"
        );
        self.translator
            .runtime()
            .block_on(async { self.writer.write(&file, &units).await })?;
        result.was_written = true;
        info!(
            file = %file_path.display(),
            "File written successfully"
        );

        // Cache must only be committed after the translated content reached disk.
        // The cache key is the hash of the file as it now exists, not the
        // pre-translation content, otherwise the next run would never hit.
        let (cache_hash, cache_mtime) = match std::fs::read(file_path) {
            Ok(bytes) => {
                let hash = calculate_hash(&bytes);
                let mtime = std::fs::metadata(file_path)
                    .and_then(|metadata| metadata.modified())
                    .map(|time| {
                        time.duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_secs() as i64
                    })
                    .unwrap_or(modified_time);
                (hash, mtime)
            }
            Err(e) => {
                warn!(
                    file = %file_path.display(),
                    error = %e,
                    "Failed to read translated file for cache key, cache entry skipped"
                );
                (file_hash.clone(), modified_time)
            }
        };

        if let Err(e) = save_cache(&cache_hash, cache_mtime) {
            warn!(error = %e, "Failed to save cache entry after writing file");
        }

        info!(
            file = %file_path.display(),
            total_units = result.total_units,
            translated_units = result.translated_units,
            "File processing completed"
        );

        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_file_process_result_merge() {
        let mut result1 = FileProcessResult {
            total_units: 10,
            translated_units: 5,
            cached_files: 1,
            skipped_units: 2,
            errors: 0,
            was_written: true,
            api_calls: 1,
            cache_misses: 1,
        };

        let result2 = FileProcessResult {
            total_units: 8,
            translated_units: 4,
            cached_files: 1,
            skipped_units: 2,
            errors: 1,
            was_written: false,
            api_calls: 1,
            cache_misses: 1,
        };

        result1.merge(&result2);

        assert_eq!(result1.total_units, 18);
        assert_eq!(result1.translated_units, 9);
        assert_eq!(result1.cached_files, 2);
        assert_eq!(result1.skipped_units, 4);
        assert_eq!(result1.errors, 1);
        assert_eq!(result1.api_calls, 2);
        assert_eq!(result1.cache_misses, 2);
        assert!(result1.was_written); // Should remain true
    }

    #[test]
    fn test_file_process_result_default() {
        let result = FileProcessResult::default();

        assert_eq!(result.total_units, 0);
        assert_eq!(result.translated_units, 0);
        assert_eq!(result.cached_files, 0);
        assert_eq!(result.skipped_units, 0);
        assert_eq!(result.errors, 0);
        assert!(!result.was_written);
        assert_eq!(result.api_calls, 0);
        assert_eq!(result.cache_misses, 0);
    }
}
