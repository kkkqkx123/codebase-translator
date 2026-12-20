use clap::Parser;

use crate::{
    config::{global::GlobalConfig, project::ProjectConfig},
    core::error::Result,
    translator::{create_llm_multi_provider_translator, resolve_provider_names, TranslatorImpl},
};

use super::Command;

#[derive(Parser, Debug)]
pub struct StatusArgs {
    #[arg(long, help = "Show detailed provider information")]
    pub detailed: bool,
}

impl Command for StatusArgs {
    fn execute(&self, global_config: &GlobalConfig, project_config: &ProjectConfig) -> Result<()> {
        show_status(global_config, project_config, self.detailed)
    }
}

fn show_status(
    global_config: &GlobalConfig,
    project_config: &ProjectConfig,
    detailed: bool,
) -> Result<()> {
    quiet_print!("=== Translation Service Status ===");
    quiet_print!("");

    quiet_print!("Project Configuration:");
    quiet_print!(
        "  Target Language: {}",
        project_config.translate.target_lang
    );
    quiet_print!(
        "  Source Languages: {:?}",
        project_config.translate.source_langs
    );
    quiet_print!(
        "  Project Provider (fallback): {:?}",
        project_config.translate.provider
    );

    // Effective providers are the single source of truth used at runtime.
    let providers = resolve_provider_names(global_config, project_config);
    quiet_print!("  Effective Providers: {:?}", providers);
    quiet_print!("");

    for provider in &providers {
        match provider.to_lowercase().as_str() {
            "deeplx" => show_deeplx_status(global_config, detailed)?,
            "llm" => show_llm_status(global_config, detailed)?,
            "tencent" => show_tencent_status(global_config, detailed)?,
            other => quiet_print!("  Unknown provider: {}", other),
        }
    }

    quiet_print!("");
    quiet_print!("Cache Status:");
    quiet_print!("  Enabled: {}", project_config.cache.enabled);
    quiet_print!("  Directory: {}", project_config.cache.directory);
    quiet_print!("");

    Ok(())
}

fn show_deeplx_status(global_config: &GlobalConfig, detailed: bool) -> Result<()> {
    quiet_print!("=== DeepLX Provider ===");
    quiet_print!("  API URL: {}", global_config.deeplx.api_url);
    print_max_input_chars(global_config);

    if detailed {
        // No connectivity probe is performed here, so avoid claiming the
        // provider is "Active" — this reflects configuration only.
        quiet_print!("  Status: Configured (not verified)");
    }
    quiet_print!("");

    Ok(())
}

fn show_llm_status(global_config: &GlobalConfig, detailed: bool) -> Result<()> {
    quiet_print!("=== LLM Provider ===");
    quiet_print!("  Total Providers: {}", global_config.llm.providers.len());
    quiet_print!("");

    if global_config.llm.providers.is_empty() {
        quiet_print!("  No LLM providers configured");
        return Ok(());
    }

    match create_llm_multi_provider_translator(global_config) {
        Ok(TranslatorImpl::LLM(multi_translator)) => {
            let stats = multi_translator.get_router_stats();
            let capacity_threshold = stats["capacity_threshold"].as_u64().unwrap_or(0);
            let max_capacity = stats["max_capacity"].as_u64().unwrap_or(0);
            let strategy = stats["strategy"].as_str().unwrap_or("Unknown");

            quiet_print!("  Capacity Threshold: {} chars", capacity_threshold);
            quiet_print!("  Max Capacity: {} chars", max_capacity);
            quiet_print!("  Selection Strategy: {}", strategy);
            quiet_print!("");

            if detailed {
                quiet_print!("  Provider Details:");
                if let Some(providers) = stats["providers"].as_array() {
                    for (idx, provider) in providers.iter().enumerate() {
                        quiet_print!("    Provider {}:", idx + 1);
                        quiet_print!("      ID: {}", provider["id"].as_str().unwrap_or("Unknown"));
                        quiet_print!(
                            "      Max Chars: {}",
                            provider["max_chars"].as_u64().unwrap_or(0)
                        );
                        quiet_print!(
                            "      Rate Limit: {}",
                            provider["rate_limit"].as_u64().unwrap_or(0)
                        );
                    }
                }
                quiet_print!("");
            }

            quiet_print!("  Routing Logic:");
            quiet_print!(
                "    - Short texts (< {} chars): All providers",
                capacity_threshold
            );
            quiet_print!(
                "    - Long texts (>= {} chars): Capable providers only",
                capacity_threshold
            );
        }
        Ok(TranslatorImpl::DeepLX(_)) | Ok(TranslatorImpl::Tencent(_)) => {
            quiet_print!("  Unexpected translator type");
        }
        Err(e) => {
            quiet_print!("  Failed to initialize LLM translator: {}", e);
        }
    }

    quiet_print!("");

    Ok(())
}

fn show_tencent_status(global_config: &GlobalConfig, detailed: bool) -> Result<()> {
    quiet_print!("=== Tencent Cloud Provider ===");
    quiet_print!("  Region: {}", global_config.tencent.region);
    print_max_input_chars(global_config);

    if detailed {
        quiet_print!(
            "  Secret ID: {}",
            global_config
                .tencent
                .secret_id
                .as_deref()
                .unwrap_or("Not configured")
        );
        quiet_print!("  Status: Configured (not verified)");
    }
    quiet_print!("");

    Ok(())
}

/// Report the effective per-request input size limit from the global
/// `[rate_limits]` config. A `max_char_count` of 0 disables the global cap,
/// but each provider still enforces its own documented limit.
fn print_max_input_chars(global_config: &GlobalConfig) {
    let cap = global_config.limits.max_char_count;
    if cap > 0 {
        quiet_print!("  Max Input Chars: {} (global cap)", cap);
    } else {
        quiet_print!(
            "  Max Input Chars: Unlimited by global cap (provider-specific limits apply)"
        );
    }
}
