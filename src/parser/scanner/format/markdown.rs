//! Markdown body-text extractor
//!
//! Produces translation regions for Markdown documents:
//!
//! - Body text blocks (paragraphs) separated by blank lines.
//! - Headings, block quotes, list items and task-list items as individual
//!   regions whose structural prefix (`# `, `> `, `- `, `1. `, `- [ ] `) is
//!   stored in [`TextRegion::prefix`], so write-back never loses it.
//! - HTML comments (`<!-- ... -->`, single- or multi-line) emitted as
//!   [`TextRegionType::BlockComment`].
//!
//! Skipped content: YAML (`---`) and TOML (`+++`) front matter, fenced code
//! blocks (``` or ~~~), indented code blocks (4 spaces or a tab), horizontal
//! rules, and table rows (a table row cannot be safely translated as a whole
//! because its cell separators are structural).
//!
//! Known limitation: inline code spans and link targets are not split out of
//! their line here; the translation layer protects the common forms.

use crate::parser::scanner::region::{TextRegion, TextRegionType};

pub struct MarkdownExtractor;

struct Paragraph {
    full_start: usize,
    content_start: usize,
    full_end: usize,
    indent: usize,
}

impl MarkdownExtractor {
    pub fn extract_regions(content: &str) -> Vec<TextRegion> {
        let mut regions = Vec::new();
        let mut offset = 0usize;
        let mut fence: Option<char> = None;
        let mut html_comment_start: Option<usize> = None;
        let mut front_matter = front_matter_delimiter(content);
        let mut paragraph: Option<Paragraph> = None;
        let mut indented_code = false;

        for line in content.split_inclusive('\n') {
            let line_start = offset;
            let line_end = line_start + line.len();
            offset = line_end;
            let line_without_ending = line.trim_end_matches(['\n', '\r']);
            let trimmed = line_without_ending.trim();

            if let Some(delimiter) = front_matter {
                // The opening delimiter is the first line; a later line with
                // the same delimiter closes the front matter.
                if line_start > 0 && trimmed == delimiter {
                    front_matter = None;
                }
                continue;
            }

            // Inside a multi-line HTML comment.
            if let Some(start) = html_comment_start {
                if let Some(idx) = trimmed.find("-->") {
                    let full_end = line_start + idx + 3;
                    regions.push(super::comment_region(start, full_end));
                    html_comment_start = None;
                }
                continue;
            }

            // Inside a fenced code block.
            if let Some(f) = fence {
                if is_fence_line(trimmed, f) {
                    fence = None;
                }
                continue;
            }

            // Fence opening flushes the pending paragraph.
            if let Some(f) = fence_open(trimmed) {
                flush_paragraph(&mut regions, &mut paragraph, content);
                fence = Some(f);
                continue;
            }

            // HTML comment: single-line, or the start of a multi-line one.
            if trimmed.starts_with("<!--") {
                flush_paragraph(&mut regions, &mut paragraph, content);
                if let Some(idx) = trimmed.find("-->") {
                    let full_end = line_start + idx + 3;
                    regions.push(super::comment_region(line_start, full_end));
                } else {
                    html_comment_start = Some(line_start);
                }
                continue;
            }

            // Blank lines separate paragraphs and end indented code blocks.
            if trimmed.is_empty() {
                flush_paragraph(&mut regions, &mut paragraph, content);
                indented_code = false;
                continue;
            }

            let indent = line_without_ending.len() - line_without_ending.trim_start().len();
            let is_indented = indent >= 4 || line_without_ending.starts_with('\t');

            if indented_code {
                if is_indented {
                    continue;
                }
                indented_code = false;
            }

            if is_indented && paragraph.is_none() {
                flush_paragraph(&mut regions, &mut paragraph, content);
                indented_code = true;
                continue;
            }

            if is_horizontal_rule(trimmed) || trimmed.starts_with('|') {
                flush_paragraph(&mut regions, &mut paragraph, content);
                continue;
            }

            if let Some(prefix_len) = structural_prefix_len(line_without_ending) {
                flush_paragraph(&mut regions, &mut paragraph, content);
                let full_end = line_start + line_without_ending.trim_end().len();
                let content_start = line_start + prefix_len;
                if content_start < full_end {
                    let prefix = line_without_ending
                        .get(..prefix_len)
                        .unwrap_or_default()
                        .to_string();
                    regions.push(
                        TextRegion::new(TextRegionType::Text, line_start, full_end)
                            .with_prefix(prefix)
                            .with_content_range(content_start, full_end),
                    );
                }
                continue;
            }

            // Plain paragraph line: consecutive lines with the same leading
            // indentation form one block.
            let content_end = line_start + line_without_ending.trim_end().len();
            match paragraph.as_mut() {
                Some(p) if p.indent == indent => {
                    p.full_end = content_end;
                }
                Some(_) => {
                    flush_paragraph(&mut regions, &mut paragraph, content);
                    paragraph = Some(Paragraph {
                        full_start: line_start,
                        content_start: line_start + indent,
                        full_end: content_end,
                        indent,
                    });
                }
                None => {
                    paragraph = Some(Paragraph {
                        full_start: line_start,
                        content_start: line_start + indent,
                        full_end: content_end,
                        indent,
                    });
                }
            }
        }

        // Unterminated HTML comment: treat the remainder as comment content.
        if let Some(start) = html_comment_start {
            regions.push(super::comment_region(start, content.len()));
        }
        flush_paragraph(&mut regions, &mut paragraph, content);

        regions
    }
}

fn flush_paragraph(
    regions: &mut Vec<TextRegion>,
    paragraph: &mut Option<Paragraph>,
    content: &str,
) {
    if let Some(p) = paragraph.take() {
        if p.full_end > p.content_start {
            let prefix = content
                .get(p.full_start..p.content_start)
                .unwrap_or_default()
                .to_string();
            regions.push(
                TextRegion::new(TextRegionType::Text, p.full_start, p.full_end)
                    .with_prefix(prefix)
                    .with_content_range(p.content_start, p.full_end),
            );
        }
    }
}

fn front_matter_delimiter(content: &str) -> Option<&'static str> {
    if content.starts_with("---\n") || content == "---" {
        Some("---")
    } else if content.starts_with("+++\n") || content == "+++" {
        Some("+++")
    } else {
        None
    }
}

fn fence_open(trimmed: &str) -> Option<char> {
    if trimmed.starts_with("```") {
        Some('`')
    } else if trimmed.starts_with("~~~") {
        Some('~')
    } else {
        None
    }
}

fn is_fence_line(trimmed: &str, fence_char: char) -> bool {
    let t = trimmed.trim();
    !t.is_empty() && t.chars().all(|c| c == fence_char) && t.chars().count() >= 3
}

/// Length of a leading structural prefix (heading, quote, list item, task
/// marker), or `None` for plain text.
fn structural_prefix_len(line: &str) -> Option<usize> {
    let mut pos = line.len() - line.trim_start().len();
    let mut found_quote_or_marker = false;

    loop {
        let rest = &line[pos..];

        if rest.starts_with('>') {
            pos += 1;
            if line[pos..].starts_with(' ') {
                pos += 1;
            }
            found_quote_or_marker = true;
            continue;
        }

        if !found_quote_or_marker {
            if let Some(n) = heading_prefix(rest) {
                pos += n;
                return Some(pos);
            }
        }

        if let Some(n) = list_prefix(rest) {
            pos += n;
            return Some(pos);
        }

        break;
    }

    found_quote_or_marker.then_some(pos)
}

/// `# `, `## ` ... `###### `.
fn heading_prefix(t: &str) -> Option<usize> {
    let hashes = t.chars().take_while(|c| *c == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &t[hashes..];
    if !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    Some(hashes + count_blank(rest))
}

/// `- `, `* `, `+ `, `1. `, `1) ` plus an optional `[ ]`/`[x]` task box.
fn list_prefix(t: &str) -> Option<usize> {
    let marker_len = if t.starts_with("- ") || t.starts_with("* ") || t.starts_with("+ ") {
        1
    } else {
        let digits = t.chars().take_while(|c| c.is_ascii_digit()).count();
        if !(1..=9).contains(&digits) {
            return None;
        }
        let after_digits = &t[digits..];
        if !after_digits.starts_with('.') && !after_digits.starts_with(')') {
            return None;
        }
        let after_sep = &after_digits[1..];
        if !after_sep.starts_with(' ') && !after_sep.starts_with('\t') {
            return None;
        }
        digits + 1
    };

    let after_marker = &t[marker_len..];
    let mut pos = marker_len + count_blank(after_marker);

    // Optional task-list checkbox: `[ ] `, `[x] `, `[X] `.
    let after_blank = &t[pos..];
    if after_blank.starts_with('[')
        && after_blank.len() >= 3
        && matches!(after_blank.as_bytes()[1], b' ' | b'x' | b'X')
        && after_blank.as_bytes()[2] == b']'
    {
        let after_box = &after_blank[3..];
        if after_box.starts_with(' ') || after_box.starts_with('\t') {
            pos += 3 + count_blank(after_box);
        }
    }

    Some(pos)
}

fn count_blank(s: &str) -> usize {
    s.len() - s.trim_start_matches([' ', '\t']).len()
}

/// A line made solely of three or more identical `-`, `*` or `_` characters
/// (spaces between them are allowed).
fn is_horizontal_rule(t: &str) -> bool {
    let compact: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    let mut chars = compact.chars();
    let first = match chars.next() {
        Some(c) => c,
        None => return false,
    };
    if !matches!(first, '-' | '*' | '_') {
        return false;
    }
    compact.chars().count() >= 3 && compact.chars().all(|c| c == first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract(content: &str) -> Vec<(TextRegionType, String)> {
        MarkdownExtractor::extract_regions(content)
            .into_iter()
            .map(|r| {
                let text = r
                    .extract_content(content)
                    .expect("content range")
                    .to_string();
                (r.region_type, text)
            })
            .collect()
    }

    #[test]
    fn test_body_blocks_separated_by_blank_lines() {
        let content = "# 标题\n\n第一段中文内容。\n\n第二段中文内容。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 3);
        assert!(regions.iter().all(|(t, _)| *t == TextRegionType::Text));
        assert_eq!(regions[0].1, "标题");
        assert_eq!(regions[1].1, "第一段中文内容。");
        assert_eq!(regions[2].1, "第二段中文内容。");
    }

    #[test]
    fn test_structural_prefix_is_stored_separately() {
        let content = "# 标题\n\n- 第一项\n\n> 引用\n\n1. 有序\n- [x] 完成\n";
        let regions = MarkdownExtractor::extract_regions(content);

        assert_eq!(regions.len(), 5);
        assert_eq!(regions[0].prefix, "# ");
        assert_eq!(regions[0].extract_content(content), Some("标题"));
        assert_eq!(regions[1].prefix, "- ");
        assert_eq!(regions[1].extract_content(content), Some("第一项"));
        assert_eq!(regions[2].prefix, "> ");
        assert_eq!(regions[2].extract_content(content), Some("引用"));
        assert_eq!(regions[3].prefix, "1. ");
        assert_eq!(regions[3].extract_content(content), Some("有序"));
        assert_eq!(regions[4].prefix, "- [x] ");
        assert_eq!(regions[4].extract_content(content), Some("完成"));
    }

    #[test]
    fn test_fenced_code_blocks_are_skipped() {
        let content =
            "说明文字。\n\n```rust\n// 代码内注释\nlet x = \"字符串\";\n```\n\n结尾文字。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].1, "说明文字。");
        assert_eq!(regions[1].1, "结尾文字。");
    }

    #[test]
    fn test_indented_code_block_is_skipped() {
        let content = "说明。\n\n    // 缩进代码\n    let x = 1;\n\n结尾。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].1, "说明。");
        assert_eq!(regions[1].1, "结尾。");
    }

    #[test]
    fn test_tilde_fences_are_skipped() {
        let content = "正文。\n\n~~~\ncode ~~~ inside\n~~~\n\n尾段。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].1, "正文。");
        assert_eq!(regions[1].1, "尾段。");
    }

    #[test]
    fn test_single_line_html_comment() {
        let content = "正文。\n\n<!-- 这是注释 -->\n\n尾段。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 3);
        assert_eq!(regions[1].0, TextRegionType::BlockComment);
        assert_eq!(regions[1].1, " 这是注释 ");
    }

    #[test]
    fn test_multi_line_html_comment() {
        let content = "正文。\n\n<!-- 第一行\n第二行 -->\n\n尾段。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 3);
        assert_eq!(regions[1].0, TextRegionType::BlockComment);
        assert!(regions[1].1.contains("第一行"));
        assert!(regions[1].1.contains("第二行"));
    }

    #[test]
    fn test_yaml_front_matter_is_skipped() {
        let content = "---\ntitle: 配置说明\nlayout: page\n---\n\n正文内容。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "正文内容。");
    }

    #[test]
    fn test_toml_front_matter_is_skipped() {
        let content = "+++\ntitle = \"配置说明\"\n+++\n\n正文内容。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "正文内容。");
    }

    #[test]
    fn test_consecutive_list_items_are_individual_regions() {
        let content = "- 列表项一\n- 列表项二\n- 列表项三\n\n下一段。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 4);
        assert_eq!(regions[0].1, "列表项一");
        assert_eq!(regions[1].1, "列表项二");
        assert_eq!(regions[2].1, "列表项三");
        assert_eq!(regions[3].1, "下一段。");
    }

    #[test]
    fn test_consecutive_plain_lines_form_one_block() {
        let content = "第一行文字\n第二行文字\n\n下一段。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].1, "第一行文字\n第二行文字");
        assert_eq!(regions[1].1, "下一段。");
    }

    #[test]
    fn test_table_rows_are_skipped() {
        let content = "| 列一 | 列二 |\n|---|---|\n| 中文 | 值 |\n\n正文。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "正文。");
    }

    #[test]
    fn test_offsets_point_at_original_content() {
        let content = "第一段。\n\n第二段。\n";
        let regions = MarkdownExtractor::extract_regions(content);

        for region in &regions {
            let full = region.extract_full(content).expect("full range");
            assert!(content.contains(full));
            let inner = region.extract_content(content).expect("content range");
            assert_eq!(inner, full);
        }
    }

    #[test]
    fn test_empty_and_comment_only_content() {
        assert!(MarkdownExtractor::extract_regions("").is_empty());
        assert!(MarkdownExtractor::extract_regions("\n\n\n").is_empty());
        let regions = extract("<!-- 只有注释 -->\n");
        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].0, TextRegionType::BlockComment);
    }

    #[test]
    fn test_horizontal_rule_is_skipped() {
        let content = "***\n\n___\n\n正文。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "正文。");
    }
}
