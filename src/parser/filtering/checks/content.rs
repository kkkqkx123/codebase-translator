//! Content check
//!
//! Check 4: Content analysis (O(len) - most expensive)
//! - Symbol-only text detection
//! - Number-only text detection
//! - Number+symbol combination detection
//! - Character type analysis

use crate::parser::filtering::traits::Filter;
use tracing::debug;

/// Content filter for deep content analysis
pub struct ContentFilter;

impl ContentFilter {
    /// Create a new content filter
    pub fn new() -> Self {
        Self
    }

    /// Check if text contains only symbols/whitespace
    fn is_only_symbols(text: &str) -> bool {
        text.chars()
            .all(|c| c.is_whitespace() || Self::is_punctuation(c))
    }

    /// Check if text contains only digits and/or symbols (no translatable content)
    fn is_only_digits_and_symbols(text: &str) -> bool {
        text.chars()
            .all(|c| c.is_whitespace() || c.is_ascii_digit() || Self::is_punctuation(c))
    }

    /// Check if text contains only digits (pure numeric)
    fn is_only_digits(text: &str) -> bool {
        text.chars()
            .all(|c| c.is_whitespace() || c.is_ascii_digit())
    }

    /// Check if text has any translatable content (letters or CJK characters)
    ///
    /// Uses `char::is_alphabetic` to stay consistent with `LanguageFilter`,
    /// covering all Unicode letter scripts (Bengali, Tamil, Khmer, ... included).
    fn has_translatable_content(text: &str) -> bool {
        text.chars().any(char::is_alphabetic)
    }

    /// Check if character is punctuation
    fn is_punctuation(c: char) -> bool {
        matches!(
            c,
            '!' | '"'
                | '#'
                | '$'
                | '%'
                | '&'
                | '\''
                | '('
                | ')'
                | '*'
                | '+'
                | ','
                | '-'
                | '.'
                | '/'
                | ':'
                | ';'
                | '<'
                | '='
                | '>'
                | '?'
                | '@'
                | '['
                | '\\'
                | ']'
                | '^'
                | '_'
                | '`'
                | '{'
                | '|'
                | '}'
                | '~'
        )
    }
}

impl Default for ContentFilter {
    fn default() -> Self {
        Self::new()
    }
}

impl Filter for ContentFilter {
    fn should_translate(&self, text: &str) -> bool {
        if Self::is_only_symbols(text) {
            debug!(reason = "only_symbols", "Text filtered by content check");
            return false;
        }

        if Self::is_only_digits(text) {
            debug!(reason = "only_digits", "Text filtered by content check");
            return false;
        }

        if Self::is_only_digits_and_symbols(text) {
            debug!(
                reason = "only_digits_and_symbols",
                "Text filtered by content check"
            );
            return false;
        }

        if !Self::has_translatable_content(text) {
            debug!(
                reason = "no_translatable_content",
                "Text filtered by content check"
            );
            return false;
        }

        true
    }

    fn name(&self) -> &str {
        "ContentFilter"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_symbol_only() {
        let filter = ContentFilter::new();

        assert!(!filter.should_translate("!@#$%"));
        assert!(!filter.should_translate("   "));
        assert!(!filter.should_translate("..."));
        assert!(filter.should_translate("Hello!"));
        assert!(filter.should_translate("你好"));
    }

    #[test]
    fn test_empty_string() {
        let filter = ContentFilter::new();
        assert!(!filter.should_translate(""));
    }

    #[test]
    fn test_digits_only() {
        let filter = ContentFilter::new();

        assert!(!filter.should_translate("10"));
        assert!(!filter.should_translate("123"));
        assert!(!filter.should_translate("0"));
        assert!(!filter.should_translate(" 123 "));
        assert!(!filter.should_translate("1 2 3"));
    }

    #[test]
    fn test_digits_and_symbols() {
        let filter = ContentFilter::new();

        assert!(!filter.should_translate("10!"));
        assert!(!filter.should_translate("123@#$"));
        assert!(!filter.should_translate("(123)"));
        assert!(!filter.should_translate("1.0"));
        assert!(!filter.should_translate("10,20,30"));
        assert!(!filter.should_translate("100%"));
        assert!(!filter.should_translate("$100"));
        assert!(!filter.should_translate("#123"));
    }

    #[test]
    fn test_mixed_content_symbols_and_text() {
        let filter = ContentFilter::new();

        assert!(filter.should_translate("Hello!"));
        assert!(filter.should_translate("Hello, World!"));
        assert!(filter.should_translate("What's up?"));
        assert!(filter.should_translate("Test..."));
        assert!(filter.should_translate("Code: function()"));
        assert!(filter.should_translate("Price: $100"));
    }

    #[test]
    fn test_whitespace_variations() {
        let filter = ContentFilter::new();

        assert!(!filter.should_translate("     "));
        assert!(!filter.should_translate("\t\t\t"));
        assert!(!filter.should_translate("\n\n"));
        assert!(!filter.should_translate("  \t\n  "));

        assert!(filter.should_translate("  hello  "));
        assert!(filter.should_translate("\ttext\n"));
    }

    #[test]
    fn test_punctuation_edge_cases() {
        let filter = ContentFilter::new();

        assert!(!filter.should_translate("!"));
        assert!(!filter.should_translate("."));
        assert!(!filter.should_translate(","));
        assert!(!filter.should_translate("@"));

        assert!(!filter.should_translate("!!!"));
        assert!(!filter.should_translate("..."));
        assert!(!filter.should_translate("?!?"));

        assert!(!filter.should_translate("! ! !"));
    }

    #[test]
    fn test_unicode_punctuation() {
        let filter = ContentFilter::new();

        assert!(filter.should_translate("你好，世界！"));
        assert!(filter.should_translate("测试。"));
        assert!(filter.should_translate("问题？"));

        assert!(!filter.should_translate("，。！"));
        assert!(!filter.should_translate("……"));
        assert!(!filter.should_translate("「」"));
    }

    #[test]
    fn test_numbers_and_symbols() {
        let filter = ContentFilter::new();

        assert!(!filter.should_translate("123!@#"));
        assert!(!filter.should_translate("$%^&*"));

        assert!(filter.should_translate("Version 1.0"));
        assert!(filter.should_translate("Item #123"));
    }

    #[test]
    fn test_code_like_content() {
        let filter = ContentFilter::new();

        assert!(filter.should_translate("fn main()"));
        assert!(filter.should_translate("var x = 1;"));
        assert!(filter.should_translate("#include <stdio.h>"));

        assert!(!filter.should_translate("(){}[]"));
        assert!(!filter.should_translate("->::"));
    }

    #[test]
    fn test_translatable_content_detection() {
        let filter = ContentFilter::new();

        assert!(filter.should_translate("Hello"));
        assert!(filter.should_translate("你好"));
        assert!(filter.should_translate("こんにちは"));
        assert!(filter.should_translate("안녕하세요"));
        assert!(filter.should_translate("Привет"));
        assert!(filter.should_translate("مرحبا"));

        assert!(!filter.should_translate("123"));
        assert!(!filter.should_translate("!@#"));
        assert!(!filter.should_translate("123!@#"));
    }

    #[test]
    fn test_is_punctuation_all_cases() {
        let punctuation_chars = [
            '!', '"', '#', '$', '%', '&', '\'', '(', ')', '*', '+', ',', '-', '.', '/', ':', ';',
            '<', '=', '>', '?', '@', '[', '\\', ']', '^', '_', '`', '{', '|', '}', '~',
        ];

        for c in punctuation_chars {
            assert!(
                ContentFilter::is_punctuation(c),
                "Character '{}' should be recognized as punctuation",
                c
            );
        }

        assert!(!ContentFilter::is_punctuation('a'));
        assert!(!ContentFilter::is_punctuation('1'));
        assert!(!ContentFilter::is_punctuation('中'));
        assert!(!ContentFilter::is_punctuation(' '));
        assert!(!ContentFilter::is_punctuation('\n'));
        assert!(!ContentFilter::is_punctuation('，'));
        assert!(!ContentFilter::is_punctuation('。'));
    }

    #[test]
    fn test_filter_name() {
        let filter = ContentFilter::new();
        assert_eq!(filter.name(), "ContentFilter");
    }

    #[test]
    fn test_default_constructor() {
        let filter1 = ContentFilter::new();
        let filter2 = ContentFilter;

        assert_eq!(
            filter1.should_translate("test"),
            filter2.should_translate("test")
        );
        assert_eq!(
            filter1.should_translate("!@#"),
            filter2.should_translate("!@#")
        );
    }

    #[test]
    fn test_expect_to_contain_pattern() {
        let filter = ContentFilter::new();

        assert!(!filter.should_translate("10"));
        assert!(!filter.should_translate("\"10\""));
        assert!(filter.should_translate("expect(result).toContain(\"10\")"));
    }

    #[test]
    fn test_non_whitelisted_scripts_pass_content_filter() {
        // Scripts missing from the old hardcoded Unicode whitelist
        // (Bengali, Tamil, Khmer) must pass: content classification uses
        // char::is_alphabetic, consistent with LanguageFilter.
        let filter = ContentFilter::new();

        assert!(filter.should_translate("বাংলা ভাষা")); // Bengali
        assert!(filter.should_translate("தமிழ்")); // Tamil
        assert!(filter.should_translate("ភាសាខ្មែរ")); // Khmer

        // CJK punctuation-only text is still filtered
        assert!(!filter.should_translate("，，。！"));
    }
}
