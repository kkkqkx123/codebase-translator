use serde::{Deserialize, Serialize};

use super::env::expand_env_vars;
use crate::config::global::LoggingConfig;
use crate::core::models::CacheConfig;
use crate::translator::common::{
    is_known_extract_lang, is_known_source_lang, is_supported_target_lang,
};
use crate::translator::ProviderType;
use tracing::debug;

/// Project-level configuration
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectConfig {
    /// Translation settings
    #[serde(default)]
    pub translate: TranslateConfig,
    /// Include patterns
    #[serde(default)]
    pub include: IncludeConfig,
    /// Exclude patterns
    #[serde(default)]
    pub exclude: ExcludeConfig,
    /// Filter settings
    #[serde(default)]
    pub filter: FilterConfig,
    /// Cache settings
    #[serde(default)]
    pub cache: CacheConfig,
    /// Writer settings
    #[serde(default)]
    pub writer: WriterConfig,
    /// Encoding detection settings
    #[serde(default)]
    pub encoding: EncodingConfig,
    /// Size limits
    #[serde(default)]
    pub limits: LimitsConfig,
    /// Extraction settings
    #[serde(default)]
    pub extraction: ExtractionConfig,
    /// Logging settings (optional, overrides global config)
    #[serde(default)]
    pub logging: Option<LoggingConfigPatch>,
}

/// Patch of logging settings coming from a project config file.
///
/// All fields are optional so that only explicitly provided values override the
/// global logging configuration. This replaces the previous "non-default value"
/// heuristic and makes it possible to explicitly set a field back to its default
/// value from a project config.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LoggingConfigPatch {
    #[serde(default)]
    pub level: Option<String>,
    #[serde(default)]
    pub output: Option<String>,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub span_events: Option<bool>,
}

impl LoggingConfigPatch {
    /// Apply the patch onto a logging configuration, overriding only set fields.
    pub fn apply(&self, base: &mut LoggingConfig) {
        if let Some(v) = &self.level {
            base.level = v.clone();
        }
        if let Some(v) = &self.output {
            base.output = v.clone();
        }
        if let Some(v) = &self.format {
            base.format = v.clone();
        }
        if let Some(v) = &self.file {
            base.file = Some(v.clone());
        }
        if let Some(v) = self.span_events {
            base.span_events = v;
        }
    }
}

impl ProjectConfig {
    /// Validate the project configuration
    pub fn validate(&mut self) -> Result<(), String> {
        // Normalize language codes before validation
        self.translate.normalize();

        debug!(
            provider = %self.translate.provider,
            target_lang = %self.translate.target_lang,
            cache_format = %self.cache.format,
            "Validating project configuration"
        );

        // Language settings: shared with the CLI override path so that both
        // entry points enforce the same rules (see TranslateConfig::validate_lang).
        self.translate.validate_lang()?;

        // filter.extract_languages only participates in local script filtering;
        // unknown codes would silently pass everything through (see
        // LanguageOnlyFilter), so reject them at startup like invalid
        // globs/regexes below.
        for lang in &self.filter.extract_languages {
            if !is_known_extract_lang(lang) {
                return Err(format!(
                    "unknown extract language '{}' in filter.extract_languages (known: en, en-us, en-gb, zh, zh-cn, zh-tw, hans, hant, ja, ko, ar, ru, uk, bg)",
                    lang
                ));
            }
        }

        // Validate glob patterns so that a typo does not get silently ignored
        // later during scanning.
        for pattern in &self.include.patterns {
            if let Err(e) = globset::Glob::new(pattern) {
                return Err(format!("invalid include glob '{}': {}", pattern, e));
            }
        }
        for pattern in &self.exclude.patterns {
            if let Err(e) = globset::Glob::new(pattern) {
                return Err(format!("invalid exclude glob '{}': {}", pattern, e));
            }
        }

        // Validate regex-based filters.
        let check_regexes = |field: &str, patterns: &[String]| -> Result<(), String> {
            for p in patterns {
                regex::Regex::new(p)
                    .map_err(|e| format!("invalid regex in {}: '{}': {}", field, p, e))?;
            }
            Ok(())
        };
        check_regexes("filter.exclude_patterns", &self.filter.exclude_patterns)?;
        check_regexes("filter.include_patterns", &self.filter.include_patterns)?;
        check_regexes(
            "filter.placeholder_patterns",
            &self.filter.placeholder_patterns,
        )?;
        check_regexes("filter.code_patterns", &self.filter.code_patterns)?;

        // Validate regexes in user-defined extraction patterns so that a typo
        // fails fast at startup instead of being silently skipped during
        // parsing (the coordinator drops matchers whose regex fails to
        // compile).
        for pattern in &self.extraction.custom_patterns {
            if let Err(e) = regex::Regex::new(&pattern.regex) {
                return Err(format!(
                    "invalid regex in extraction.custom_patterns '{}' (name: '{}'): {}",
                    pattern.regex, pattern.name, e
                ));
            }
        }

        let check_sm_regex = |sm_name: &str, field: &str, p: &str| -> Result<(), String> {
            regex::Regex::new(p)
                .map(|_| ())
                .map_err(|e| {
                    format!(
                        "invalid regex in extraction.state_machine_patterns '{}' (name: '{}'): {}",
                        field, sm_name, e
                    )
                })
        };
        for sm in &self.extraction.state_machine_patterns {
            if let ExtractionRule::Regex {
                pattern: rule_pattern,
                ..
            } = &sm.extraction_rule
            {
                check_sm_regex(&sm.name, "extraction_rule.regex", rule_pattern)?;
            }
            for state in &sm.states {
                check_sm_regex(&sm.name, &format!("states[{}].regex", state.name), &state.regex)?;
                for transition in &state.transitions {
                    if let Some(condition) = &transition.condition {
                        check_sm_regex(
                            &sm.name,
                            &format!("states[{}].transitions", state.name),
                            condition,
                        )?;
                    }
                }
            }
        }

        debug!("Project configuration validated successfully");
        Ok(())
    }

    /// Normalize file patterns by trimming whitespace
    pub fn normalize_patterns(&mut self) {
        for pattern in &mut self.include.patterns {
            *pattern = pattern.trim().to_string();
        }
        for pattern in &mut self.exclude.patterns {
            *pattern = pattern.trim().to_string();
        }
    }

    /// Expand `${VAR}` placeholders in string-valued project settings.
    ///
    /// Project configuration is parsed first and expanded afterwards so that a
    /// value containing quotes or newlines cannot break the TOML document.
    pub fn expand_env_vars(&mut self) {
        self.translate.target_lang = expand_env_vars(&self.translate.target_lang);
        for lang in &mut self.translate.source_langs {
            *lang = expand_env_vars(lang);
        }
        for pattern in &mut self.include.patterns {
            *pattern = expand_env_vars(pattern);
        }
        for pattern in &mut self.exclude.patterns {
            *pattern = expand_env_vars(pattern);
        }
        for pattern in &mut self.exclude.gitignore_patterns {
            *pattern = expand_env_vars(pattern);
        }
        self.cache.directory = expand_env_vars(&self.cache.directory);
        if let Some(dir) = &mut self.writer.backup_dir {
            *dir = expand_env_vars(dir);
        }
        for keyword in &mut self.filter.exclude_keywords {
            *keyword = expand_env_vars(keyword);
        }
        for pattern in &mut self.filter.exclude_patterns {
            *pattern = expand_env_vars(pattern);
        }
        for pattern in &mut self.filter.include_patterns {
            *pattern = expand_env_vars(pattern);
        }
        for pattern in &mut self.filter.placeholder_patterns {
            *pattern = expand_env_vars(pattern);
        }
        for pattern in &mut self.filter.code_patterns {
            *pattern = expand_env_vars(pattern);
        }
        for lang in &mut self.filter.extract_languages {
            *lang = expand_env_vars(lang);
        }
        for pattern in &mut self.extraction.custom_patterns {
            pattern.regex = expand_env_vars(&pattern.regex);
            for ext in &mut pattern.file_extensions {
                *ext = expand_env_vars(ext);
            }
        }
        for pattern in &mut self.extraction.state_machine_patterns {
            pattern.initial_state = expand_env_vars(&pattern.initial_state);
            for state in &mut pattern.accepting_states {
                *state = expand_env_vars(state);
            }
            if let ExtractionRule::Regex {
                pattern: rule_pattern,
                ..
            } = &mut pattern.extraction_rule
            {
                *rule_pattern = expand_env_vars(rule_pattern);
            }
            for state in &mut pattern.states {
                state.regex = expand_env_vars(&state.regex);
                for transition in &mut state.transitions {
                    if let Some(condition) = &mut transition.condition {
                        *condition = expand_env_vars(condition);
                    }
                }
            }
        }
    }

    /// Get source languages list
    pub fn get_source_langs(&self) -> Vec<String> {
        if !self.translate.source_langs.is_empty() {
            self.translate.source_langs.clone()
        } else {
            // Keep the lowercase form used by TranslateConfig::default();
            // all AUTO checks are case-insensitive, but consistency avoids
            // two spellings of the same default.
            vec!["auto".to_string()]
        }
    }

    /// Get include patterns, returning defaults if empty
    pub fn get_include_patterns(&self) -> Vec<String> {
        if !self.include.patterns.is_empty() {
            self.include.patterns.clone()
        } else {
            default_include_patterns()
        }
    }

    /// Get exclude patterns, always merging in the built-in directory patterns.
    ///
    /// User-configured patterns are kept, and the built-in exclusions
    /// (`.git`, `node_modules`, `target`, ...) are appended when missing, so
    /// users can never accidentally disable the built-in protection.
    pub fn get_exclude_patterns(&self) -> Vec<String> {
        let mut patterns = self.exclude.patterns.clone();
        for pattern in builtin_exclude_patterns() {
            if !patterns.contains(&pattern) {
                patterns.push(pattern);
            }
        }
        patterns
    }
}

/// Translation configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslateConfig {
    /// Source language codes to translate from
    #[serde(default)]
    pub source_langs: Vec<String>,
    /// Target language code to translate to
    pub target_lang: String,
    /// Translation provider to use
    #[serde(default)]
    pub provider: ProviderType,
    /// Batch size for translation API calls
    #[serde(default = "default_batch_size")]
    pub batch_size: usize,
    /// Concurrent translation requests
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
}

impl TranslateConfig {
    /// Normalize language codes to lowercase
    ///
    /// This ensures consistent language code format across all translators.
    /// Different translation APIs have different requirements for language code casing:
    /// - Tencent: requires lowercase ("en", "zh")
    /// - DeepLX: accepts uppercase ("EN", "ZH")
    /// - LLM: flexible, uses language names
    ///
    /// The casing differences are handled per-provider by
    /// `translator::common` mapping functions; here codes are stored in
    /// lowercase so filtering and cache hashing stay consistent regardless
    /// of whether a value came from the config file or the CLI.
    pub fn normalize(&mut self) {
        // Normalize target language to lowercase
        self.target_lang = self.target_lang.trim().to_lowercase();

        // Normalize source languages to lowercase
        for lang in &mut self.source_langs {
            *lang = lang.trim().to_lowercase();
        }
        self.source_langs.retain(|lang| !lang.is_empty());
    }

    /// Validate language-related settings.
    ///
    /// - `target_lang` must be non-empty, not "auto", and one of the
    ///   supported target languages (see
    ///   `translator::common::is_supported_target_lang`);
    /// - every `source_langs` entry must be a known source language code.
    ///
    /// Called from `ProjectConfig::validate()` and again after CLI overrides
    /// (which bypass the loader's validation) so that `--target-lang AUTO`
    /// or a typo'd source code fails fast instead of silently degrading
    /// filtering behavior.
    pub fn validate_lang(&self) -> Result<(), String> {
        if self.target_lang.is_empty() {
            return Err("target language is required".to_string());
        }
        if self.target_lang == "auto" {
            return Err("target language cannot be auto".to_string());
        }
        if !is_supported_target_lang(&self.target_lang) {
            return Err(format!(
                "unsupported target language '{}' (supported: en, zh, ja, ko, de, fr, es, it, pt, ru)",
                self.target_lang
            ));
        }
        for lang in &self.source_langs {
            if !is_known_source_lang(lang) {
                return Err(format!(
                    "unknown source language '{}' (known: auto, en, en-us, en-gb, zh, zh-cn, zh-tw, hans, hant, ja, ko, de, fr, es, it, pt, ru, uk, bg, ar)",
                    lang
                ));
            }
        }
        Ok(())
    }
}

impl Default for TranslateConfig {
    fn default() -> Self {
        Self {
            source_langs: vec!["auto".to_string()],
            target_lang: "en".to_string(),
            provider: ProviderType::DeepLX,
            batch_size: default_batch_size(),
            concurrency: default_concurrency(),
        }
    }
}

/// Writer configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WriterConfig {
    /// Create backups before writing
    #[serde(default = "default_true")]
    pub backup: bool,
    /// Backup directory
    #[serde(default)]
    pub backup_dir: Option<String>,
    /// Preview only mode (don't actually write)
    #[serde(default)]
    pub preview_only: bool,
    /// Max concurrent writes
    #[serde(default = "default_max_concurrent_writes")]
    pub max_concurrent_writes: usize,
    /// Preserve original formatting
    #[serde(default = "default_true")]
    pub preserve_formatting: bool,
}

impl Default for WriterConfig {
    fn default() -> Self {
        Self {
            backup: true,
            backup_dir: None,
            preview_only: false,
            max_concurrent_writes: default_max_concurrent_writes(),
            preserve_formatting: true,
        }
    }
}

fn default_include_patterns() -> Vec<String> {
    vec![
        "**/*.c".to_string(),
        "**/*.cpp".to_string(),
        "**/*.h".to_string(),
        "**/*.hpp".to_string(),
        "**/*.go".to_string(),
        "**/*.java".to_string(),
        "**/*.js".to_string(),
        "**/*.ts".to_string(),
        "**/*.tsx".to_string(),
        "**/*.jsx".to_string(),
        "**/*.py".to_string(),
        "**/*.rs".to_string(),
    ]
}

fn default_batch_size() -> usize {
    50
}

fn default_concurrency() -> usize {
    5
}

fn default_max_concurrent_writes() -> usize {
    10
}

fn default_true() -> bool {
    true
}

/// Directory patterns that are always excluded regardless of user configuration.
///
/// These cover build outputs and dependency directories that almost never
/// contain user-authored comments worth translating. Keeping them built-in
/// means projects without a `.translator.toml` template or an incomplete
/// `.gitignore` are still protected.
fn builtin_exclude_patterns() -> Vec<String> {
    vec![
        ".git/**".to_string(),
        ".hg/**".to_string(),
        ".svn/**".to_string(),
        "node_modules/**".to_string(),
        "target/**".to_string(),
        "dist/**".to_string(),
        "build/**".to_string(),
        "out/**".to_string(),
        "vendor/**".to_string(),
        // Cache/config artifacts are always protected, even when the user
        // supplies a custom `[exclude] patterns` list that would otherwise
        // replace the defaults and silently drop this protection.
        ".translator/**".to_string(),
        ".translator.toml".to_string(),
    ]
}

fn default_exclude_patterns() -> Vec<String> {
    builtin_exclude_patterns()
}

/// Include file patterns configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IncludeConfig {
    /// File patterns to include (glob)
    #[serde(default = "default_include_patterns")]
    pub patterns: Vec<String>,
}

impl Default for IncludeConfig {
    fn default() -> Self {
        Self {
            patterns: default_include_patterns(),
        }
    }
}

/// Exclude file patterns configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExcludeConfig {
    /// File patterns to exclude (glob)
    #[serde(default = "default_exclude_patterns")]
    pub patterns: Vec<String>,
    /// Whether to respect .gitignore files
    #[serde(default = "default_true")]
    pub respect_gitignore: bool,
    /// Additional .gitignore-style patterns (gitignore syntax)
    #[serde(default)]
    pub gitignore_patterns: Vec<String>,
    /// Whether to follow symbolic links while scanning
    #[serde(default)]
    pub follow_symlinks: bool,
}

impl Default for ExcludeConfig {
    fn default() -> Self {
        Self {
            patterns: default_exclude_patterns(),
            respect_gitignore: true,
            gitignore_patterns: Vec::new(),
            follow_symlinks: false,
        }
    }
}

/// Filter configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilterConfig {
    /// Minimum text length (0 means no limit)
    #[serde(default)]
    pub min_length: usize,
    /// Keywords to exclude
    #[serde(default)]
    pub exclude_keywords: Vec<String>,
    /// Regex patterns to exclude
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
    /// Regex patterns to include (higher priority than exclude)
    #[serde(default)]
    pub include_patterns: Vec<String>,
    /// Maximum text length
    #[serde(default)]
    pub max_length: usize,
    /// Allow placeholders in text
    #[serde(default)]
    pub allow_placeholders: bool,
    /// Detect code patterns
    #[serde(default = "default_true")]
    pub detect_code_patterns: bool,
    /// List of languages to extract.
    ///
    /// When non-empty, enables language-only filtering mode:
    /// - Only extracts text containing characters from specified languages
    /// - Skips keyword and pattern filtering
    /// - Still applies format protection (URL/placeholder filtering)
    #[serde(default)]
    pub extract_languages: Vec<String>,
    /// Custom placeholder patterns (overrides defaults if non-empty)
    #[serde(default)]
    pub placeholder_patterns: Vec<String>,
    /// Custom code patterns (overrides defaults if non-empty)
    #[serde(default)]
    pub code_patterns: Vec<String>,
}

impl Default for FilterConfig {
    fn default() -> Self {
        Self {
            min_length: 0,
            exclude_keywords: vec![
                "TODO".to_string(),
                "FIXME".to_string(),
                "NOTE".to_string(),
                "XXX".to_string(),
                "HACK".to_string(),
                "Copyright".to_string(),
                "License".to_string(),
                "Author".to_string(),
                "Licensed".to_string(),
            ],
            exclude_patterns: vec![
                r"https?://[^\s]+".to_string(),
                r"[a-zA-Z0-9._%+-]+@[a-zA-Z0-9.-]+\.[a-zA-Z]{2,}".to_string(),
            ],
            include_patterns: Vec::new(),
            max_length: 0,
            allow_placeholders: true,
            detect_code_patterns: true,
            extract_languages: Vec::new(),
            placeholder_patterns: Vec::new(),
            code_patterns: Vec::new(),
        }
    }
}

/// Encoding detection configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncodingConfig {
    /// Encodings to detect
    #[serde(default = "default_detect_encodings")]
    pub detect_encodings: Vec<String>,
    /// Minimum confidence threshold (0-1)
    #[serde(default = "default_min_confidence")]
    pub min_confidence: f64,
    /// Automatically convert to UTF-8 on write
    #[serde(default)]
    pub convert_to_utf8: bool,
}

impl Default for EncodingConfig {
    fn default() -> Self {
        Self {
            detect_encodings: default_detect_encodings(),
            min_confidence: default_min_confidence(),
            convert_to_utf8: false,
        }
    }
}

fn default_detect_encodings() -> Vec<String> {
    vec![
        "UTF-8".to_string(),
        "GBK".to_string(),
        "Big5".to_string(),
        "Shift_JIS".to_string(),
    ]
}

fn default_min_confidence() -> f64 {
    0.7
}

/// Size limits configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LimitsConfig {
    /// Maximum file size in bytes allowed for processing (0 = unlimited).
    ///
    /// Files larger than this limit are skipped before being read into
    /// memory. Defaults to 2 MiB which covers virtually all human-authored
    /// source files while protecting against accidental huge artifacts.
    #[serde(default = "default_max_file_size")]
    pub max_file_size: u64,
}

fn default_max_file_size() -> u64 {
    2 * 1024 * 1024
}

impl Default for LimitsConfig {
    fn default() -> Self {
        Self {
            max_file_size: default_max_file_size(),
        }
    }
}

/// Extraction strategy configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtractionConfig {
    /// Extract comments
    #[serde(default = "default_true")]
    pub comments: bool,
    /// Extract doc strings
    #[serde(default = "default_true")]
    pub doc_strings: bool,
    /// Extract string literals
    #[serde(default)]
    pub string_literals: bool,
    /// Extract Markdown body text (paragraphs, headings, list items)
    #[serde(default = "default_true")]
    pub markdown_text: bool,
    /// Extract HTML/XML text nodes between tags
    #[serde(default = "default_true")]
    pub html_tag_text: bool,
    /// Extract unquoted YAML/TOML/INI values
    #[serde(default = "default_true")]
    pub config_values: bool,
    /// Extract reStructuredText / AsciiDoc body and subtitle text
    #[serde(default = "default_true")]
    pub doc_format_text: bool,
    /// Custom regex patterns (simple regex-based extraction)
    #[serde(default)]
    pub custom_patterns: Vec<CustomRegexPattern>,
    /// Advanced state machine patterns
    #[serde(default)]
    pub state_machine_patterns: Vec<StateMachinePattern>,
}

impl Default for ExtractionConfig {
    fn default() -> Self {
        Self {
            comments: true,
            doc_strings: true,
            string_literals: false,
            markdown_text: true,
            html_tag_text: true,
            config_values: true,
            doc_format_text: true,
            custom_patterns: Vec::new(),
            state_machine_patterns: Vec::new(),
        }
    }
}

impl ExtractionConfig {
    pub fn docstrings(&self) -> bool {
        self.doc_strings
    }

    pub fn string_literals_enabled(&self) -> bool {
        self.string_literals
    }
}

/// Custom regex pattern configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomRegexPattern {
    /// Pattern name for identification
    pub name: String,
    /// File extensions this pattern applies to
    /// Empty means applies to all files
    #[serde(default)]
    pub file_extensions: Vec<String>,
    /// Category this pattern belongs to
    #[serde(default)]
    pub category: StringLiteralCategory,
    /// Regex pattern
    pub regex: String,
    /// Capture group index (0 = full match)
    #[serde(default)]
    pub group: usize,
}

/// Extraction rule for state machine patterns
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[derive(Default)]
pub enum ExtractionRule {
    /// No extraction, use raw content as is
    #[default]
    None,
    /// Remove surrounding quotes (single or double)
    RemoveQuotes,
    /// Extract using regex pattern
    Regex {
        /// Regex pattern to match
        pattern: String,
        /// Capture group index (0 = full match)
        #[serde(default)]
        group: usize,
    },
    /// Remove comment markers
    RemoveCommentMarkers {
        /// Type of comment: "line", "block", or "doc"
        comment_type: String,
    },
    /// Remove surrounding brackets
    RemoveBrackets {
        /// Type of brackets: "round", "square", or "curly"
        bracket_type: String,
    },
}

/// State machine pattern for complex extraction
/// Allows matching sequences of tokens with conditions
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StateMachinePattern {
    /// Pattern name for identification
    pub name: String,
    /// File extensions this pattern applies to
    /// Empty means applies to all files
    #[serde(default)]
    pub file_extensions: Vec<String>,
    /// Category this pattern belongs to
    #[serde(default)]
    pub category: StringLiteralCategory,
    /// Extraction rule
    #[serde(default)]
    pub extraction_rule: ExtractionRule,
    /// States and their transitions
    pub states: Vec<PatternState>,
    /// Initial state name
    pub initial_state: String,
    /// Accepting state names
    pub accepting_states: Vec<String>,
}

/// A state in the pattern state machine
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PatternState {
    /// State name
    pub name: String,
    /// Regex to match at this state
    pub regex: String,
    /// Capture group to extract (if any)
    #[serde(default)]
    pub capture_group: Option<usize>,
    /// Transitions to other states
    #[serde(default)]
    pub transitions: Vec<StateTransition>,
    /// Whether this state can be the final state
    #[serde(default)]
    pub is_final: bool,
}

/// Transition between states
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StateTransition {
    /// Target state name
    pub target: String,
    /// Condition regex (if empty, always matches)
    #[serde(default)]
    pub condition: Option<String>,
}

/// Category for custom patterns
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum StringLiteralCategory {
    #[default]
    ErrorHandling,
    Output,
    Variables,
    Properties,
    Other,
}

// Note: Built-in error-message / log-message / variable / property pattern
// tables were removed as dead code (no callers). Implementing built-in
// patterns would change default extraction behaviour and is tracked as a
// follow-up item in docs/plan/pattern-coverage-improvement.md; users should
// use `extraction.custom_patterns` / `extraction.state_machine_patterns`
// until then.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_project_config() {
        let config = ProjectConfig::default();
        assert_eq!(config.translate.target_lang, "en");
        assert_eq!(config.translate.source_langs, vec!["auto"]);
        assert_eq!(config.cache.format, "binary");
        assert_eq!(config.cache.directory, ".translator");
        assert!(config.cache.enabled);
        assert!(!config.writer.preview_only);
        assert!(config.writer.backup);
    }

    #[test]
    fn test_validate_project_config() {
        let mut config = ProjectConfig::default();
        assert!(config.validate().is_ok());

        let mut invalid_config = ProjectConfig::default();
        invalid_config.translate.target_lang = "".to_string();
        assert!(invalid_config.validate().is_err());

        invalid_config.translate.target_lang = "AUTO".to_string();
        assert!(invalid_config.validate().is_err());

        // Cache directory has default value, so empty string won't happen in practice
        // But if it does, validation should still pass (default will be used)
        invalid_config.translate.target_lang = "en".to_string();
        invalid_config.cache.directory = ".translator".to_string();
        assert!(invalid_config.validate().is_ok());
    }

    #[test]
    fn test_validate_rejects_unsupported_target_lang() {
        let mut config = ProjectConfig::default();
        config.translate.target_lang = "xx".to_string();
        let err = config.validate().unwrap_err();
        assert!(err.contains("unsupported target language"), "got: {}", err);
    }

    #[test]
    fn test_validate_rejects_unknown_source_lang() {
        let mut config = ProjectConfig::default();
        config.translate.source_langs = vec!["chinese".to_string()];
        let err = config.validate().unwrap_err();
        assert!(err.contains("unknown source language"), "got: {}", err);
    }

    #[test]
    fn test_validate_rejects_unknown_extract_language() {
        // Latin-language codes are not usable for script-level extraction:
        // they would silently match every text and disable the filter.
        let mut config = ProjectConfig::default();
        config.filter.extract_languages = vec!["de".to_string()];
        let err = config.validate().unwrap_err();
        assert!(err.contains("filter.extract_languages"), "got: {}", err);
    }

    #[test]
    fn test_validate_lang_accepts_variant_source_codes() {
        let mut config = ProjectConfig::default();
        config.translate.source_langs = vec!["zh-cn".to_string(), "EN-US".to_string()];
        assert!(config.translate.validate_lang().is_ok());
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_cache_directory_default() {
        // Verify that cache.directory has a default value
        let config = ProjectConfig::default();
        assert_eq!(config.cache.directory, ".translator");
        assert!(!config.cache.directory.is_empty());

        // Validation should pass with default value
        let mut config = ProjectConfig::default();
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_cache_directory_custom() {
        // Verify that custom cache directory works
        let mut config = ProjectConfig::default();
        config.cache.directory = ".custom_cache".to_string();
        assert_eq!(config.cache.directory, ".custom_cache");
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_normalize_patterns() {
        let mut config = ProjectConfig::default();
        config.include.patterns = vec!["  **/*.rs  ".to_string(), "  **/*.go  ".to_string()];
        config.exclude.patterns = vec!["  vendor/**  ".to_string()];

        config.normalize_patterns();

        assert_eq!(config.include.patterns, vec!["**/*.rs", "**/*.go"]);
        assert_eq!(config.exclude.patterns, vec!["vendor/**"]);
    }

    #[test]
    fn test_get_source_langs() {
        let config = ProjectConfig::default();
        assert_eq!(config.get_source_langs(), vec!["auto"]);

        let mut config = ProjectConfig::default();
        config.translate.source_langs = vec!["zh".to_string(), "en".to_string()];
        assert_eq!(config.get_source_langs(), vec!["zh", "en"]);
    }

    #[test]
    fn test_get_include_patterns() {
        let config = ProjectConfig::default();
        let patterns = config.get_include_patterns();
        assert!(!patterns.is_empty());
        assert!(patterns.contains(&"**/*.rs".to_string()));
    }

    #[test]
    fn test_get_exclude_patterns() {
        let config = ProjectConfig::default();
        let patterns = config.get_exclude_patterns();
        assert!(!patterns.is_empty());
        assert!(patterns.contains(&".translator/**".to_string()));
        assert!(patterns.contains(&".translator.toml".to_string()));

        let mut config = ProjectConfig::default();
        config.exclude.patterns = vec!["vendor/**".to_string()];
        let patterns = config.get_exclude_patterns();
        // User patterns are preserved and built-in exclusions are merged in,
        // including the cache/config artifacts (regression: a custom `patterns`
        // list used to drop `.translator/**` protection).
        assert!(patterns.contains(&"vendor/**".to_string()));
        assert!(patterns.contains(&".git/**".to_string()));
        assert!(patterns.contains(&"node_modules/**".to_string()));
        assert!(patterns.contains(&".translator/**".to_string()));
        assert!(patterns.contains(&".translator.toml".to_string()));
        // Built-in patterns are appended exactly once (deduplicated).
        assert_eq!(patterns.iter().filter(|p| *p == "vendor/**").count(), 1);
    }

    #[test]
    fn test_validate_rejects_invalid_glob() {
        let mut config = ProjectConfig::default();
        config.include.patterns = vec!["[".to_string()];
        let err = config.validate().unwrap_err();
        assert!(err.contains("invalid include glob"), "got: {}", err);
    }

    #[test]
    fn test_validate_rejects_invalid_regex() {
        let mut config = ProjectConfig::default();
        config.filter.exclude_patterns = vec!["(".to_string()];
        let err = config.validate().unwrap_err();
        assert!(err.contains("invalid regex"), "got: {}", err);
    }

    #[test]
    fn test_validate_rejects_invalid_custom_pattern_regex() {
        let mut config = ProjectConfig::default();
        config.extraction.custom_patterns.push(CustomRegexPattern {
            name: "bad_pattern".to_string(),
            file_extensions: vec![],
            category: StringLiteralCategory::default(),
            regex: "(".to_string(),
            group: 0,
        });
        let err = config.validate().unwrap_err();
        assert!(
            err.contains("extraction.custom_patterns") && err.contains("bad_pattern"),
            "got: {}",
            err
        );
    }

    #[test]
    fn test_validate_accepts_valid_custom_patterns() {
        let mut config = ProjectConfig::default();
        config.extraction.custom_patterns.push(CustomRegexPattern {
            name: "todo".to_string(),
            file_extensions: vec![],
            category: StringLiteralCategory::default(),
            regex: r"TODO:\s*(.+)".to_string(),
            group: 1,
        });
        config
            .extraction
            .state_machine_patterns
            .push(StateMachinePattern {
                name: "i18n".to_string(),
                file_extensions: vec![],
                category: StringLiteralCategory::default(),
                extraction_rule: ExtractionRule::Regex {
                    pattern: r"Error:\s*(.+)".to_string(),
                    group: 1,
                },
                initial_state: "start".to_string(),
                accepting_states: vec!["extract".to_string()],
                states: vec![PatternState {
                    name: "start".to_string(),
                    regex: r"t\s*\(".to_string(),
                    capture_group: None,
                    transitions: vec![StateTransition {
                        target: "extract".to_string(),
                        condition: None,
                    }],
                    is_final: false,
                }],
            });
        assert!(config.validate().is_ok());
    }

    #[test]
    fn test_validate_rejects_invalid_state_machine_regex() {
        let mut config = ProjectConfig::default();
        config
            .extraction
            .state_machine_patterns
            .push(StateMachinePattern {
                name: "bad_sm".to_string(),
                file_extensions: vec![],
                category: StringLiteralCategory::default(),
                extraction_rule: ExtractionRule::default(),
                initial_state: "start".to_string(),
                accepting_states: vec!["extract".to_string()],
                states: vec![PatternState {
                    name: "start".to_string(),
                    regex: "[".to_string(),
                    capture_group: None,
                    transitions: vec![StateTransition {
                        target: "extract".to_string(),
                        condition: Some("(".to_string()),
                    }],
                    is_final: true,
                }],
            });
        let err = config.validate().unwrap_err();
        assert!(
            err.contains("extraction.state_machine_patterns") && err.contains("bad_sm"),
            "got: {}",
            err
        );

        // Condition regexes are validated too (state regex is valid here).
        let mut config = ProjectConfig::default();
        config
            .extraction
            .state_machine_patterns
            .push(StateMachinePattern {
                name: "bad_condition".to_string(),
                file_extensions: vec![],
                category: StringLiteralCategory::default(),
                extraction_rule: ExtractionRule::default(),
                initial_state: "start".to_string(),
                accepting_states: vec!["extract".to_string()],
                states: vec![PatternState {
                    name: "start".to_string(),
                    regex: "ok".to_string(),
                    capture_group: None,
                    transitions: vec![StateTransition {
                        target: "extract".to_string(),
                        condition: Some("+".to_string()),
                    }],
                    is_final: true,
                }],
            });
        let err = config.validate().unwrap_err();
        assert!(
            err.contains("states[start].transitions"),
            "got: {}",
            err
        );
    }

    #[test]
    fn test_logging_patch_overrides_default_value() {
        let mut base = LoggingConfig {
            level: "debug".to_string(),
            ..Default::default()
        };
        let patch = LoggingConfigPatch {
            level: Some("info".to_string()),
            ..Default::default()
        };
        patch.apply(&mut base);
        // Explicitly setting a value back to the default must work now.
        assert_eq!(base.level, "info");
    }
}
