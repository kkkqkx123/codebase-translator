//! Translation Service - Async isolation layer
//!
//! This module provides a synchronous interface to the asynchronous translation
//! functionality. It encapsulates the async runtime and provides a clean boundary
//! between the sync and async parts of the codebase.
//!
//! Uses static dispatch via TranslatorImpl for better performance.

use std::sync::Arc;
use tracing::{debug, info};

use crate::core::error::{Result, TranslateError};
use crate::reporter::stats::SharedStats;
use crate::translator::batch::BatchTranslator;
use crate::translator::common::{BatchOptions, BatchResult, TranslateResponse};
use crate::translator::factory::{create_translator_from_config, TranslatorConfig};
use crate::translator::{Translator, TranslatorImpl};

/// Synchronous translation service that internally manages async operations
///
/// This struct provides a sync interface while handling all async translation
/// operations internally using a dedicated Tokio runtime.
/// Uses static dispatch via TranslatorImpl for better performance.
pub struct TranslationService {
    runtime: tokio::runtime::Runtime,
    batch_translator: Option<Arc<BatchTranslator>>,
    translator: Option<Arc<TranslatorImpl>>,
}

impl TranslationService {
    /// Create a new translation service with the given configuration
    ///
    /// # Arguments
    /// * `config` - Translator configuration
    ///
    /// # Returns
    /// A new TranslationService instance
    pub fn new(config: TranslatorConfig) -> Result<Self> {
        debug!("Creating translation service");
        let runtime = tokio::runtime::Runtime::new().map_err(|e| {
            TranslateError::Translation(format!("Failed to create Tokio runtime: {}", e))
        })?;

        debug!("Creating translator from config");
        let translator = runtime.block_on(async {
            // Note: factory creation is sync, but we prepare for async initialization
            create_translator_from_config(&config)
        })?;

        info!("Translation service created successfully");
        Ok(Self {
            runtime,
            batch_translator: None,
            translator: Some(Arc::new(translator)),
        })
    }

    /// Create a new translation service with batch translator
    ///
    /// # Arguments
    /// * `batch_translator` - Batch translator with rate limiting and retry logic
    ///
    /// # Returns
    /// A new TranslationService instance
    pub fn with_batch_translator(batch_translator: Arc<BatchTranslator>) -> Result<Self> {
        debug!("Creating translation service with batch translator");
        let runtime = tokio::runtime::Runtime::new().map_err(|e| {
            TranslateError::Translation(format!("Failed to create Tokio runtime: {}", e))
        })?;

        info!("Translation service created with batch translator");
        Ok(Self {
            runtime,
            batch_translator: Some(batch_translator),
            translator: None,
        })
    }

    /// Get the runtime used by this service
    ///
    /// Callers that need to run other async work (for example the file writer)
    /// should reuse this runtime instead of creating a new one per file.
    pub fn runtime(&self) -> &tokio::runtime::Runtime {
        &self.runtime
    }

    /// Translate a batch of texts
    ///
    /// # Arguments
    /// * `texts` - Texts to translate
    /// * `source_lang` - Source language code (or "AUTO")
    /// * `target_lang` - Target language code
    ///
    /// # Returns
    /// Translated texts in the same order as input
    pub fn translate_batch(
        &self,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
    ) -> Result<Vec<String>> {
        debug!(
            texts_count = texts.len(),
            source_lang = %source_lang,
            target_lang = %target_lang,
            "Translating batch of texts"
        );

        if let Some(ref batch_translator) = self.batch_translator {
            let texts = texts.to_vec();
            let source_lang = source_lang.to_string();
            let target_lang = target_lang.to_string();
            let batch_translator = batch_translator.clone();

            let result = self.runtime.block_on(async move {
                batch_translator
                    .translate_batch(&texts, &source_lang, &target_lang)
                    .await
            })?;

            debug!(
                translated_count = result.results.len(),
                failed_count = result.failed_count,
                "Batch translation completed with rate limiting"
            );
            if result.failed_count > 0 {
                return Err(TranslateError::Translation(format!(
                    "{} translation units failed",
                    result.failed_count
                )));
            }
            Ok(result
                .results
                .into_iter()
                .map(|r| r.translated_text)
                .collect())
        } else if let Some(ref translator) = self.translator {
            let texts = texts.to_vec();
            let source_lang = source_lang.to_string();
            let target_lang = target_lang.to_string();
            let translator = translator.clone();

            let result = self.runtime.block_on(async move {
                translator
                    .translate(&texts, &source_lang, &target_lang)
                    .await
            })?;

            debug!(
                translated_count = result.len(),
                "Batch translation completed"
            );
            Ok(result)
        } else {
            Err(TranslateError::Translation(
                "No translator configured".to_string(),
            ))
        }
    }

    /// Translate a batch of texts and return complete result with statistics
    ///
    /// # Arguments
    /// * `texts` - Texts to translate
    /// * `source_lang` - Source language code (or "AUTO")
    /// * `target_lang` - Target language code
    ///
    /// # Returns
    /// Complete BatchResult with translation texts and statistics
    pub fn translate_batch_with_result(
        &self,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
    ) -> Result<BatchResult> {
        debug!(
            texts_count = texts.len(),
            source_lang = %source_lang,
            target_lang = %target_lang,
            "Translating batch of texts with result"
        );

        if let Some(ref batch_translator) = self.batch_translator {
            let texts = texts.to_vec();
            let source_lang = source_lang.to_string();
            let target_lang = target_lang.to_string();
            let batch_translator = batch_translator.clone();

            let result = self.runtime.block_on(async move {
                batch_translator
                    .translate_batch(&texts, &source_lang, &target_lang)
                    .await
            })?;

            debug!(
                translated_count = result.results.len(),
                total_batches = result.total_batches,
                "Batch translation completed with statistics"
            );
            Ok(result)
        } else if let Some(ref translator) = self.translator {
            // Calculate total_chars before moving texts
            let total_chars: usize = texts.iter().map(|t| t.len()).sum();

            // Keep original references for later use
            let source_lang_ref = source_lang;
            let target_lang_ref = target_lang;

            let texts = texts.to_vec();
            let source_lang = source_lang_ref.to_string();
            let target_lang = target_lang_ref.to_string();
            // Clone for later use in results
            let source_lang_for_result = source_lang.clone();
            let target_lang_for_result = target_lang.clone();
            let translator = translator.clone();

            let start_time = std::time::Instant::now();
            let translated = self.runtime.block_on(async move {
                translator
                    .translate(&texts, &source_lang, &target_lang)
                    .await
            })?;
            let processing_time = start_time.elapsed().as_millis() as u64;

            debug!(
                translated_count = translated.len(),
                "Batch translation completed"
            );

            // Convert Vec<String> to BatchResult for backward compatibility
            let results: Vec<TranslateResponse> = translated
                .into_iter()
                .map(|translated_text| TranslateResponse {
                    original_text: String::new(),
                    translated_text,
                    source_lang: source_lang_for_result.clone(),
                    target_lang: target_lang_for_result.clone(),
                    alternatives: Vec::new(),
                })
                .collect();

            let results_count = results.len();
            Ok(BatchResult {
                total_count: results_count,
                success_count: results_count,
                failed_count: 0,
                results,
                errors: Vec::new(),
                processing_time,
                total_chars,
                total_tokens: 0,
                average_latency_ms: if results_count > 0 {
                    processing_time as f64 / results_count as f64
                } else {
                    0.0
                },
                total_batches: 1, // Single batch for non-batch translator
            })
        } else {
            Err(TranslateError::Translation(
                "No translator configured".to_string(),
            ))
        }
    }

    /// Translate a single text
    ///
    /// # Arguments
    /// * `text` - Text to translate
    /// * `source_lang` - Source language code (or "AUTO")
    /// * `target_lang` - Target language code
    ///
    /// # Returns
    /// Translated text
    pub fn translate_single(
        &self,
        text: &str,
        source_lang: &str,
        target_lang: &str,
    ) -> Result<String> {
        let text = text.to_string();
        let source_lang = source_lang.to_string();
        let target_lang = target_lang.to_string();

        if let Some(ref batch_translator) = self.batch_translator {
            let batch_translator = batch_translator.clone();
            self.runtime.block_on(async move {
                let result = batch_translator
                    .translate_batch(std::slice::from_ref(&text), &source_lang, &target_lang)
                    .await?;
                if result.failed_count > 0 {
                    return Err(TranslateError::Translation(format!(
                        "{} translation units failed",
                        result.failed_count
                    )));
                }
                if let Some(first) = result.results.first() {
                    Ok(first.translated_text.clone())
                } else {
                    Err(TranslateError::Translation(
                        "No translation result".to_string(),
                    ))
                }
            })
        } else if let Some(ref translator) = self.translator {
            let translator = translator.clone();
            self.runtime.block_on(async move {
                translator
                    .translate_single(&text, &source_lang, &target_lang)
                    .await
            })
        } else {
            Err(TranslateError::Translation(
                "No translator configured".to_string(),
            ))
        }
    }

    /// Check if the translation service is available
    pub fn is_available(&self) -> bool {
        if let Some(ref batch_translator) = self.batch_translator {
            self.runtime
                .block_on(async move { batch_translator.name() != "" })
        } else if let Some(ref translator) = self.translator {
            let translator = translator.clone();
            self.runtime
                .block_on(async move { translator.is_available().await })
        } else {
            false
        }
    }

    /// Set shared stats for collecting translator statistics
    pub fn set_shared_stats(&self, _shared_stats: Arc<SharedStats>) {
        // BatchTranslator is wrapped in Arc, so we need to get a mutable reference
        // This is a limitation of the current design
        // For now, we'll skip this as it would require changing the Arc to RwLock
        debug!("Cannot set shared stats on Arc<BatchTranslator>");
    }

    /// Get the translator name
    pub fn name(&self) -> String {
        if let Some(ref batch_translator) = self.batch_translator {
            batch_translator.name().to_string()
        } else if let Some(ref translator) = self.translator {
            translator.name().to_string()
        } else {
            "unknown".to_string()
        }
    }

    /// Get maximum input characters for this translator
    pub fn max_input_chars(&self) -> usize {
        if let Some(ref translator) = self.translator {
            translator.max_input_chars()
        } else if self.batch_translator.is_some() {
            // For batch translator, use a reasonable default
            // The actual limit depends on which provider is selected
            5000
        } else {
            0
        }
    }

    /// Check if this translator can handle text of given length
    pub fn can_handle(&self, text_len: usize) -> bool {
        let max = self.max_input_chars();
        max == 0 || text_len <= max
    }
}

impl Drop for TranslationService {
    fn drop(&mut self) {
        // Clean up translator resources
        if let Some(translator) = self.translator.clone() {
            let _ = self
                .runtime
                .block_on(async move { translator.close().await });
        }
    }
}

/// Batch translation service with rate limiting
///
/// This struct provides synchronous batch translation with built-in
/// rate limiting and retry logic.
/// Uses static dispatch via TranslatorImpl for better performance.
pub struct BatchTranslationService {
    runtime: tokio::runtime::Runtime,
    batch_translator: BatchTranslator,
}

impl BatchTranslationService {
    /// Create a new batch translation service with multiple translators
    pub fn new(translators: Vec<Arc<TranslatorImpl>>, options: BatchOptions) -> Result<Self> {
        let runtime = tokio::runtime::Runtime::new().map_err(|e| {
            TranslateError::Translation(format!("Failed to create Tokio runtime: {}", e))
        })?;

        let batch_translator = BatchTranslator::new(translators, options);

        Ok(Self {
            runtime,
            batch_translator,
        })
    }

    /// Translate a batch of texts with rate limiting
    pub fn translate_batch(
        &self,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
    ) -> Result<BatchResult> {
        let texts = texts.to_vec();
        let source_lang = source_lang.to_string();
        let target_lang = target_lang.to_string();

        self.runtime.block_on(async move {
            self.batch_translator
                .translate_batch(&texts, &source_lang, &target_lang)
                .await
        })
    }

    /// Set rate limit dynamically
    pub fn set_rate_limit(&self, requests_per_second: u32) {
        self.runtime.block_on(async move {
            self.batch_translator
                .set_rate_limit(requests_per_second)
                .await
        })
    }
}
