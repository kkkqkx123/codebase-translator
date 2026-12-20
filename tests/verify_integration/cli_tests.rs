//! Verify CLI-level Integration Tests
//!
//! Tests for `VerifyArgs::execute` — the actual command entry point — covering
//! category filtering (with the pipeline-semantics category mapping), the
//! `--all` annotation, `--output` file writing and the robustness rules
//! (oversized / binary / unreadable files are skipped instead of aborting the
//! whole run, mirroring the translate pipeline).

use std::fs;
use std::path::PathBuf;

use codebase_translate::commands::verify::{OutputFormat, VerifyArgs};
use codebase_translate::commands::Command;
use codebase_translate::config::global::GlobalConfig;
use codebase_translate::config::project::{
    ExcludeConfig, ExtractionConfig, FilterConfig, IncludeConfig, ProjectConfig, TranslateConfig,
};
use codebase_translate::core::error::TranslateError;
use tempfile::TempDir;

fn create_verify_project_config() -> ProjectConfig {
    ProjectConfig {
        translate: TranslateConfig {
            source_langs: vec!["zh".to_string()],
            target_lang: "en".to_string(),
            ..Default::default()
        },
        include: IncludeConfig {
            patterns: vec!["**/*".to_string()],
        },
        filter: FilterConfig {
            min_length: 1,
            max_length: 100000,
            ..Default::default()
        },
        extraction: ExtractionConfig {
            comments: true,
            doc_strings: true,
            string_literals: true,
            ..Default::default()
        },
        exclude: ExcludeConfig {
            respect_gitignore: false,
            ..Default::default()
        },
        ..Default::default()
    }
}

fn write_sample_source(dir: &TempDir) -> PathBuf {
    let path = dir.path().join("sample.rs");
    let content = "// 这是一个中文注释\n/// 这是文档字符串\nfn main() {\n    let s = \"english only\";\n}\n";
    fs::write(&path, content).expect("failed to write source file");
    path
}

fn build_args(
    dir: &TempDir,
    output: Option<String>,
    category: Option<String>,
    all: bool,
) -> VerifyArgs {
    VerifyArgs {
        path: dir.path().to_string_lossy().to_string(),
        pattern: None,
        extension: None,
        category,
        search: None,
        format: OutputFormat::Table,
        output,
        detailed: true,
        all,
        show_stats: true,
    }
}

fn run_verify(args: &VerifyArgs) -> codebase_translate::core::error::Result<()> {
    let global_config = GlobalConfig::default();
    args.execute(&global_config, &create_verify_project_config())
}

#[test]
fn test_verify_cli_writes_output_file() {
    let dir = tempfile::tempdir().unwrap();
    write_sample_source(&dir);
    let out_path = dir.path().join("verify_out.txt");
    let args = build_args(&dir, Some(out_path.to_string_lossy().to_string()), None, false);

    let result = run_verify(&args);
    assert!(result.is_ok(), "verify should succeed: {:?}", result.err());

    let content = fs::read_to_string(&out_path).expect("output file should exist");
    assert!(content.contains("=== Summary ==="), "should contain summary");
    assert!(
        content.contains("Total matches: "),
        "should contain match statistics"
    );
    // The Chinese comment must be picked up and categorized as "comment".
    assert!(content.contains("comment"), "should contain comment category");
    // Detailed table carries the Translate annotation column.
    assert!(content.contains("Translate"), "detailed table shows Translate column");
}

#[test]
fn test_verify_cli_category_docstring_filter() {
    let dir = tempfile::tempdir().unwrap();
    write_sample_source(&dir);
    let out_path = dir.path().join("verify_docstring.txt");
    let args = build_args(
        &dir,
        Some(out_path.to_string_lossy().to_string()),
        Some("docstring".to_string()),
        false,
    );

    run_verify(&args).expect("verify --category docstring should succeed");

    let content = fs::read_to_string(&out_path).unwrap();
    assert!(
        content.contains("docstring"),
        "docstring matches should appear in filtered output"
    );
    assert!(
        !content.contains("- comment:"),
        "comment category must be filtered out (category mapping is pipeline-accurate)"
    );
}

#[test]
fn test_verify_cli_all_agrees_with_default_on_extraction_layer_discards() {
    let dir = tempfile::tempdir().unwrap();
    write_sample_source(&dir);

    // Default mode: only units the pipeline would translate (Chinese ones).
    let out_default = dir.path().join("verify_default.txt");
    let args = build_args(&dir, Some(out_default.to_string_lossy().to_string()), None, false);
    run_verify(&args).expect("default verify should succeed");
    let content_default = fs::read_to_string(&out_default).unwrap();
    assert!(
        !content_default.contains("english only"),
        "English-only string should be filtered out by the language filter"
    );

    // Boundary behavior: the language filter discards non-source-language
    // regions at the extraction layer (regions_to_units drops the region
    // instead of emitting a should_translate=false unit), so `--all` cannot
    // surface them either — default and --all agree here.
    let out_all = dir.path().join("verify_all.txt");
    let args = build_args(&dir, Some(out_all.to_string_lossy().to_string()), None, true);
    run_verify(&args).expect("verify --all should succeed");
    let content_all = fs::read_to_string(&out_all).unwrap();
    assert!(
        !content_all.contains("english only"),
        "--all must stay consistent with the real pipeline (extraction-layer discards are invisible)"
    );
    assert!(
        content_all.contains("Translate"),
        "--all keeps the detailed annotation column"
    );
}

#[test]
fn test_verify_cli_skips_binary_files() {
    let dir = tempfile::tempdir().unwrap();
    write_sample_source(&dir);

    // A PNG-headed file would previously abort the whole verify run with a
    // decode error; now it must be skipped like the translate pipeline does.
    let png = dir.path().join("logo.png");
    let mut bytes = vec![0x89u8, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    bytes.extend_from_slice(b"\x00\x00\x00\x0dIHDRxxxx");
    fs::write(&png, &bytes).expect("failed to write binary file");

    let out_path = dir.path().join("verify_binary.txt");
    let args = build_args(&dir, Some(out_path.to_string_lossy().to_string()), None, false);

    let result = run_verify(&args);
    assert!(result.is_ok(), "verify must not abort on binary files: {:?}", result.err());

    let content = fs::read_to_string(&out_path).unwrap();
    assert!(
        content.contains("comment"),
        "text files next to the binary file must still be verified"
    );
}

#[test]
fn test_verify_cli_skips_oversized_files() {
    let dir = tempfile::tempdir().unwrap();
    write_sample_source(&dir);

    // A file exceeding limits.max_file_size is skipped, not a hard error.
    let big = dir.path().join("big.rs");
    fs::write(&big, vec![b'x'; 4096]).expect("failed to write oversized file");

    let mut config = create_verify_project_config();
    config.limits.max_file_size = 1024;

    let args = build_args(&dir, None, None, false);
    let global_config = GlobalConfig::default();
    let result = args.execute(&global_config, &config);
    assert!(result.is_ok(), "oversized files must be skipped, not fatal");
}

#[test]
fn test_verify_cli_nonexistent_path_is_error() {
    let dir = tempfile::tempdir().unwrap();
    let args = VerifyArgs {
        path: dir.path().join("does_not_exist").to_string_lossy().to_string(),
        ..build_args(&dir, None, None, false)
    };
    let result = run_verify(&args);
    assert!(
        matches!(result, Err(TranslateError::Io(_))),
        "nonexistent path should return an Io error, got: {:?}",
        result
    );
}
