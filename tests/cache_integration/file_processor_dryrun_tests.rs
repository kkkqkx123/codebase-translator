//! Dry Run (preview_only) Side-Effect Tests
//!
//! A dry run must stay side-effect free: files that would not be modified
//! (no translatable content / all units filtered) must NOT be committed to
//! the cache as "translated". These are regression tests for the preview
//! cache fix in `workflow/file_processor.rs`.
//!
//! The counterpart tests with `preview_only = false` prove that the cache
//! skip is caused by preview mode itself, not by the file content.

use std::io::Write;

use codebase_translate::{
    config::{global::GlobalConfig, project::ProjectConfig},
    core::models::CacheMode,
    utils::hash::calculate_hash,
    workflow::{file_processor::FileProcessor, WorkflowBuilder},
};

/// Content with parseable units but nothing the pipeline would translate
/// (English-only comments, source_langs = zh).
const ENGLISH_ONLY_CONTENT: &str = "// English comment only\nfn main() { let s = \"english string\"; }\n";

/// Content with no extractable units at all (pure code, no comments).
const PURE_CODE_CONTENT: &str = "fn main() {}\n";

fn create_config(preview_only: bool) -> ProjectConfig {
    let mut config = ProjectConfig::default();
    config.translate.target_lang = "en".to_string();
    config.translate.source_langs = vec!["zh".to_string()];
    config.cache.enabled = true;
    config.cache.mode = CacheMode::Local;
    config.writer.preview_only = preview_only;
    config.writer.backup = false;
    config.include.patterns = vec!["**/*.rs".to_string()];
    config.exclude.respect_gitignore = false;
    config
}

/// Process `content` in a temp dir and return the cache lookup result for
/// the file's content hash.
fn process_and_lookup(preview_only: bool, content: &str) -> bool {
    let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let global_config = GlobalConfig::default();
    let project_config = create_config(preview_only);

    let test_file_path = temp_dir.path().join("test.rs");
    let mut file = std::fs::File::create(&test_file_path).unwrap();
    file.write_all(content.as_bytes()).unwrap();
    drop(file);

    let file_hash = calculate_hash(&std::fs::read(&test_file_path).unwrap());
    let modified_time = std::fs::metadata(&test_file_path)
        .unwrap()
        .modified()
        .unwrap()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;

    let builder = WorkflowBuilder::new(
        global_config,
        project_config,
        temp_dir.path().to_str().unwrap(),
    );
    let components = builder.build().expect("failed to build workflow components");
    let config_hash = codebase_translate::config::calculate_config_hash(builder.project_config());

    let processor = FileProcessor::new(
        &components.cache,
        &components.translator,
        &components.parser,
        &components.writer,
        &components.detector,
        &components.encoder,
        builder.project_config(),
        None,
    );

    let result = processor.process(&test_file_path, modified_time);
    assert!(
        result.is_ok(),
        "processing a file without translatable content must not fail: {:?}",
        result.err()
    );

    components
        .cache
        .get(&file_hash, &config_hash)
        .expect("cache lookup must not error")
        .is_some()
}

#[test]
fn test_dry_run_no_cache_for_units_filtered_out() {
    // Preview mode: a file whose units are all filtered out (nothing to
    // translate) must not be committed to the cache.
    assert!(
        !process_and_lookup(true, ENGLISH_ONLY_CONTENT),
        "dry run must not write cache entries for files without translatable units"
    );
}

#[test]
fn test_dry_run_no_cache_for_files_without_units() {
    // Preview mode: a file with no extractable units at all must not be
    // committed to the cache either.
    assert!(
        !process_and_lookup(true, PURE_CODE_CONTENT),
        "dry run must not write cache entries for files without extractable units"
    );
}

#[test]
fn test_normal_run_caches_units_filtered_out() {
    // Counterpart (no preview): the same file DOES get a cache entry, proving
    // the skip in the dry-run test above comes from preview mode.
    assert!(
        process_and_lookup(false, ENGLISH_ONLY_CONTENT),
        "real runs must still cache files without translatable units"
    );
}

#[test]
fn test_normal_run_caches_files_without_units() {
    // Counterpart (no preview): pure-code files get a cache entry as well.
    assert!(
        process_and_lookup(false, PURE_CODE_CONTENT),
        "real runs must still cache files without extractable units"
    );
}
