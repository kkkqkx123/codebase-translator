//! HTML/XML tag-text extractor
//!
//! Extracts the visible text nodes between tags as [`TextRegionType::Text`]
//! regions, and HTML-style comments (`<!-- ... -->`) as
//! [`TextRegionType::BlockComment`] regions.
//!
//! Skipped content:
//! - Tag syntax itself, including attributes — attribute values are **not**
//!   extracted by default, which fixes the previous behaviour where every
//!   quoted attribute (`class="中文"`) was treated as a translatable string.
//! - `<script>` and `<style>` raw-text elements, whose content is code or
//!   CSS rather than document text.
//! - `<!DOCTYPE ...>` and `<?xml ... ?>` declarations.
//! - `<![CDATA[ ... ]]>` sections (kept verbatim; usually machine data).
//!
//! Known limitation: a literal `>` inside an unquoted attribute value can
//! truncate tag parsing (extremely rare in practice).

use crate::parser::scanner::region::{TextRegion, TextRegionType};

pub struct MarkupExtractor;

impl MarkupExtractor {
    pub fn extract_regions(content: &str) -> Vec<TextRegion> {
        let bytes = content.as_bytes();
        let mut regions = Vec::new();
        let mut i = 0usize;
        let mut text_start: Option<usize> = None;
        let mut text_end = 0usize;

        while i < bytes.len() {
            match bytes[i] {
                b'<' => {
                    flush_text(&mut regions, &mut text_start, text_end);

                    if content[i..].starts_with("<!--") {
                        match content[i + 4..].find("-->") {
                            Some(rel) => {
                                let full_end = i + 4 + rel + 3;
                                regions.push(super::comment_region(i, full_end));
                                i = full_end;
                            }
                            // Unterminated comment: swallow the rest.
                            None => i = bytes.len(),
                        }
                        continue;
                    }

                    if let Some(name) = raw_tag_name(content, i) {
                        let after_open = find_tag_end(content, i);
                        i = find_raw_close(content, after_open, name);
                        continue;
                    }

                    if content[i..].starts_with("<![CDATA[") {
                        i = match content[i + 9..].find("]]>") {
                            Some(rel) => i + 9 + rel + 3,
                            None => bytes.len(),
                        };
                        continue;
                    }

                    i = find_tag_end(content, i);
                }
                c if c.is_ascii_whitespace() => {
                    i += 1;
                }
                _ => {
                    if text_start.is_none() {
                        text_start = Some(i);
                    }
                    text_end = i + 1;
                    i += 1;
                }
            }
        }
        flush_text(&mut regions, &mut text_start, text_end);

        regions
    }
}

/// `<script>`/`<style>` open their raw-text element mode where tags are not
/// parsed until the matching closing tag.
///
/// Uses byte-wise comparison (never slicing into the string) so multi-byte
/// UTF-8 content cannot panic on a non-char-boundary slice.
fn raw_tag_name(content: &str, open: usize) -> Option<&'static str> {
    let bytes = content.as_bytes();
    for name in ["script", "style", "pre", "code", "textarea"] {
        let prefix = format!("<{}", name);
        let p = prefix.as_bytes();
        if bytes.len() - open < p.len() {
            continue;
        }
        if bytes[open..open + p.len()].eq_ignore_ascii_case(p) {
            match bytes.get(open + p.len()) {
                Some(b'>') | Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') => {
                    return Some(name)
                }
                _ => {}
            }
        }
    }
    None
}

/// Finds the end of a tag (just past `>`), being quote-aware so a `>` inside
/// an attribute value does not terminate the tag early.
fn find_tag_end(content: &str, open: usize) -> usize {
    let bytes = content.as_bytes();
    let mut j = open + 1;
    let mut quote: Option<u8> = None;
    while j < bytes.len() {
        match quote {
            Some(q) => {
                if bytes[j] == q {
                    quote = None;
                }
            }
            None => match bytes[j] {
                b'"' | b'\'' => quote = Some(bytes[j]),
                b'>' => return j + 1,
                _ => {}
            },
        }
        j += 1;
    }
    bytes.len()
}

/// Skips the raw text of `<script>`/`<style>` up to (and including) the
/// closing tag. Case-insensitive, per HTML parsing rules.
fn find_raw_close(content: &str, from: usize, name: &str) -> usize {
    let lower = content.to_ascii_lowercase();
    let close = format!("</{}", name);
    if let Some(pos) = lower[from..].find(&close) {
        find_tag_end(content, from + pos)
    } else {
        content.len()
    }
}

fn flush_text(regions: &mut Vec<TextRegion>, text_start: &mut Option<usize>, text_end: usize) {
    if let Some(start) = text_start.take() {
        if text_end > start {
            regions.push(TextRegion::new(TextRegionType::Text, start, text_end));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extract(content: &str) -> Vec<(TextRegionType, String)> {
        MarkupExtractor::extract_regions(content)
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
    fn test_tag_text_extracted() {
        let content = "<p>你好世界</p>";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].0, TextRegionType::Text);
        assert_eq!(regions[0].1, "你好世界");
    }

    #[test]
    fn test_attribute_values_not_extracted() {
        let content = "<div class=\"中文类名\" title=\"提示文本\">正文内容</div>";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "正文内容");
    }

    #[test]
    fn test_adjacent_text_nodes() {
        let content = "<p>你好 <b>世界</b></p>";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].1, "你好");
        assert_eq!(regions[1].1, "世界");
    }

    #[test]
    fn test_script_and_style_skipped() {
        let content = "<p>文本</p><script>var msg = '脚本内中文';</script><style>.a::before{content:'样式内中文'}</style><p>尾文本</p>";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].1, "文本");
        assert_eq!(regions[1].1, "尾文本");
    }

    #[test]
    fn test_pre_code_and_textarea_skipped() {
        let content = "<p>文本</p><pre>代码中文</pre><code>内联中文</code><textarea>编辑中文</textarea><p>尾文本</p>";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].1, "文本");
        assert_eq!(regions[1].1, "尾文本");
    }

    #[test]
    fn test_script_open_tag_attributes_and_case_insensitive_close() {
        let content = "<SCRIPT SRC=\"a.js\">中文脚本</SCRIPT><p>正文</p>";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "正文");
    }

    #[test]
    fn test_comment_becomes_block_comment() {
        let content = "<!-- 配置说明 -->\n<p>正文</p>";
        let regions = extract(content);

        assert_eq!(regions.len(), 2);
        assert_eq!(regions[0].0, TextRegionType::BlockComment);
        assert_eq!(regions[0].1, " 配置说明 ");
        assert_eq!(regions[1].1, "正文");
    }

    #[test]
    fn test_doctype_and_xml_declaration_skipped() {
        let content = "<?xml version=\"1.0\"?><!DOCTYPE note><note>中文内容</note>";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "中文内容");
    }

    #[test]
    fn test_cdata_skipped() {
        let content = "<root><![CDATA[机数据 < >]]></root><p>正文</p>";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "正文");
    }

    #[test]
    fn test_svg_text_node() {
        let content = "<svg><text>中文标签</text></svg>";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "中文标签");
    }

    #[test]
    fn test_offsets_point_at_original_content() {
        let content = "<div>第一段</div><span>第二段</span>";
        let regions = MarkupExtractor::extract_regions(content);

        for region in &regions {
            let full = region.extract_full(content).expect("full range");
            assert_eq!(full, region.extract_content(content).expect("inner"));
            assert!(content.contains(full));
        }
    }

    #[test]
    fn test_multiline_text_node() {
        let content = "<p>第一行\n第二行</p>";
        let regions = extract(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].1, "第一行\n第二行");
    }
}
