use clap::Parser;
use std::path::{Path, PathBuf};
use tracing::{debug, info, warn};

use crate::{
    cache::CacheFactory,
    config::{global::GlobalConfig, project::ProjectConfig},
    core::error::{Result, TranslateError},
    result_message,
};

use super::Command;

#[derive(Parser, Debug)]
pub struct CleanArgs {
    #[arg(long, help = "Clean cache files")]
    pub cache: bool,

    #[arg(long, help = "Clean backup files")]
    pub backup: bool,

    #[arg(long, help = "Clean translation report files (.translator/report_*)")]
    pub reports: bool,

    #[arg(long, help = "Clean cache, backup and report files")]
    pub all: bool,

    #[arg(long, help = "Only clean files older than N days")]
    pub older_than: Option<u32>,

    #[arg(long, help = "Dry run - show what would be deleted")]
    pub dry_run: bool,

    #[arg(long, help = "Backup directory path")]
    pub backup_dir: Option<String>,
}

impl Command for CleanArgs {
    fn execute(&self, _global_config: &GlobalConfig, project_config: &ProjectConfig) -> Result<()> {
        execute_clean_command(project_config, self)
    }
}

fn execute_clean_command(project_config: &ProjectConfig, args: &CleanArgs) -> Result<()> {
    let clean_cache = args.cache || args.all;
    let clean_backup = args.backup || args.all;
    let clean_reports = args.reports || args.all;

    if !clean_cache && !clean_backup && !clean_reports {
        // Usage error: returning InvalidArgument makes main() exit with code
        // 2, so scripts and CI can distinguish a misfired invocation from a
        // runtime failure. A plain success would hide the no-op completely.
        let message =
            "No clean targets specified. Use --cache, --backup, --reports, or --all".to_string();
        warn!("{}", message);
        return Err(TranslateError::InvalidArgument(message));
    }

    info!(
        cache = clean_cache,
        backup = clean_backup,
        reports = clean_reports,
        dry_run = args.dry_run,
        older_than_days = args.older_than,
        "Starting clean operation"
    );

    let current_dir = std::env::current_dir()?;

    if clean_cache {
        clean_cache_files(project_config, args, &current_dir)?;
    }

    if clean_backup {
        clean_backup_files(project_config, args, &current_dir)?;
    }

    if clean_reports {
        clean_report_files(args, &current_dir)?;
    }

    info!("Clean operation completed");
    Ok(())
}

fn clean_cache_files(
    project_config: &ProjectConfig,
    args: &CleanArgs,
    current_dir: &Path,
) -> Result<()> {
    info!("Cleaning cache files...");

    // NOTE: the binary cache always stores its file under the project-local
    // `.translator` directory (see `cache::util::resolve_cache_dir`), so cache
    // cleanup always targets that real location. There is intentionally no
    // `--cache-dir` override: it previously only affected the existence check
    // and dry-run listing while `cache.clear()` still wiped the configured
    // cache, silently disagreeing with the user's expectation.
    debug!("Creating cache instance");
    let cache = CacheFactory::create(
        &project_config.cache,
        current_dir.to_string_lossy().as_ref(),
    )?;

    if args.dry_run {
        debug!("Retrieving cache entries for dry run");
        let entries = cache.list_entries()?;
        let filtered = filter_by_age(&entries, args.older_than, current_dir)?;
        result_message(&format!(
            "Dry run: would delete {} cache entries",
            filtered.len()
        ));
        for entry in filtered {
            result_message(&format!("  - {}", entry.file_path));
        }
    } else if args.older_than.is_some() {
        // Selective clean: invalidate only entries whose source files are
        // older than the threshold. This branch previously called
        // `cache.clear()`, silently ignoring `--older-than` and wiping
        // everything, so it is deliberately filter-aware now.
        let entries = cache.list_entries()?;
        let filtered = filter_by_age(&entries, args.older_than, current_dir)?;
        debug!(
            older_than_days = args.older_than.unwrap_or(0),
            "Deleting cache entries matching the age threshold"
        );
        for entry in &filtered {
            result_message(&format!("  - {}", entry.file_path));
            cache.invalidate(&entry.file_hash)?;
        }
        result_message(&format!("Deleted {} cache entries", filtered.len()));
    } else {
        debug!("Clearing cache");
        cache.clear()?;
        result_message("Cache cleared successfully");
    }

    Ok(())
}

fn clean_backup_files(
    project_config: &ProjectConfig,
    args: &CleanArgs,
    current_dir: &Path,
) -> Result<()> {
    info!("Cleaning backup files...");

    let backup_dir = if let Some(dir) = &args.backup_dir {
        PathBuf::from(dir)
    } else if let Some(config_dir) = &project_config.writer.backup_dir {
        PathBuf::from(config_dir)
    } else {
        current_dir.join(".translator").join("backups")
    };

    debug!(backup_dir = %backup_dir.display(), "Backup directory");

    if !backup_dir.exists() {
        // Surface the no-op to the user (the matching `--reports` branch does
        // the same); a silent return made `clean --backup` look broken.
        result_message(&format!(
            "Backup directory does not exist: {} (nothing to clean)",
            backup_dir.display()
        ));
        info!("Backup directory does not exist: {}", backup_dir.display());
        return Ok(());
    }

    debug!("Finding backup files");
    let backup_files = find_backup_files(&backup_dir)?;
    debug!(found_files = backup_files.len(), "Backup files found");
    let filtered = filter_backup_files_by_age(&backup_files, args.older_than)?;

    if args.dry_run {
        result_message(&format!(
            "Dry run: would delete {} backup files",
            filtered.len()
        ));
        for file in &filtered {
            result_message(&format!("  - {}", file.display()));
        }
    } else {
        let mut deleted_count = 0;
        for file in filtered {
            if let Err(e) = std::fs::remove_file(&file) {
                warn!("Failed to delete {}: {}", file.display(), e);
            } else {
                deleted_count += 1;
            }
        }
        result_message(&format!("Deleted {} backup files", deleted_count));
    }

    Ok(())
}

fn find_backup_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut backup_files = Vec::new();

    if dir.is_dir() {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();

            if path.is_file() {
                let file_name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();
                if file_name.contains(".bak.")
                    || path
                        .extension()
                        .map(|ext| ext.to_string_lossy() == "bak")
                        .unwrap_or(false)
                {
                    backup_files.push(path);
                }
            } else if path.is_dir() {
                backup_files.extend(find_backup_files(&path)?);
            }
        }
    }

    Ok(backup_files)
}

/// Find generated report files (`report_*.txt` / `report_*.json`) in the
/// given directory. `translate` writes reports only to the top level of
/// `<project>/.translator`, so no recursion is needed.
fn find_report_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut report_files = Vec::new();

    if dir.is_dir() {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();

            if path.is_file() {
                let file_name = path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or_default();
                if file_name.starts_with("report_")
                    && (file_name.ends_with(".txt") || file_name.ends_with(".json"))
                {
                    report_files.push(path);
                }
            }
        }
    }

    Ok(report_files)
}

/// Clean generated translation reports from `<cwd>/.translator` (the same
/// directory `translate` writes `report_{timestamp}.txt` files to, matching
/// `cache::util::resolve_cache_dir` Local mode). Reports are plain generated
/// artifacts, so backup cleaning's age-filter / dry-run semantics apply.
fn clean_report_files(args: &CleanArgs, current_dir: &Path) -> Result<()> {
    info!("Cleaning report files...");

    let report_dir = current_dir.join(".translator");

    debug!(report_dir = %report_dir.display(), "Report directory");

    if !report_dir.exists() {
        result_message(&format!(
            "Report directory does not exist: {}",
            report_dir.display()
        ));
        return Ok(());
    }

    debug!("Finding report files");
    let report_files = find_report_files(&report_dir)?;
    debug!(found_files = report_files.len(), "Report files found");
    let filtered = filter_backup_files_by_age(&report_files, args.older_than)?;

    if args.dry_run {
        result_message(&format!(
            "Dry run: would delete {} report files",
            filtered.len()
        ));
        for file in &filtered {
            result_message(&format!("  - {}", file.display()));
        }
    } else {
        let mut deleted_count = 0;
        for file in filtered {
            if let Err(e) = std::fs::remove_file(&file) {
                warn!("Failed to delete {}: {}", file.display(), e);
            } else {
                deleted_count += 1;
            }
        }
        result_message(&format!("Deleted {} report files", deleted_count));
    }

    Ok(())
}

/// Filter entries by the modification time of their source files.
///
/// `project_root` is the directory that `entry.file_path` is relative to (the
/// source project root), so mtimes are checked where the sources actually
/// live. Joining them under the cache directory (the previous behavior)
/// almost never resolved to an existing file and made the filter a no-op.
fn filter_by_age(
    entries: &[crate::core::models::CacheEntryInfo],
    older_than_days: Option<u32>,
    project_root: &Path,
) -> Result<Vec<crate::core::models::CacheEntryInfo>> {
    if older_than_days.is_none() {
        return Ok(entries.to_vec());
    }

    let threshold =
        chrono::Utc::now() - chrono::Duration::days(i64::from(older_than_days.unwrap_or(0)));
    let mut filtered = Vec::new();

    for entry in entries {
        let file_path = project_root.join(&entry.file_path);
        if let Ok(metadata) = std::fs::metadata(&file_path) {
            if let Ok(modified) = metadata.modified() {
                let modified_time = chrono::DateTime::<chrono::Utc>::from(modified);
                if modified_time < threshold {
                    filtered.push(entry.clone());
                }
            }
        }
    }

    Ok(filtered)
}

fn filter_backup_files_by_age(
    files: &[PathBuf],
    older_than_days: Option<u32>,
) -> Result<Vec<PathBuf>> {
    if older_than_days.is_none() {
        return Ok(files.to_vec());
    }

    let threshold =
        chrono::Utc::now() - chrono::Duration::days(i64::from(older_than_days.unwrap_or(0)));
    let mut filtered = Vec::new();

    for file in files {
        if let Ok(metadata) = std::fs::metadata(file) {
            if let Ok(modified) = metadata.modified() {
                let modified_time = chrono::DateTime::<chrono::Utc>::from(modified);
                if modified_time < threshold {
                    filtered.push(file.clone());
                }
            }
        }
    }

    Ok(filtered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn create_test_project_config() -> ProjectConfig {
        ProjectConfig::default()
    }

    fn create_test_global_config() -> GlobalConfig {
        GlobalConfig::default()
    }

    fn create_temp_backup_dir() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);

        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("Time went backwards")
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::SeqCst);
        let pid = std::process::id();
        let temp_dir = std::env::temp_dir().join(format!(
            "translator_test_backups_{}_{}_{}",
            pid, timestamp, counter
        ));
        let _ = fs::remove_dir_all(&temp_dir);
        fs::create_dir_all(&temp_dir).expect("Failed to create temp backup dir");
        temp_dir
    }

    fn create_test_backup_file(dir: &Path, name: &str, _days_old: i64) -> PathBuf {
        let file_path = dir.join(format!("{}.bak", name));
        fs::write(&file_path, "test content").expect("Failed to write test file");

        file_path
    }

    fn cleanup_temp_dir(dir: &Path) {
        if dir.exists() {
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn test_clean_args_default() {
        let args = CleanArgs {
            cache: false,
            backup: false,
            reports: false,
            all: false,
            older_than: None,
            dry_run: false,
            backup_dir: None,
        };

        assert!(!args.cache);
        assert!(!args.backup);
        assert!(!args.all);
        assert!(args.older_than.is_none());
        assert!(!args.dry_run);
    }

    #[test]
    fn test_clean_args_with_options() {
        let args = CleanArgs {
            cache: true,
            backup: false,
            reports: false,
            all: false,
            older_than: Some(7),
            dry_run: true,
            backup_dir: Some("/tmp/backups".to_string()),
        };

        assert!(args.cache);
        assert!(!args.backup);
        assert!(!args.all);
        assert_eq!(args.older_than, Some(7));
        assert!(args.dry_run);
        assert_eq!(args.backup_dir, Some("/tmp/backups".to_string()));
    }

    #[test]
    fn test_find_backup_files_empty_dir() {
        let temp_dir = std::env::temp_dir().join("test_empty_backups");
        fs::create_dir_all(&temp_dir).expect("Failed to create temp dir");

        let result = find_backup_files(&temp_dir).expect("Failed to find backup files");
        assert!(result.is_empty());

        cleanup_temp_dir(&temp_dir);
    }

    #[test]
    fn test_find_backup_files_with_files() {
        let temp_dir = create_temp_backup_dir();

        create_test_backup_file(&temp_dir, "file1", 0);
        create_test_backup_file(&temp_dir, "file2", 0);
        fs::write(temp_dir.join("not_backup.txt"), "test content")
            .expect("Failed to write test file");

        let result = find_backup_files(&temp_dir).expect("Failed to find backup files");
        assert_eq!(result.len(), 2);

        cleanup_temp_dir(&temp_dir);
    }

    #[test]
    fn test_find_backup_files_recursive() {
        let temp_dir = create_temp_backup_dir();
        let sub_dir = temp_dir.join("subdir");
        fs::create_dir_all(&sub_dir).expect("Failed to create subdir");

        create_test_backup_file(&temp_dir, "file1", 0);
        create_test_backup_file(&sub_dir, "file2", 0);

        let result = find_backup_files(&temp_dir).expect("Failed to find backup files");
        assert_eq!(result.len(), 2);

        cleanup_temp_dir(&temp_dir);
    }

    #[test]
    fn test_filter_backup_files_by_age_no_filter() {
        let temp_dir = create_temp_backup_dir();

        let file1 = create_test_backup_file(&temp_dir, "file1", 0);
        let file2 = create_test_backup_file(&temp_dir, "file2", 0);

        let files = vec![file1.clone(), file2.clone()];
        let result =
            filter_backup_files_by_age(&files, None).expect("Failed to filter files by age");

        assert_eq!(result.len(), 2);

        cleanup_temp_dir(&temp_dir);
    }

    #[test]
    fn test_filter_by_age_no_filter() {
        let entries = vec![
            crate::core::models::CacheEntryInfo {
                file_hash: "hash1".to_string(),
                file_path: "file1".to_string(),
            },
            crate::core::models::CacheEntryInfo {
                file_hash: "hash2".to_string(),
                file_path: "file2".to_string(),
            },
        ];

        let temp_dir = std::env::temp_dir();
        let result = filter_by_age(&entries, None, &temp_dir).expect("Failed to filter by age");
        assert_eq!(result.len(), 2);
    }

    #[test]
    fn test_clean_command_no_targets() {
        let project_config = create_test_project_config();
        let args = CleanArgs {
            cache: false,
            backup: false,
            reports: false,
            all: false,
            older_than: None,
            dry_run: false,
            backup_dir: None,
        };

        let result = execute_clean_command(&project_config, &args);
        // No targets selected is a usage error now (exit code 2 via main).
        assert!(
            matches!(result, Err(TranslateError::InvalidArgument(_))),
            "expected InvalidArgument error, got: {:?}",
            result
        );
    }

    #[test]
    fn test_clean_command_with_cache_target() {
        let project_config = create_test_project_config();
        let args = CleanArgs {
            cache: true,
            backup: false,
            reports: false,
            all: false,
            older_than: None,
            dry_run: false,
            backup_dir: None,
        };

        let result = execute_clean_command(&project_config, &args);
        assert!(result.is_ok());
    }

    #[test]
    fn test_clean_command_with_all_target() {
        let project_config = create_test_project_config();
        let args = CleanArgs {
            cache: false,
            backup: false,
            reports: false,
            all: true,
            older_than: None,
            dry_run: false,
            backup_dir: None,
        };

        let result = execute_clean_command(&project_config, &args);
        assert!(result.is_ok());
    }

    #[test]
    fn test_clean_command_with_custom_backup_dir() {
        let temp_dir = create_temp_backup_dir();
        let project_config = create_test_project_config();

        let args = CleanArgs {
            cache: false,
            backup: true,
            reports: false,
            all: false,
            older_than: None,
            dry_run: false,
            backup_dir: Some(temp_dir.to_string_lossy().to_string()),
        };

        let result = execute_clean_command(&project_config, &args);
        assert!(result.is_ok());

        cleanup_temp_dir(&temp_dir);
    }

    #[test]
    fn test_clean_command_dry_run() {
        let temp_dir = create_temp_backup_dir();
        create_test_backup_file(&temp_dir, "file1", 0);

        let project_config = create_test_project_config();
        let args = CleanArgs {
            cache: false,
            backup: true,
            reports: false,
            all: false,
            older_than: None,
            dry_run: true,
            backup_dir: Some(temp_dir.to_string_lossy().to_string()),
        };

        let result = execute_clean_command(&project_config, &args);
        assert!(result.is_ok());

        let backup_files = find_backup_files(&temp_dir).expect("Failed to find backup files");
        assert_eq!(backup_files.len(), 1);

        cleanup_temp_dir(&temp_dir);
    }

    #[test]
    fn test_command_impl() {
        let project_config = create_test_project_config();
        let global_config = create_test_global_config();
        let args = CleanArgs {
            cache: true,
            backup: false,
            reports: false,
            all: false,
            older_than: None,
            dry_run: false,
            backup_dir: None,
        };

        let result = args.execute(&global_config, &project_config);
        assert!(result.is_ok());
    }

    /// Regression for `clean --cache --older-than N` (non dry-run): only the
    /// entries whose source files are older than the threshold must be
    /// invalidated instead of wiping the whole cache.
    #[test]
    fn test_clean_cache_older_than_is_selective() {
        use crate::core::models::{CacheConfig, CacheEntry};
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        let temp_dir = std::env::temp_dir().join(format!(
            "translator_test_clean_selective_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("Time went backwards")
                .as_nanos()
        ));
        std::fs::create_dir_all(&temp_dir).expect("Failed to create temp project dir");

        let old_file = temp_dir.join("old.rs");
        let new_file = temp_dir.join("new.rs");
        std::fs::write(&old_file, "fn old() {}").expect("Failed to write old file");
        std::fs::write(&new_file, "fn new() {}").expect("Failed to write new file");

        // Age the first file 30 days into the past (beyond the 7-day threshold).
        let old_mtime = SystemTime::now() - Duration::from_secs(30 * 24 * 3600);
        let times = std::fs::FileTimes::new()
            .set_accessed(old_mtime)
            .set_modified(old_mtime);
        std::fs::File::options()
            .write(true)
            .open(&old_file)
            .expect("Failed to open old file")
            .set_times(times)
            .expect("Failed to age old file");

        let cache_config = CacheConfig {
            enabled: true,
            ..CacheConfig::default()
        };
        let cache = CacheFactory::create(&cache_config, temp_dir.to_string_lossy().as_ref())
            .expect("Failed to create cache");

        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("Time went backwards")
            .as_secs() as i64;
        let entry = |hash: &str, path: &str| CacheEntry {
            file_hash: hash.to_string(),
            file_path: path.to_string(),
            last_modified: now_secs,
            is_translated: true,
            translation_timestamp: now_secs,
            created_at: SystemTime::now(),
            cache_mode: "local".to_string(),
            project_fingerprint: "test".to_string(),
            config_hash: "test".to_string(),
        };
        cache
            .set(&entry(&"a".repeat(64), "old.rs"))
            .expect("Failed to set old entry");
        cache
            .set(&entry(&"b".repeat(64), "new.rs"))
            .expect("Failed to set new entry");

        let project_config = create_test_project_config();
        let args = CleanArgs {
            cache: true,
            backup: false,
            reports: false,
            all: false,
            older_than: Some(7),
            dry_run: false,
            backup_dir: None,
        };

        let result = clean_cache_files(&project_config, &args, &temp_dir);
        assert!(result.is_ok());

        // `clean_cache_files` builds its own cache instance; reload from disk
        // (a fresh instance) to assert against the persisted state, since the
        // writer instance above keeps stale in-memory offsets after another
        // instance rewrote the file.
        let reloaded = CacheFactory::create(&cache_config, temp_dir.to_string_lossy().as_ref())
            .expect("Failed to reload cache");
        let remaining = reloaded.list_entries().expect("Failed to list entries");
        let hashes: Vec<&str> = remaining.iter().map(|e| e.file_hash.as_str()).collect();
        assert!(
            hashes == vec![&"b".repeat(64)],
            "only the old entry must be invalidated, got: {:?}",
            hashes
        );

        cleanup_temp_dir(&temp_dir);
    }

    /// `filter_by_age` must resolve entry paths against the project root (where
    /// the sources live), not the cache directory.
    #[test]
    fn test_filter_by_age_uses_project_root_mtime() {
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        let temp_dir = std::env::temp_dir().join(format!(
            "translator_test_filter_mtime_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("Time went backwards")
                .as_nanos()
        ));
        std::fs::create_dir_all(&temp_dir).expect("Failed to create temp project dir");

        let old_file = temp_dir.join("old.rs");
        std::fs::write(&old_file, "fn old() {}").expect("Failed to write old file");
        let old_mtime = SystemTime::now() - Duration::from_secs(30 * 24 * 3600);
        let times = std::fs::FileTimes::new()
            .set_accessed(old_mtime)
            .set_modified(old_mtime);
        std::fs::File::options()
            .write(true)
            .open(&old_file)
            .expect("Failed to open old file")
            .set_times(times)
            .expect("Failed to age old file");

        let entries = vec![crate::core::models::CacheEntryInfo {
            file_hash: "h1".to_string(),
            file_path: "old.rs".to_string(),
        }];

        let filtered = filter_by_age(&entries, Some(7), &temp_dir).expect("Failed to filter");
        assert_eq!(filtered.len(), 1, "the aged source file must be selected");

        let recent = vec![crate::core::models::CacheEntryInfo {
            file_hash: "h2".to_string(),
            file_path: "missing_or_new.rs".to_string(),
        }];
        let not_filtered = filter_by_age(&recent, Some(7), &temp_dir).expect("Failed to filter");
        assert!(not_filtered.is_empty(), "recent/missing files must be kept");

        cleanup_temp_dir(&temp_dir);
    }

    /// `clean --reports` targets only generated report files and leaves other
    /// files in `.translator` untouched; dry run must not delete anything.
    #[test]
    fn test_clean_report_files_dry_run_and_delete() {
        use std::time::{SystemTime, UNIX_EPOCH};

        let temp_dir = std::env::temp_dir().join(format!(
            "translator_test_clean_reports_{}_{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("Time went backwards")
                .as_nanos()
        ));
        let report_dir = temp_dir.join(".translator");
        fs::create_dir_all(&report_dir).expect("Failed to create report dir");
        fs::write(report_dir.join("report_20260101_000000.txt"), "report")
            .expect("Failed to write report file");
        fs::write(report_dir.join("cache.bin"), "cache").expect("Failed to write cache file");

        let dry_run_args = CleanArgs {
            cache: false,
            backup: false,
            reports: true,
            all: false,
            older_than: None,
            dry_run: true,
            backup_dir: None,
        };
        let result = clean_report_files(&dry_run_args, &temp_dir);
        assert!(result.is_ok());
        assert!(
            report_dir.join("report_20260101_000000.txt").exists(),
            "dry run must not delete report files"
        );

        let delete_args = CleanArgs {
            cache: false,
            backup: false,
            reports: true,
            all: false,
            older_than: None,
            dry_run: false,
            backup_dir: None,
        };
        clean_report_files(&delete_args, &temp_dir).expect("Failed to clean reports");
        assert!(
            !report_dir.join("report_20260101_000000.txt").exists(),
            "report file must be deleted"
        );
        assert!(
            report_dir.join("cache.bin").exists(),
            "non-report files must stay"
        );

        cleanup_temp_dir(&temp_dir);
    }
}
