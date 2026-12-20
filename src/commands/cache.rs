use clap::Parser;
use tracing::debug;

use crate::{
    cache::CacheFactory,
    config::{global::GlobalConfig, project::ProjectConfig},
    core::error::Result,
};

use super::Command;

/// Show translation cache statistics (read-only).
///
/// Clearing the cache is handled by the `clean` command (`clean --cache`),
/// which additionally supports age filtering and dry runs.
#[derive(Parser, Debug)]
pub struct CacheArgs {
    #[arg(long, help = "Show detailed cache entries")]
    pub detailed: bool,
}

impl Command for CacheArgs {
    fn execute(&self, _global_config: &GlobalConfig, project_config: &ProjectConfig) -> Result<()> {
        execute_cache_command(project_config, self.detailed)
    }
}

fn execute_cache_command(project_config: &ProjectConfig, detailed: bool) -> Result<()> {
    let current_dir = std::env::current_dir()?;
    debug!(
        cache_dir = %project_config.cache.directory,
        cache_enabled = project_config.cache.enabled,
        "Creating cache instance"
    );
    let cache = CacheFactory::create(
        &project_config.cache,
        current_dir.to_string_lossy().as_ref(),
    )?;

    debug!("Retrieving cache statistics");
    let stats = cache.stats()?;
    // Statistics are the user-facing payload of this command, so they are
    // written directly to stdout instead of the tracing log; this keeps the
    // output visible even when `logging.output = "file"` filters info events.
    quiet_print!("Cache statistics:");
    quiet_print!("  Total entries: {}", stats.entry_count);
    quiet_print!("  Total size: {} bytes", stats.total_size);

    if detailed {
        debug!("Retrieving detailed cache entries");
        let mut entries = cache.list_entries()?;
        // Group by source file: consecutive entries for the same path read
        // as one logical file (multiple hashes can exist after config
        // changes), while hash-first ordering interleaves them.
        entries.sort_by(|a, b| a.file_path.cmp(&b.file_path));
        if entries.is_empty() {
            quiet_print!("  Detailed entries: (no entries)");
        } else {
            quiet_print!("  Detailed entries:");
            for entry in entries {
                quiet_print!("    - {}", entry.file_path);
                quiet_print!("      hash: {}", entry.file_hash);
            }
        }
    }

    Ok(())
}
