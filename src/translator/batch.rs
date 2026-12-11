//! Batch translator with rate limiting
//!
//! This module provides batch translation with rate limiting and retry logic.
//! Uses static dispatch via TranslatorImpl for better performance.
//! Supports multiple translators with load balancing and failover.

use governor::{Quota, RateLimiter};
use std::num::NonZeroU32;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{RwLock, Semaphore};
use tracing::{debug, error, info, warn};

use crate::core::error::{Result, TranslateError};
use crate::parser::FormatProtector;
use crate::reporter::stats::SharedStats;
use crate::translator::common::{BatchOptions, BatchResult, LimitPolicy, TranslateResponse};
use crate::translator::{Translator, TranslatorImpl};

/// Translator entry with metadata for load balancing
#[derive(Debug)]
struct TranslatorEntry {
    translator: Arc<TranslatorImpl>,
    name: String,
    healthy: AtomicU64,
    failure_count: AtomicU64,
    failure_threshold: u32,
    health_check_enabled: bool,
}

impl TranslatorEntry {
    fn new(
        translator: Arc<TranslatorImpl>,
        failure_threshold: u32,
        health_check_enabled: bool,
    ) -> Self {
        let name = translator.name().to_string();
        Self {
            translator,
            name,
            healthy: AtomicU64::new(1),
            failure_count: AtomicU64::new(0),
            failure_threshold: failure_threshold.max(1),
            health_check_enabled,
        }
    }

    fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::Relaxed) == 1
    }

    fn mark_healthy(&self) {
        self.healthy.store(1, Ordering::Relaxed);
        self.failure_count.store(0, Ordering::Relaxed);
    }

    fn mark_unhealthy(&self) {
        self.healthy.store(0, Ordering::Relaxed);
    }

    fn increment_failure(&self) {
        let count = self.failure_count.fetch_add(1, Ordering::Relaxed) + 1;
        if self.health_check_enabled && count >= u64::from(self.failure_threshold) {
            self.mark_unhealthy();
        }
    }
}

/// Combined format-specifier protection for a single translation request.
///
/// Chains printf / Python brace / Rust brace / JS template `${...}` protectors
/// before the text is sent to any provider (DeepLX and Tencent have no
/// placeholder handling of their own; LLM providers additionally protect
/// `${...}`/`{{...}}` internally, which composes safely with the markers
/// produced here).
struct FormatGuard {
    entities: Vec<(usize, String)>,
    markdown_code: Vec<(usize, String)>,
    markdown_links: Vec<(usize, String)>,
    ruby: Vec<(usize, String)>,
    swift: Vec<(usize, String)>,
    shell: Vec<(usize, String)>,
    printf: Vec<(usize, String)>,
    python: Vec<(usize, String)>,
    rust: Vec<(usize, String)>,
    template: Vec<(usize, String)>,
}

impl FormatGuard {
    fn protect(text: &str) -> (String, Self) {
        // Markup and interpolation protectors run before the brace-based
        // protectors so constructs such as `#{name}` and `\(name)` are kept
        // as one unit.
        let (after_entities, entities) = FormatProtector::protect_html_entities(text);
        let (after_md_code, markdown_code) =
            FormatProtector::protect_markdown_code(&after_entities);
        let (after_md_links, markdown_links) =
            FormatProtector::protect_markdown_links(&after_md_code);
        let (after_ruby, ruby) = FormatProtector::protect_ruby_interpolation(&after_md_links);
        let (after_swift, swift) = FormatProtector::protect_swift_interpolation(&after_ruby);
        let (after_shell, shell) = FormatProtector::protect_shell_interpolation(&after_swift);
        let (after_printf, printf) = FormatProtector::protect_printf_format(&after_shell);
        let (after_python, python) = FormatProtector::protect_python_format(&after_printf);
        let (after_rust, rust) = FormatProtector::protect_rust_format(&after_python);
        let (after_template, template) = FormatProtector::protect_template_format(&after_rust);
        (
            after_template,
            Self {
                entities,
                markdown_code,
                markdown_links,
                ruby,
                swift,
                shell,
                printf,
                python,
                rust,
                template,
            },
        )
    }

    /// Restore specifiers in reverse order of protection.
    fn restore(&self, text: &str) -> String {
        let restored = FormatProtector::restore_template_format(text, &self.template);
        let restored = FormatProtector::restore_rust_format(&restored, &self.rust);
        let restored = FormatProtector::restore_python_format(&restored, &self.python);
        let restored = FormatProtector::restore_printf_format(&restored, &self.printf);
        let restored = FormatProtector::restore_shell_interpolation(&restored, &self.shell);
        let restored = FormatProtector::restore_swift_interpolation(&restored, &self.swift);
        let restored = FormatProtector::restore_ruby_interpolation(&restored, &self.ruby);
        let restored = FormatProtector::restore_markdown_links(&restored, &self.markdown_links);
        let restored = FormatProtector::restore_markdown_code(&restored, &self.markdown_code);
        FormatProtector::restore_html_entities(&restored, &self.entities)
    }
}

/// Batch translator with rate limiting and multi-provider support
/// Uses static dispatch via TranslatorImpl for better performance.
pub struct BatchTranslator {
    translators: Vec<TranslatorEntry>,
    current_index: AtomicU64,
    rate_limiter: Arc<
        RwLock<
            Option<
                RateLimiter<
                    governor::state::direct::NotKeyed,
                    governor::state::InMemoryState,
                    governor::clock::DefaultClock,
                >,
            >,
        >,
    >,
    semaphore: Arc<Semaphore>,
    max_retries: usize,
    limit_policy: LimitPolicy,
    shared_stats: Option<Arc<SharedStats>>,
    batch_size: usize,
}

struct ChunkOutcome {
    responses: Vec<TranslateResponse>,
    successful: usize,
    failures: Vec<String>,
}

impl BatchTranslator {
    /// Create a new batch translator with multiple translators
    pub fn new(translators: Vec<Arc<TranslatorImpl>>, options: BatchOptions) -> Self {
        Self::new_with_stats(translators, options, None)
    }

    /// Create a new batch translator with multiple translators and shared stats
    pub fn new_with_stats(
        translators: Vec<Arc<TranslatorImpl>>,
        options: BatchOptions,
        shared_stats: Option<Arc<SharedStats>>,
    ) -> Self {
        debug!(
            translator_count = translators.len(),
            "Creating batch translator"
        );
        let limit_policy = options.limit_policy.unwrap_or_default();

        debug!(
            rate_limit = limit_policy.rate_limit,
            workers = options.workers,
            max_retries = options.max_retries,
            "Batch translator configuration"
        );

        let rate_limiter = if limit_policy.rate_limit > 0 {
            let quota = Quota::per_second(
                NonZeroU32::new(limit_policy.rate_limit.max(1)).expect("max(1) is always non-zero"),
            );
            Some(RateLimiter::direct(quota))
        } else {
            None
        };

        let semaphore = Arc::new(Semaphore::new(options.workers.max(1)));

        let translator_entries: Vec<TranslatorEntry> = translators
            .into_iter()
            .map(|translator| {
                TranslatorEntry::new(
                    translator,
                    options.failure_threshold,
                    options.health_check_enabled,
                )
            })
            .collect();

        info!(
            translator_count = translator_entries.len(),
            rate_limiter_enabled = rate_limiter.is_some(),
            semaphore_permits = options.workers.max(1),
            "Batch translator created with multiple providers"
        );

        Self {
            translators: translator_entries,
            current_index: AtomicU64::new(0),
            rate_limiter: Arc::new(RwLock::new(rate_limiter)),
            semaphore,
            max_retries: options.max_retries.max(1),
            limit_policy,
            shared_stats,
            batch_size: options.batch_size.max(1),
        }
    }

    /// Set shared stats for collecting translator statistics
    pub fn set_shared_stats(&mut self, shared_stats: Arc<SharedStats>) {
        self.shared_stats = Some(shared_stats);
    }

    /// Set rate limit dynamically
    pub async fn set_rate_limit(&self, requests_per_second: u32) {
        let mut limiter = self.rate_limiter.write().await;
        if requests_per_second > 0 {
            let quota = Quota::per_second(
                NonZeroU32::new(requests_per_second.max(1)).expect("max(1) is always non-zero"),
            );
            *limiter = Some(RateLimiter::direct(quota));
        } else {
            *limiter = None;
        }
    }

    /// Update limit policy
    pub async fn update_limit_policy(&self, new_policy: LimitPolicy) {
        let mut limiter = self.rate_limiter.write().await;
        if new_policy.rate_limit > 0 {
            let quota = Quota::per_second(
                NonZeroU32::new(new_policy.rate_limit.max(1)).expect("max(1) is always non-zero"),
            );
            *limiter = Some(RateLimiter::direct(quota));
        } else {
            *limiter = None;
        }
    }

    /// Select next healthy translator using simple round-robin
    /// Check if text contains placeholder patterns (${...} or {...})
    fn contains_placeholder_patterns(text: &str) -> bool {
        // Check for template literal placeholders: ${...}
        if text.contains("${") && text.contains('}') {
            return true;
        }
        // Check for format string placeholders: {...}
        // But avoid matching {{ or }} which are escaped braces
        text.contains('{') && text.contains('}')
    }

    #[allow(dead_code)]
    fn select_translator(&self) -> Option<&TranslatorEntry> {
        self.select_translator_internal(false)
    }

    /// Select a translator with priority: DeepLX > Tencent > LLM
    /// DeepLX and Tencent handle placeholders well and are faster/cheaper
    /// LLM is used as fallback with placeholder protection mechanism
    fn select_translator_internal(&self, _has_placeholders: bool) -> Option<&TranslatorEntry> {
        let healthy_translators: Vec<&TranslatorEntry> =
            self.translators.iter().filter(|t| t.is_healthy()).collect();

        if healthy_translators.is_empty() {
            // If no healthy translators, try all translators
            let total = self.translators.len();
            if total == 0 {
                return None;
            }
            let index = self.current_index.fetch_add(1, Ordering::Relaxed) as usize % total;
            return self.translators.get(index);
        }

        // Priority 1: Try DeepLX first (best for placeholders, fast, cheap)
        if let Some(deeplx) = healthy_translators
            .iter()
            .find(|t| t.name.to_lowercase().contains("deeplx"))
        {
            return Some(*deeplx);
        }

        // Priority 2: Try Tencent Cloud (good for placeholders, fast)
        if let Some(tencent) = healthy_translators
            .iter()
            .find(|t| t.name.to_lowercase().contains("tencent"))
        {
            return Some(*tencent);
        }

        // Priority 3: LLM as fallback (with placeholder protection)
        if let Some(llm) = healthy_translators
            .iter()
            .find(|t| t.name.to_lowercase().contains("llm"))
        {
            return Some(*llm);
        }

        // Default: round-robin among healthy translators
        let index =
            self.current_index.fetch_add(1, Ordering::Relaxed) as usize % healthy_translators.len();
        healthy_translators.get(index).copied()
    }

    /// Translate a batch of texts
    ///
    /// This method processes texts in batches according to the configured batch_size.
    /// Each batch is sent to the translator as a single request, improving efficiency.
    pub async fn translate_batch(
        &self,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
    ) -> Result<BatchResult> {
        let start_time = Instant::now();
        let total_count = texts.len();
        let mut results = Vec::with_capacity(total_count);
        let mut errors = Vec::new();
        let mut success_count: usize = 0;
        let mut failed_count: usize = 0;
        let mut total_chars = 0;
        let mut total_latency_ms = 0u64;
        let api_calls = AtomicU64::new(0);

        // Process texts in batches
        let chunks: Vec<&[String]> = texts.chunks(self.batch_size).collect();
        let expected_batches = chunks.len();

        info!(
            total_texts = total_count,
            batch_size = self.batch_size,
            expected_batches = expected_batches,
            "Starting batch translation"
        );

        for (batch_idx, batch) in chunks.iter().enumerate() {
            let batch_start = Instant::now();
            let batch_chars: usize = batch.iter().map(|t| t.len()).sum();
            total_chars += batch_chars;

            // Acquire semaphore permit for concurrency control
            let _permit = self.semaphore.clone().acquire_owned().await.map_err(|e| {
                error!(error = %e, "Failed to acquire semaphore");
                TranslateError::Translation(format!("Failed to acquire semaphore: {}", e))
            })?;

            // Apply rate limiting
            {
                let limiter = self.rate_limiter.read().await;
                if let Some(ref limiter) = *limiter {
                    limiter.until_ready().await;
                }
            }

            // Translate the batch
            let outcome = self
                .translate_batch_chunk(batch, source_lang, target_lang, &api_calls)
                .await;

            let batch_latency = batch_start.elapsed().as_millis() as u64;
            total_latency_ms += batch_latency;

            success_count += outcome.successful;
            failed_count += outcome.failures.len();
            errors.extend(outcome.failures);
            results.extend(outcome.responses);

            debug!(
                batch_idx = batch_idx + 1,
                expected_batches = expected_batches,
                batch_size = batch.len(),
                successful = outcome.successful,
                "Batch completed"
            );
        }

        let processing_time = start_time.elapsed().as_millis() as u64;
        let actual_api_calls = api_calls.load(Ordering::Relaxed) as usize;
        let average_latency_ms = if actual_api_calls > 0 {
            total_latency_ms as f64 / actual_api_calls as f64
        } else {
            0.0
        };

        info!(
            total_count = total_count,
            success_count = success_count,
            failed_count = failed_count,
            actual_api_calls = actual_api_calls,
            expected_batches = expected_batches,
            processing_time_ms = processing_time,
            average_latency_ms = average_latency_ms,
            total_chars = total_chars,
            "Batch translation completed"
        );

        // API calls count: actual API calls made (tracked dynamically)
        // This should match the sum of translator_stats[].total_calls
        Ok(BatchResult {
            total_count,
            success_count,
            failed_count,
            results,
            errors,
            processing_time,
            total_chars,
            total_tokens: 0,
            average_latency_ms,
            total_batches: actual_api_calls,
        })
    }

    /// Translate a batch chunk (subset of texts)
    async fn translate_batch_chunk(
        &self,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
        api_calls: &AtomicU64,
    ) -> ChunkOutcome {
        let mut responses = Vec::with_capacity(texts.len());
        let mut successful = 0usize;
        let mut failures = Vec::new();

        // Try to translate the entire batch at once
        match self
            .translate_batch_request(texts, source_lang, target_lang, api_calls)
            .await
        {
            Ok(batch_responses) if batch_responses.len() == texts.len() => {
                successful = batch_responses.len();
                responses.extend(batch_responses);
                return ChunkOutcome {
                    responses,
                    successful,
                    failures,
                };
            }
            Ok(batch_responses) => {
                warn!(
                    expected = texts.len(),
                    actual = batch_responses.len(),
                    "Translator returned an unexpected number of results, falling back to individual translations"
                );
            }
            Err(e) => {
                warn!(
                    error = %e,
                    batch_size = texts.len(),
                    "Batch translation failed, falling back to individual translations"
                );
            }
        }

        // Fallback: translate each text individually
        for text in texts {
            match self
                .translate_with_retry(text, source_lang, target_lang, api_calls)
                .await
            {
                Ok(response) => {
                    successful += 1;
                    responses.push(response);
                }
                Err(e) => {
                    let preview: String = text.chars().take(80).collect();
                    error!(
                        error = %e,
                        text_length = text.len(),
                        "Individual translation failed"
                    );
                    failures.push(format!("{}: {}", preview, e));
                    responses.push(TranslateResponse {
                        original_text: text.clone(),
                        translated_text: text.clone(),
                        source_lang: source_lang.to_string(),
                        target_lang: target_lang.to_string(),
                        alternatives: Vec::new(),
                    });
                }
            }
        }

        ChunkOutcome {
            responses,
            successful,
            failures,
        }
    }

    /// Send a batch translation request to the translator
    async fn translate_batch_request(
        &self,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
        api_calls: &AtomicU64,
    ) -> Result<Vec<TranslateResponse>> {
        // Select translator with priority: DeepLX > Tencent > LLM
        // DeepLX and Tencent handle placeholders well naturally
        let has_placeholders = texts.iter().any(|t| Self::contains_placeholder_patterns(t));
        let entry = self
            .select_translator_internal(has_placeholders)
            .ok_or_else(|| TranslateError::Translation("No translator available".to_string()))?;

        debug!(
            batch_size = texts.len(),
            translator = %entry.name,
            "Sending batch translation request"
        );

        let start_time = Instant::now();
        let batch_chars: usize = texts.iter().map(|t| t.len()).sum();

        api_calls.fetch_add(1, Ordering::Relaxed);

        match entry
            .translator
            .translate(texts, source_lang, target_lang)
            .await
        {
            Ok(translated_texts) => {
                entry.mark_healthy();

                // Record successful batch translation statistics
                if let Some(ref shared_stats) = self.shared_stats {
                    let latency_ms = start_time.elapsed().as_millis() as u64;
                    shared_stats.record_translator_call(&entry.name, latency_ms, true, batch_chars);
                }

                let responses: Vec<TranslateResponse> = texts
                    .iter()
                    .zip(translated_texts.iter())
                    .map(|(original, translated)| TranslateResponse {
                        original_text: original.clone(),
                        translated_text: translated.clone(),
                        source_lang: source_lang.to_string(),
                        target_lang: target_lang.to_string(),
                        alternatives: Vec::new(),
                    })
                    .collect();

                Ok(responses)
            }
            Err(e) => {
                entry.increment_failure();

                // Record failed batch translation statistics
                if let Some(ref shared_stats) = self.shared_stats {
                    let latency_ms = start_time.elapsed().as_millis() as u64;
                    shared_stats.record_translator_call(
                        &entry.name,
                        latency_ms,
                        false,
                        batch_chars,
                    );
                }

                Err(e)
            }
        }
    }

    /// Translate with exponential backoff retry and failover
    async fn translate_with_retry(
        &self,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        api_calls: &AtomicU64,
    ) -> Result<TranslateResponse> {
        let mut last_error = None;
        let mut attempted_translators = std::collections::HashSet::new();
        let start_time = Instant::now();
        let mut final_translator_type: Option<String> = None;

        if self.translators.is_empty() {
            return Err(TranslateError::Translation(
                "No translator available".to_string(),
            ));
        }

        // Protect printf/Python/Rust/template placeholders before hitting any
        // provider so placeholders survive machine translation intact.
        let (protected_text, format_guard) = FormatGuard::protect(text);

        // Check if text contains placeholder patterns
        let has_placeholders = Self::contains_placeholder_patterns(text);

        for attempt in 0..self.max_retries {
            // Check character limit and split if needed
            if self.limit_policy.max_char_count > 0
                && protected_text.len() > self.limit_policy.max_char_count
            {
                let mut response = Box::pin(self.translate_with_split(
                    &protected_text,
                    source_lang,
                    target_lang,
                    api_calls,
                ))
                .await?;
                response.original_text = text.to_string();
                response.translated_text = format_guard.restore(&response.translated_text);
                return Ok(response);
            }

            // Select a translator that has not been attempted yet.
            // Prefer the configured priority, then fall back to any unattempted
            // translator so this loop can never spin forever on a healthy but
            // already-attempted provider.
            let entry = match self
                .select_translator_internal(has_placeholders)
                .filter(|entry| !attempted_translators.contains(&entry.name))
            {
                Some(entry) => entry,
                None => match self
                    .translators
                    .iter()
                    .find(|entry| !attempted_translators.contains(&entry.name))
                {
                    Some(entry) => entry,
                    None => break,
                },
            };

            attempted_translators.insert(entry.name.clone());
            final_translator_type = Some(entry.name.clone());

            debug!(
                attempt = attempt + 1,
                max_retries = self.max_retries,
                translator = %entry.name,
                "Attempting translation"
            );

            api_calls.fetch_add(1, Ordering::Relaxed);

            match entry
                .translator
                .translate(
                    std::slice::from_ref(&protected_text),
                    source_lang,
                    target_lang,
                )
                .await
            {
                Ok(translated) => {
                    if let Some(translated_text) = translated.first() {
                        entry.mark_healthy();

                        // Record statistics if shared stats is available
                        if let Some(ref shared_stats) = self.shared_stats {
                            let latency_ms = start_time.elapsed().as_millis() as u64;
                            if let Some(ref translator_type) = final_translator_type {
                                shared_stats.record_translator_call(
                                    translator_type,
                                    latency_ms,
                                    true,
                                    text.len(),
                                );
                            }
                        }

                        let restored_text = format_guard.restore(translated_text);
                        return Ok(TranslateResponse {
                            original_text: text.to_string(),
                            translated_text: restored_text,
                            source_lang: source_lang.to_string(),
                            target_lang: target_lang.to_string(),
                            alternatives: Vec::new(),
                        });
                    }
                }
                Err(e) => {
                    warn!(
                        attempt = attempt + 1,
                        translator = %entry.name,
                        error = %e,
                        "Translation attempt failed"
                    );
                    entry.increment_failure();
                    last_error = Some(e);

                    // Exponential backoff (starting from 1 second)
                    if attempt < self.max_retries - 1 {
                        let delay = Duration::from_millis(1000 * 2_u64.pow(attempt as u32));
                        tokio::time::sleep(delay).await;
                    }
                }
            }
        }

        // Record failed statistics if shared stats is available
        if let Some(ref shared_stats) = self.shared_stats {
            let latency_ms = start_time.elapsed().as_millis() as u64;
            if let Some(ref translator_type) = final_translator_type {
                shared_stats.record_translator_call(translator_type, latency_ms, false, text.len());
            }
        }

        Err(last_error.unwrap_or_else(|| {
            TranslateError::Translation("All retry attempts failed".to_string())
        }))
    }

    /// Translate with text splitting using hierarchical strategy
    async fn translate_with_split(
        &self,
        text: &str,
        source_lang: &str,
        target_lang: &str,
        api_calls: &AtomicU64,
    ) -> Result<TranslateResponse> {
        let chunks = self.split_text_hierarchical(text);
        let mut translated_chunks = Vec::with_capacity(chunks.len());

        for chunk in chunks {
            let result = self
                .translate_with_retry(&chunk, source_lang, target_lang, api_calls)
                .await?;
            translated_chunks.push(result.translated_text);
        }

        Ok(TranslateResponse {
            original_text: text.to_string(),
            translated_text: translated_chunks.join(""),
            source_lang: source_lang.to_string(),
            target_lang: target_lang.to_string(),
            alternatives: Vec::new(),
        })
    }

    /// Split text using hierarchical strategy: paragraph -> sentence -> character
    fn split_text_hierarchical(&self, text: &str) -> Vec<String> {
        let max_chars = self.limit_policy.split_max_chars;

        if text.len() <= max_chars {
            return vec![text.to_string()];
        }

        // Level 1: Split by paragraphs
        let paragraphs: Vec<&str> = text.split("\n\n").collect();
        let mut chunks: Vec<String> = Vec::new();

        for paragraph in paragraphs {
            let trimmed = paragraph.trim();
            if trimmed.is_empty() {
                continue;
            }

            if trimmed.len() <= max_chars {
                // Paragraph fits, add it directly
                if chunks
                    .last()
                    .map(|chunk| !chunk.ends_with("\n\n"))
                    .unwrap_or(false)
                {
                    chunks.push("\n\n".to_string());
                }
                chunks.push(trimmed.to_string());
            } else {
                // Paragraph too large, split by sentences
                let sentence_chunks = self.split_paragraph_by_sentences(trimmed, max_chars);
                chunks.extend(sentence_chunks);
            }
        }

        chunks
    }

    /// Split a paragraph by sentences, then by characters if needed
    fn split_paragraph_by_sentences(&self, paragraph: &str, max_chars: usize) -> Vec<String> {
        let sentences: Vec<&str> = paragraph.split(['.', '!', '?', '。', '！', '？']).collect();
        let mut chunks = Vec::new();
        let mut current_chunk = String::new();

        for sentence in sentences {
            let trimmed = sentence.trim();
            if trimmed.is_empty() {
                continue;
            }

            if trimmed.len() <= max_chars {
                // Sentence fits
                if current_chunk.len() + trimmed.len() + 1 > max_chars {
                    if !current_chunk.is_empty() {
                        chunks.push(current_chunk.clone());
                    }
                    current_chunk = trimmed.to_string();
                } else {
                    if !current_chunk.is_empty() {
                        current_chunk.push('.');
                    }
                    current_chunk.push_str(trimmed);
                }
            } else {
                // Sentence too large, split by characters (final guarantee)
                if !current_chunk.is_empty() {
                    chunks.push(current_chunk.clone());
                    current_chunk = String::new();
                }
                let char_chunks = self.split_by_chars(trimmed, max_chars);
                chunks.extend(char_chunks);
            }
        }

        if !current_chunk.is_empty() {
            chunks.push(current_chunk);
        }

        if chunks.is_empty() {
            chunks.push(paragraph.to_string());
        }

        chunks
    }

    /// Split by character count (final guarantee)
    fn split_by_chars(&self, text: &str, max_chars: usize) -> Vec<String> {
        text.chars()
            .collect::<Vec<_>>()
            .chunks(max_chars)
            .map(|chunk| chunk.iter().collect())
            .collect()
    }

    /// Get translator names
    pub fn name(&self) -> String {
        self.translators
            .iter()
            .map(|t| t.name.clone())
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Create a batch translator from multiple translator instances
/// Uses static dispatch via TranslatorImpl for better performance.
pub fn create_batch_translator(
    translators: Vec<Arc<TranslatorImpl>>,
    options: BatchOptions,
) -> BatchTranslator {
    BatchTranslator::new(translators, options)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_contains_placeholder_patterns() {
        // Template literal placeholders
        assert!(BatchTranslator::contains_placeholder_patterns(
            "Error: ${error}"
        ));
        assert!(BatchTranslator::contains_placeholder_patterns(
            "Hello ${name}, welcome!"
        ));

        // Format string placeholders
        assert!(BatchTranslator::contains_placeholder_patterns(
            "Hello {name}"
        ));
        assert!(BatchTranslator::contains_placeholder_patterns("Value: {0}"));

        // No placeholders
        assert!(!BatchTranslator::contains_placeholder_patterns(
            "Hello world"
        ));
        assert!(!BatchTranslator::contains_placeholder_patterns(
            "This is a test"
        ));
    }

    #[test]
    fn test_format_guard_protect_and_restore_roundtrip() {
        let text = "错误: %s, 值: {name}, 调试: {:?}, 变量: ${value}";
        let (protected, guard) = FormatGuard::protect(text);

        assert!(!protected.contains("%s"));
        assert!(!protected.contains("{name}"));
        assert!(!protected.contains("{:?}"));
        assert!(!protected.contains("${value}"));
        assert!(!protected.contains("错误: %"));

        let restored = guard.restore(&protected);
        assert_eq!(restored, text);
    }

    #[test]
    fn test_format_guard_noop_without_specifiers() {
        let text = "Hello world 你好，普通句子。";
        let (protected, guard) = FormatGuard::protect(text);

        assert_eq!(protected, text);
        assert_eq!(guard.restore(&protected), text);
    }

    #[test]
    fn test_format_guard_markup_and_interpolation_roundtrip() {
        let text = "实体 &nbsp; 代码 `x()` 链接 [链接](https://example.com/中文) \
                    Ruby #{name} Swift \\(value) Shell $HOME PowerShell $env:PATH 子命令 $(date)";
        let (protected, guard) = FormatGuard::protect(text);

        assert!(!protected.contains("&nbsp;"));
        assert!(!protected.contains("`x()`"));
        assert!(!protected.contains("](https://example.com/中文)"));
        assert!(!protected.contains("#{name}"));
        assert!(!protected.contains("\\(value)"));
        assert!(!protected.contains("$HOME"));
        assert!(!protected.contains("$env:PATH"));
        assert!(!protected.contains("$(date)"));

        assert_eq!(guard.restore(&protected), text);
    }
}
