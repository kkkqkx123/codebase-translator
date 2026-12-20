use clap::Parser;
use tracing::{debug, info};

use crate::{
    config::{global::GlobalConfig, project::ProjectConfig},
    core::error::{Result, TranslateError},
    result_message,
    translator::resolve_provider_names,
};

use super::Command;

#[derive(Parser, Debug)]
pub struct ValidateArgs;

impl Command for ValidateArgs {
    fn execute(&self, global_config: &GlobalConfig, project_config: &ProjectConfig) -> Result<()> {
        info!("Validating configuration");
        validate_config(global_config, project_config)?;
        result_message("Configuration is valid");

        Ok(())
    }
}

fn validate_config(global: &GlobalConfig, project: &ProjectConfig) -> Result<()> {
    debug!("Validating project configuration");

    if project.translate.target_lang.is_empty() {
        return Err(TranslateError::Config(
            "Target language cannot be empty".to_string(),
        ));
    }

    // Reuse the global validation (provider pool, credentials, logging).
    // Clone because validation may normalize/filter providers in place.
    let mut global_checked = global.clone();
    global_checked
        .validate()
        .map_err(|e| TranslateError::Config(format!("Global configuration invalid: {}", e)))?;

    // Validate the providers that will actually be used at runtime.
    let providers = resolve_provider_names(global, project);
    result_message(&format!("Effective providers: {:?}", providers));

    for provider in &providers {
        match provider.to_lowercase().as_str() {
            "deeplx" => {
                result_message(&format!(
                    "Using DeepLX provider at: {}",
                    global.deeplx.api_url
                ));
            }
            "llm" => {
                if global.llm.providers.is_empty() {
                    return Err(TranslateError::Config(
                        "No LLM providers configured".to_string(),
                    ));
                }
                result_message(&format!(
                    "Using LLM provider ({} providers)",
                    global.llm.providers.len()
                ));
            }
            "tencent" => {
                if global.tencent.secret_id.is_none() || global.tencent.secret_key.is_none() {
                    return Err(TranslateError::Config(
                        "Tencent Cloud requires secret_id and secret_key".to_string(),
                    ));
                }
                result_message("Using Tencent Cloud provider");
            }
            other => {
                return Err(TranslateError::Config(format!(
                    "Unknown provider: {}",
                    other
                )));
            }
        }
    }

    debug!("All configuration validations passed");
    Ok(())
}
