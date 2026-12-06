//! YAML/TOML/INI key-value extractor
//!
//! Extracts the **value part** of `key: value` / `key = value` /
//! `- item` lines as [`TextRegionType::Text`] regions, which fixes the
//! previous behaviour where only quoted strings were picked up and the
//! far more common unquoted values were missed entirely.
//!
//! Skipped content:
//! - Comment lines (`#`, `;`).
//! - Section headers (`[section]`) and YAML document separators
//!   (`---`, `...`).
//! - Keys, numbers, booleans, `null`-like scalars, dates and versions.
//!
//! Quoted values keep their quotes in prefix/suffix (content covers only
//! the inner text), mirroring string literals in the generic scanner so
//! write-back preserves the quotes.
//!
//! YAML block scalars (`|`, `>`, with optional `+`/`-`/indent indicators)
//! aggregate the indented following lines into a single region.

use crate::parser::scanner::region::{TextRegion, TextRegionType};

pub struct KeyValueExtractor;

impl KeyValueExtractor {
    pub fn extract_regions(content: &str) -> Vec<TextRegion> {
        let mut regions = Vec::new();
        let mut offset = 0usize;
        let mut block_scalar: Option<BlockScalarState> = None;

        for line in content.split_inclusive('\n') {
            let line_start = offset;
            let line_end = line_start + line.len();
            offset = line_end;
            let trimmed = line.trim();
            let indent = line.len() - line.trim_start().len();

            // Currently aggregating a YAML block scalar body.
            if let Some(state) = block_scalar.as_mut() {
                if trimmed.is_empty() {
                    // Might be an interior blank line; tentatively extend.
                    state.pending_end = Some(line_end);
                    continue;
                }
                if indent > state.indent {
                    state.end = line_end;
                    state.pending_end = None;
                    continue;
                }
                // Dedent closes the block.
                if state.end > state.start {
                    regions.push(TextRegion::new(
                        TextRegionType::Text,
                        state.start,
                        state.end,
                    ));
                }
                block_scalar = None;
            }

            if trimmed.is_empty() {
                continue;
            }

            let first_char = trimmed.chars().next().unwrap_or('#');
            if first_char == '#' || first_char == ';' {
                continue;
            }

            if (trimmed.starts_with('[') && trimmed.ends_with(']'))
                || trimmed == "---"
                || trimmed == "..."
            {
                continue;
            }

            let (value_rel_start, value_rel_end, is_block_scalar) = match find_value_span(trimmed) {
                Some(span) => span,
                None => continue,
            };

            if is_block_scalar {
                block_scalar = Some(BlockScalarState {
                    indent,
                    // The body starts on the next line.
                    start: line_end,
                    end: line_end,
                    pending_end: None,
                });
                continue;
            }

            let abs_start = line_start + indent + value_rel_start;
            let abs_end = line_start + indent + value_rel_end;
            let value_text = &content[abs_start..abs_end];

            if !is_translatable_value(value_text) {
                continue;
            }

            // Quoted values: keep the quotes in prefix/suffix, with the
            // content range covering only the inner text.
            let first = value_text.chars().next();
            let quote = first.filter(|q| *q == '"' || *q == '\'');
            if let Some(q) = quote {
                if value_text.len() >= 2 && value_text.ends_with(q) {
                    regions.push(
                        TextRegion::new(TextRegionType::Text, abs_start, abs_end)
                            .with_prefix(q.to_string())
                            .with_suffix(q.to_string())
                            .with_content_range(abs_start + 1, abs_end - 1),
                    );
                    continue;
                }
            }

            regions.push(TextRegion::new(TextRegionType::Text, abs_start, abs_end));
        }

        // A block scalar running to EOF.
        if let Some(state) = block_scalar {
            if state.end > state.start {
                regions.push(TextRegion::new(
                    TextRegionType::Text,
                    state.start,
                    state.end,
                ));
            }
        }

        regions
    }
}

struct BlockScalarState {
    /// Indentation of the key line that opened the block scalar.
    indent: usize,
    /// First byte of the block scalar body.
    start: usize,
    /// End of the last non-blank body line.
    end: usize,
    /// End of a trailing blank line (dropped when the block closes).
    pending_end: Option<usize>,
}

/// Locates the value span within a trimmed line.
///
/// Returns `(relative_start, relative_end, is_block_scalar)` where the
/// positions are relative to the passed-in line (already trimmed).
///
/// The earliest separator wins: `": "` for YAML, `'='` for TOML/INI. A line
/// ending in `':'` is an empty YAML value. A YAML sequence item
/// (`- value`) carries no separator, so its whole text becomes the value.
fn find_value_span(t: &str) -> Option<(usize, usize, bool)> {
    let item = t.strip_prefix("- ").unwrap_or(t);
    let base = t.len() - item.len();

    let colon = item.find(": ");
    let colon_eol = if item.ends_with(':') {
        Some(item.len() - 1)
    } else {
        None
    };
    let eq = item.find('=');

    let sep_pos = match (colon, colon_eol, eq) {
        (Some(c), _, Some(e)) => Some(c.min(e)),
        (Some(c), _, None) => Some(c),
        (None, Some(c), Some(e)) => Some(c.min(e)),
        (None, Some(c), None) => Some(c),
        (None, None, Some(e)) => Some(e),
        (None, None, None) => None,
    };

    if let Some(sep_pos) = sep_pos {
        // Skip the separator itself (':' or '='), then any spaces.
        let after = sep_pos + 1;
        let value = &item[after..];
        let vtrim = value.trim();
        if vtrim.is_empty() {
            return None;
        }
        let vs = base + after + (value.len() - value.trim_start().len());
        let ve = vs + vtrim.len();
        let is_block_scalar = vtrim.starts_with('|') || vtrim.starts_with('>');
        Some((vs, ve, is_block_scalar))
    } else {
        // No separator: only sequence items ("- value") carry a bare value.
        if base == 0 {
            return None;
        }
        let vtrim = item.trim();
        if vtrim.is_empty() {
            return None;
        }
        let vs = base + (item.len() - item.trim_start().len());
        let ve = vs + vtrim.len();
        Some((vs, ve, false))
    }
}

/// Keeps only values that look like human-readable text.
fn is_translatable_value(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }

    const NON_TEXT_SCALARS: &[&str] = &[
        "true", "false", "yes", "no", "on", "off", "null", "nil", "none", "~",
    ];
    if NON_TEXT_SCALARS.contains(&value.to_lowercase().as_str()) {
        return false;
    }

    // Numbers, versions and dates: 42, 1.2.3, 2024-01-01, +10, 1_000.
    if value
        .chars()
        .all(|c| c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == '_')
    {
        return false;
    }

    value.chars().any(|c| c.is_alphabetic())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract(content: &str) -> Vec<(TextRegionType, String, String)> {
        KeyValueExtractor::extract_regions(content)
            .into_iter()
            .map(|r| {
                let inner = r
                    .extract_content(content)
                    .expect("content range")
                    .to_string();
                let full = r.extract_full(content).expect("full range").to_string();
                (r.region_type, inner, full)
            })
            .collect()
    }

    #[test]
    fn test_unquoted_yaml_value_extracted() {
        let content = "description: 这是一段描述\nversion: 1.0\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].0, TextRegionType::Text);
        assert_eq!(regions[0].1, "这是一段描述");
    }

    #[test]
    fn test_numbers_and_booleans_skipped() {
        let content = "count: 42\nenabled: true\nrate: 1.5\ndate: 2024-01-01\nname: 中文\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "中文");
    }

    #[test]
    fn test_comments_and_sections_skipped() {
        let content = "# 注释\n; 另一种注释\n[section]\n---\nkey: 中文值\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "中文值");
    }

    #[test]
    fn test_toml_quoted_value_keeps_quotes() {
        let content = "name = \"中文值\"\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "中文值");
        assert_eq!(regions[0].2, "\"中文值\"");
    }

    #[test]
    fn test_toml_unquoted_value_extracted() {
        let content = "description = 中文描述\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "中文描述");
    }

    #[test]
    fn test_ini_style_value() {
        let content = "[messages]\ngreeting = 你好，世界\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "你好，世界");
    }

    #[test]
    fn test_yaml_sequence_items() {
        let content = "items:\n  - 第一项\n  - 第二项\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].1, "第一项");
        assert_eq!(regions[1].1, "第二项");
    }

    #[test]
    fn test_yaml_block_scalar_aggregated() {
        let content = "description: |\n  第一行中文。\n  第二行中文。\nnext: 值\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert!(regions[0].1.contains("第一行中文。"));
        assert!(regions[0].1.contains("第二行中文。"));
        assert_eq!(regions[1].1, "值");
    }

    #[test]
    fn test_block_scalar_with_interior_blank_line() {
        let content = "text: |\n  段落一。\n\n  段落二。\nother: 别的\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert!(regions[0].1.contains("段落一。"));
        assert!(regions[0].1.contains("段落二。"));
        assert_eq!(regions[1].1, "别的");
    }

    #[test]
    fn test_url_value_containing_colon() {
        let content = "homepage: https://example.com/中文\nlabel: 链接\n";
        let regions = extract(content);

        // The URL value contains alphabetic characters so it passes the
        // local translatable-value check; URL-based filtering is the
        // responsibility of the PatternFilter layer downstream.
        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].1, "https://example.com/中文");
        assert_eq!(regions[1].1, "链接");
    }

    #[test]
    fn test_offsets_point_at_original_content() {
        let content = "a: 第一\nb: 第二\n";
        let regions = KeyValueExtractor::extract_regions(content);

        for region in &regions {
            let full = region.extract_full(content).expect("full range");
            assert_eq!(full, region.extract_content(content).expect("inner"));
            assert!(content.contains(full));
        }
    }

    #[test]
    fn test_value_with_colon_space_in_yaml() {
        let content = "note: 时间: 十点\n";
        let regions = extract(content);

        // The earliest ": " separator wins; the remainder of the line
        // (including inner colons) becomes the value.
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "时间: 十点");
    }
}
