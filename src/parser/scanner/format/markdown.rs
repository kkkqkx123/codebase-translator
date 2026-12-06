//! Markdown body-text extractor
//!
//! Produces translation regions for Markdown documents:
//!
//! - Body text blocks (paragraphs, headings, list items, quotes) separated
//!   by blank lines, emitted as [`TextRegionType::Text`].
//! - HTML comments (`<!-- ... -->`, single- or multi-line) emitted as
//!   [`TextRegionType::BlockComment`], matching the generic scanner's
//!   previous behaviour for `.md` files.
//!
//! Skipped content: YAML front matter (a leading `---` block) and fenced
//! code blocks (``` or ~~~). Inline code spans and link targets are not
//! split out of their block; the placeholder/translation layer is
//! responsible for keeping them intact.

use crate::parser::scanner::region::{TextRegion, TextRegionType};

pub struct MarkdownExtractor;

impl MarkdownExtractor {
    pub fn extract_regions(content: &str) -> Vec<TextRegion> {
        let mut regions = Vec::new();

        let mut offset = 0usize;
        let mut block_start: Option<usize> = None;
        let mut block_end = 0usize;
        let mut fence: Option<char> = None;
        let mut html_comment_start: Option<usize> = None;
        let mut front_matter_open = is_front_matter_open(content);

        for line in content.split_inclusive('\n') {
            let line_start = offset;
            let line_end = line_start + line.len();
            offset = line_end;
            let trimmed = line.trim_end();

            if front_matter_open {
                // The opening `---` is the first line; a later `---` closes it.
                if line_start > 0 && trimmed == "---" {
                    front_matter_open = false;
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

            // Fence opening flushes the pending text block.
            if let Some(f) = fence_open(trimmed) {
                flush_block(&mut regions, &mut block_start, block_end);
                fence = Some(f);
                continue;
            }

            // HTML comment: single-line, or the start of a multi-line one.
            if trimmed.starts_with("<!--") {
                flush_block(&mut regions, &mut block_start, block_end);
                if let Some(idx) = trimmed.find("-->") {
                    let full_end = line_start + idx + 3;
                    regions.push(super::comment_region(line_start, full_end));
                } else {
                    html_comment_start = Some(line_start);
                }
                continue;
            }

            // Blank lines separate text blocks.
            if trimmed.is_empty() {
                flush_block(&mut regions, &mut block_start, block_end);
                continue;
            }

            if block_start.is_none() {
                block_start = Some(line_start);
            }
            // Exclude the trailing newline so block content ends on the last
            // non-empty character of the line.
            block_end = line_start + trimmed.len();
        }

        // Unterminated HTML comment: treat the remainder as comment content.
        if let Some(start) = html_comment_start {
            regions.push(super::comment_region(start, content.len()));
        }
        flush_block(&mut regions, &mut block_start, block_end);

        regions
    }
}

fn is_front_matter_open(content: &str) -> bool {
    content.starts_with("---\n") || content == "---"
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

fn flush_block(regions: &mut Vec<TextRegion>, block_start: &mut Option<usize>, block_end: usize) {
    if let Some(start) = block_start.take() {
        if block_end > start {
            regions.push(TextRegion::new(TextRegionType::Text, start, block_end));
        }
    }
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
        assert_eq!(regions[0].1, "# 标题");
        assert_eq!(regions[1].1, "第一段中文内容。");
        assert_eq!(regions[2].1, "第二段中文内容。");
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
    fn test_front_matter_is_skipped() {
        let content = "---\ntitle: 配置说明\nlayout: page\n---\n\n正文内容。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "正文内容。");
    }

    #[test]
    fn test_consecutive_lines_form_one_block() {
        let content = "- 列表项一\n- 列表项二\n- 列表项三\n\n下一段。\n";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert!(regions[0].1.contains("列表项一"));
        assert!(regions[0].1.contains("列表项三"));
        assert_eq!(regions[1].1, "下一段。");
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
}
