//! JSON/JSONC/JSON5 string-value extractor
//!
//! JSON uses the same quoted-string syntax for object keys and values. The
//! generic string scanner cannot tell them apart, so enabling
//! `string_literals` used to translate keys as well. This extractor scans
//! strings and looks ahead for a `:` after the closing quote: strings
//! followed by a colon are keys and are skipped, everything else is a value.
//!
//! Supported syntax:
//! - double-quoted JSON strings, including `\"` escapes;
//! - single-quoted JSON5 strings;
//! - JSONC/JSON5 `//` and `/* ... */` comments (strings inside comments are
//!   not extracted).
//!
//! Unquoted JSON5 keys are not strings, so they are ignored automatically.

use crate::parser::scanner::region::{TextRegion, TextRegionType};

pub struct JsonExtractor;

impl JsonExtractor {
    pub fn extract_regions(content: &str) -> Vec<TextRegion> {
        let bytes = content.as_bytes();
        let mut regions = Vec::new();
        let mut i = 0usize;

        while i < bytes.len() {
            match bytes[i] {
                b'/' if bytes.get(i + 1) == Some(&b'/') => {
                    i += 2;
                    while i < bytes.len() && bytes[i] != b'\n' {
                        i += 1;
                    }
                }
                b'/' if bytes.get(i + 1) == Some(&b'*') => {
                    i += 2;
                    while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                        i += 1;
                    }
                    i = (i + 2).min(bytes.len());
                }
                quote @ (b'"' | b'\'') => {
                    let start = i;
                    i += 1;
                    let mut escaped = false;

                    while i < bytes.len() {
                        if escaped {
                            escaped = false;
                            i += 1;
                            continue;
                        }
                        match bytes[i] {
                            b'\\' => {
                                escaped = true;
                                i += 1;
                            }
                            b if b == quote => break,
                            _ => i += 1,
                        }
                    }

                    if i >= bytes.len() {
                        // Unterminated string: leave the rest untouched.
                        break;
                    }

                    let content_end = i;
                    i += 1;

                    let mut lookahead = i;
                    while lookahead < bytes.len() && bytes[lookahead].is_ascii_whitespace() {
                        lookahead += 1;
                    }
                    let is_key = bytes.get(lookahead) == Some(&b':');
                    if !is_key && content_end > start + 1 {
                        let prefix = (quote as char).to_string();
                        regions.push(
                            TextRegion::new(TextRegionType::Text, start, content_end + 1)
                                .with_prefix(prefix.clone())
                                .with_suffix(prefix)
                                .with_content_range(start + 1, content_end),
                        );
                    }
                }
                _ => i += 1,
            }
        }

        regions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract(content: &str) -> Vec<String> {
        JsonExtractor::extract_regions(content)
            .into_iter()
            .filter_map(|r| r.extract_content(content).map(|s| s.to_string()))
            .collect()
    }

    #[test]
    fn extracts_values_but_not_keys() {
        let content = r#"{"greeting": "你好世界", "code": "hello"}"#;
        assert_eq!(extract(content), vec!["你好世界", "hello"]);
    }

    #[test]
    fn handles_escaped_quotes() {
        let content = r#"{"message": "他说\"你好\""}"#;
        assert_eq!(extract(content), vec![r#"他说\"你好\""#]);
    }

    #[test]
    fn handles_json5_single_quotes() {
        let content = "{'name': '中文值'}";
        assert_eq!(extract(content), vec!["中文值"]);
    }

    #[test]
    fn skips_strings_in_jsonc_comments() {
        let content = "// \"注释\"\n{\"key\": \"值\"}\n/* \"块注释\" */";
        assert_eq!(extract(content), vec!["值"]);
    }

    #[test]
    fn ignores_unterminated_string() {
        assert!(extract(r#"{"key": "未闭合"#).is_empty());
    }

    #[test]
    fn keeps_quote_offsets() {
        let content = r#"{"key": "值"}"#;
        let regions = JsonExtractor::extract_regions(content);
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].extract_full(content), Some("\"值\""));
        assert_eq!(regions[0].extract_content(content), Some("值"));
    }
}
