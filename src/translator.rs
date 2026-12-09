//! Translation services
//!
//! This module provides translation services for multiple providers:
//! - DeepLX: Free translation service based on DeepL
//! - LLM: OpenAI-compatible API support
//! - Tencent: Tencent Cloud Machine Translation

pub mod batch;
pub mod common;
pub mod deeplx;
pub mod factory;
pub mod llm;
pub mod service;
pub mod tencent;
pub mod r#trait;

use crate::config::{global::GlobalConfig, project::ProjectConfig};
use crate::core::error::Result;
use crate::reporter::SharedStats;
use tracing::{info, warn};

// Re-export traits
pub use r#trait::{ProviderType, Translator, TranslatorImpl};

// Re-export common types
pub use common::{
    chars_to_tokens, tokens_to_chars, BatchOptions, BatchResult, DeepLXConfig, LLMConfig,
    LimitPolicy, TencentConfig, TranslateRequest, TranslateResponse,
};

// Re-export translators
pub use deeplx::DeepLXTranslator;
pub use llm::{
    MultiProviderTranslator, ProviderHealth, ProviderStats, SelectionStrategy,
    TokenEstimationConfig,
};
pub use tencent::TencentTranslator;

// Re-export factory
pub use factory::{create_translator_from_config, TranslatorConfig};

// Re-export batch translator
pub use batch::{create_batch_translator, BatchTranslator};

// Re-export sync translation service
pub use service::{BatchTranslationService, TranslationService};

/// Resolve the effective provider names for this run.
///
/// Priority (high → low):
/// 1. `global.enabled_providers` when non-empty (multi-provider pool / load balancing).
/// 2. `project.translate.provider` otherwise, so a project config can actually
///    select the provider instead of being ignored.
///
/// This is the single source of truth shared by the translation service factory,
/// `status` and `validate`, so what is reported matches what actually runs.
pub fn resolve_provider_names(
    global_config: &GlobalConfig,
    project_config: &ProjectConfig,
) -> Vec<String> {
    if !global_config.enabled_providers.is_empty() {
        global_config.enabled_providers.clone()
    } else {
        vec![project_config.translate.provider.to_string()]
    }
}

/// Create translator instance from global and project configs
/// Always creates all enabled translators for load balancing and failover
pub fn create_translation_service(
    global_config: &GlobalConfig,
    project_config: &ProjectConfig,
) -> Result<TranslationService> {
    create_translation_service_with_stats(global_config, project_config, None)
}

/// Create translator instance from global and project configs with shared stats
pub fn create_translation_service_with_stats(
    global_config: &GlobalConfig,
    project_config: &ProjectConfig,
    shared_stats: Option<std::sync::Arc<SharedStats>>,
) -> Result<TranslationService> {
    let enabled_providers = resolve_provider_names(global_config, project_config);
    info!(
        enabled_providers = ?enabled_providers,
        "Creating translation service with all enabled providers"
    );

    if enabled_providers.is_empty() {
        return Err(crate::core::error::TranslateError::Config(
            "At least one provider must be enabled".to_string(),
        ));
    }

    // Create all enabled translators
    let mut translators: Vec<std::sync::Arc<TranslatorImpl>> = Vec::new();

    for provider_str in &enabled_providers {
        let provider_type = match provider_str.parse::<ProviderType>() {
            Ok(pt) => pt,
            Err(e) => {
                warn!(provider = %provider_str, error = %e, "Skipping invalid provider");
                continue;
            }
        };

        // Special handling for LLM: use MultiProviderTranslator with all valid providers
        if provider_type == ProviderType::LLM {
            match create_llm_multi_provider_translator(global_config) {
                Ok(translator_impl) => {
                    translators.push(std::sync::Arc::new(translator_impl));
                    info!(provider = %provider_str, "LLM MultiProviderTranslator created successfully");
                }
                Err(e) => {
                    warn!(provider = %provider_str, error = %e, "Failed to create LLM translator");
                }
            }
            continue;
        }

        let translator_config = create_translator_config_for_provider(provider_type, global_config);

        match create_translator_from_config(&translator_config) {
            Ok(translator_impl) => {
                translators.push(std::sync::Arc::new(translator_impl));
                info!(provider = %provider_str, "Translator created successfully");
            }
            Err(e) => {
                warn!(provider = %provider_str, error = %e, "Failed to create translator");
            }
        }
    }

    if translators.is_empty() {
        return Err(crate::core::error::TranslateError::Config(
            "No valid translators could be created".to_string(),
        ));
    }

    // Create BatchTranslator with all enabled translators
    let batch_options = create_batch_options(global_config, project_config);
    let batch_translator =
        BatchTranslator::new_with_stats(translators, batch_options, shared_stats);

    let translator =
        TranslationService::with_batch_translator(std::sync::Arc::new(batch_translator))?;
    info!(
        translator_count = enabled_providers.len(),
        "Translation service created successfully with multiple providers"
    );
    Ok(translator)
}

/// Create LLM MultiProviderTranslator with all valid providers
pub fn create_llm_multi_provider_translator(
    global_config: &GlobalConfig,
) -> Result<TranslatorImpl> {
    // Filter valid LLM providers
    let valid_configs: Vec<_> = global_config
        .llm
        .providers
        .iter()
        .filter(|p| {
            // Check base_url
            if p.base_url.is_empty() || p.base_url.starts_with("${") {
                warn!(provider_id = %p.id, "Skipping LLM provider with empty or unresolved base_url");
                return false;
            }
            // Check api_keys - must have at least one valid key
            let has_valid_key = p.api_keys.iter().any(|k| {
                !k.is_empty() && !k.starts_with("${") && !k.to_lowercase().contains("your")
            });
            if !has_valid_key {
                warn!(provider_id = %p.id, "Skipping LLM provider with no valid API keys");
                return false;
            }
            // Check model
            let model_valid = if !p.model.is_empty() && !p.model.starts_with("${") {
                true
            } else if !p.model_list.is_empty() {
                // Use first valid model from model_list
                p.model_list.iter().any(|m| !m.is_empty() && !m.starts_with("${"))
            } else {
                false
            };
            if !model_valid {
                warn!(provider_id = %p.id, "Skipping LLM provider with no valid model");
                return false;
            }
            true
        })
        .cloned()
        .collect();

    if valid_configs.is_empty() {
        return Err(crate::core::error::TranslateError::Config(
            "No valid LLM providers found. Please check your configuration for valid base_url, api_keys, and model".to_string(),
        ));
    }

    info!(
        valid_provider_count = valid_configs.len(),
        total_provider_count = global_config.llm.providers.len(),
        "Creating MultiProviderTranslator with valid LLM providers"
    );

    let multi_translator = MultiProviderTranslator::new(&valid_configs, 3)?;
    Ok(TranslatorImpl::LLM(multi_translator))
}

/// Create translator configuration for a specific provider
fn create_translator_config_for_provider(
    provider: ProviderType,
    global_config: &GlobalConfig,
) -> TranslatorConfig {
    match provider {
        ProviderType::DeepLX => TranslatorConfig {
            provider: ProviderType::DeepLX,
            deeplx: Some(common::DeepLXConfig {
                api_url: global_config.deeplx.api_url.clone(),
                api_key: global_config.deeplx.api_key.clone(),
                proxy_url: global_config.deeplx.proxy_url.clone(),
                max_retries: global_config.deeplx.max_retries as usize,
            }),
            llm: None,
            tencent: None,
        },
        ProviderType::LLM => {
            // For LLM, we pass all valid provider configs
            // The MultiProviderTranslator will be created directly in create_translation_service
            TranslatorConfig {
                provider: ProviderType::LLM,
                deeplx: None,
                llm: None,
                tencent: None,
            }
        }
        ProviderType::Tencent => TranslatorConfig {
            provider: ProviderType::Tencent,
            deeplx: None,
            llm: None,
            tencent: Some(common::TencentConfig {
                secret_id: global_config.tencent.secret_id.clone().unwrap_or_default(),
                secret_key: global_config.tencent.secret_key.clone().unwrap_or_default(),
                region: global_config.tencent.region.clone(),
                endpoint: global_config.tencent.endpoint.clone(),
                project_id: global_config.tencent.project_id as i64,
                proxy_url: global_config.tencent.proxy_url.clone(),
                timeout: global_config.tencent.timeout,
                max_retries: global_config.tencent.max_retries as usize,
                untranslated_text: global_config.tencent.untranslated_text.clone(),
                term_repo_id_list: global_config.tencent.term_repo_id_list.clone(),
                sent_repo_id_list: global_config.tencent.sent_repo_id_list.clone(),
            }),
        },
    }
}

/// Create batch options for the translation service
fn create_batch_options(
    global_config: &GlobalConfig,
    project_config: &ProjectConfig,
) -> common::BatchOptions {
    let rate_limit = effective_rate_limit(global_config, project_config);

    let max_char_count = if global_config.limits.max_char_count > 0 {
        global_config.limits.max_char_count as usize
    } else {
        5000
    };

    common::BatchOptions {
        rate_limit,
        workers: project_config.translate.concurrency.max(1),
        max_retries: effective_max_retries(global_config, project_config),
        limit_policy: Some(common::LimitPolicy {
            rate_limit,
            max_char_count,
            split_max_chars: global_config.limits.split_max_chars as usize,
        }),
        batch_size: project_config.translate.batch_size.max(1),
        health_check_enabled: global_config.llm.health_check.enabled,
        failure_threshold: global_config.llm.health_check.failure_threshold,
    }
}

/// Effective retry count: the maximum configured `max_retries` among the
/// providers actually in use (falls back to 3 when none is configured).
fn effective_max_retries(global_config: &GlobalConfig, project_config: &ProjectConfig) -> usize {
    let mut retries = Vec::new();

    for provider in resolve_provider_names(global_config, project_config) {
        match provider.to_lowercase().as_str() {
            "deeplx" => retries.push(global_config.deeplx.max_retries as usize),
            "tencent" => retries.push(global_config.tencent.max_retries as usize),
            _ => {}
        }
    }

    retries.into_iter().filter(|r| *r > 0).max().unwrap_or(3)
}

/// Effective rate limit.
///
/// - When the global `[rate_limits].rate_limit` is explicitly set (> 0), keep the
///   conservative minimum across the global cap and all enabled providers.
/// - When it is unset (0, the default), follow the fastest enabled provider so a
///   multi-provider pool is not throttled by its slowest member.
fn effective_rate_limit(global_config: &GlobalConfig, project_config: &ProjectConfig) -> u32 {
    let mut provider_limits = Vec::new();

    for provider in resolve_provider_names(global_config, project_config) {
        match provider.to_lowercase().as_str() {
            "deeplx" => provider_limits.push(global_config.deeplx.rate_limit),
            "tencent" => provider_limits.push(global_config.tencent.rate_limit),
            "llm" => provider_limits.extend(
                global_config
                    .llm
                    .providers
                    .iter()
                    .map(|provider| provider.rate_limit),
            ),
            _ => {}
        }
    }

    let provider_limits: Vec<u32> = provider_limits
        .into_iter()
        .filter(|limit| *limit > 0)
        .collect();
    let global_limit = global_config.limits.rate_limit;

    if global_limit > 0 {
        // Explicit global cap: remain conservative and never exceed the slowest
        // configured provider or the cap itself.
        let mut limits = provider_limits;
        limits.push(global_limit);
        limits.into_iter().min().unwrap_or(10)
    } else {
        // No explicit global cap: use the fastest enabled provider, falling back
        // to 10 when nothing is configured.
        provider_limits.into_iter().max().unwrap_or(10)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::global::GlobalConfig;
    use crate::config::project::ProjectConfig;

    #[test]
    fn test_resolve_provider_names_prefers_enabled_pool() {
        let global = GlobalConfig {
            enabled_providers: vec!["deeplx".to_string(), "llm".to_string()],
            ..Default::default()
        };
        let project = ProjectConfig::default();
        assert_eq!(
            resolve_provider_names(&global, &project),
            vec!["deeplx", "llm"]
        );
    }

    #[test]
    fn test_resolve_provider_names_falls_back_to_project_provider() {
        let global = GlobalConfig::default(); // enabled_providers is empty
        let mut project = ProjectConfig::default();
        project.translate.provider = ProviderType::LLM;
        assert_eq!(resolve_provider_names(&global, &project), vec!["llm"]);
    }

    #[test]
    fn test_effective_rate_limit_uses_fastest_provider_when_global_unset() {
        let mut global = GlobalConfig {
            enabled_providers: vec!["deeplx".to_string(), "tencent".to_string()],
            ..Default::default()
        };
        global.limits.rate_limit = 0;
        global.deeplx.rate_limit = 10;
        global.tencent.rate_limit = 40;

        assert_eq!(effective_rate_limit(&global, &ProjectConfig::default()), 40);
    }

    #[test]
    fn test_effective_rate_limit_respects_explicit_global_cap() {
        let mut global = GlobalConfig {
            enabled_providers: vec!["deeplx".to_string(), "tencent".to_string()],
            ..Default::default()
        };
        global.limits.rate_limit = 5;
        global.deeplx.rate_limit = 10;
        global.tencent.rate_limit = 40;

        assert_eq!(effective_rate_limit(&global, &ProjectConfig::default()), 5);
    }

    #[test]
    fn test_effective_rate_limit_falls_back_to_ten() {
        let mut global = GlobalConfig {
            enabled_providers: vec!["deeplx".to_string()],
            ..Default::default()
        };
        global.limits.rate_limit = 0;
        global.deeplx.rate_limit = 0;

        assert_eq!(effective_rate_limit(&global, &ProjectConfig::default()), 10);
    }
}
