//! Line-oriented prose extractors for reStructuredText, AsciiDoc and subtitles
//!
//! The generic format extractors cover Markdown/Markup/KeyValue. This module
//! adds lightweight line-based extraction for formats that upstream does not
//! yet handle: reStructuredText (`.rst`), AsciiDoc (`.adoc`/`.asciidoc`) and
//! subtitle files (`.srt`/`.vtt`).
//!
//! Each extractor emits [`TextRegionType::Text`] regions so that filtering,
//! deduplication and write-back are reused unchanged.

use crate::parser::scanner::region::{TextRegion, TextRegionType};

/// Documentation format handled by [`DocFormatExtractor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DocFormatKind {
    Rst,
    Asciidoc,
    Srt,
    Vtt,
}

impl DocFormatKind {
    /// Map a file extension to a documentation format.
    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "rst" => Some(Self::Rst),
            "adoc" | "asciidoc" => Some(Self::Asciidoc),
            "srt" => Some(Self::Srt),
            "vtt" => Some(Self::Vtt),
            _ => None,
        }
    }
}

/// Extractor for line-oriented documentation formats.
pub struct DocFormatExtractor;

impl DocFormatExtractor {
    /// Extract translation regions for `kind` from `content`.
    pub fn extract_regions(kind: DocFormatKind, content: &str) -> Vec<TextRegion> {
        match kind {
            DocFormatKind::Rst => scan_rst(content),
            DocFormatKind::Asciidoc => scan_asciidoc(content),
            DocFormatKind::Srt | DocFormatKind::Vtt => scan_subtitle(content),
        }
    }
}

/// Emit a `Text` region for a line, stripping the given structural prefix.
fn push_line(
    content: &str,
    line_start: usize,
    line: &str,
    prefix_len: usize,
    out: &mut Vec<TextRegion>,
) {
    let trimmed_start = line.len() - line.trim_start().len();
    let cs = line_start + trimmed_start + prefix_len;
    let ce = line_start + line.trim_end().len();
    if cs >= ce {
        return;
    }
    if content.get(cs..ce).is_none() {
        return;
    }
    let prefix = line
        .trim_start()
        .get(..prefix_len)
        .map(|s| s.to_string())
        .unwrap_or_default();
    out.push(
        TextRegion::new(TextRegionType::Text, line_start, line_start + line.len())
            .with_prefix(prefix)
            .with_content_range(cs, ce),
    );
}

fn scan_rst(content: &str) -> Vec<TextRegion> {
    let mut regions = Vec::new();
    let mut skip_indent: Option<usize> = None;
    let mut offset = 0usize;

    for raw in content.split_inclusive('\n') {
        let line_start = offset;
        offset += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim();
        let indent = line.len() - line.trim_start().len();

        if let Some(threshold) = skip_indent {
            if trimmed.is_empty() {
                continue;
            }
            if indent > threshold {
                continue;
            }
            skip_indent = None;
        }

        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("..") {
            skip_indent = Some(indent);
            continue;
        }
        if trimmed.ends_with("::") {
            skip_indent = Some(indent);
            continue;
        }
        if is_adornment(trimmed) {
            continue;
        }
        let prefix = structural_prefix_len(trimmed, false, false);
        push_line(content, line_start, line, prefix, &mut regions);
    }

    regions
}

fn scan_asciidoc(content: &str) -> Vec<TextRegion> {
    let mut regions = Vec::new();
    let mut fence: Option<char> = None;
    let mut offset = 0usize;

    for raw in content.split_inclusive('\n') {
        let line_start = offset;
        offset += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim();

        if let Some(ch) = delimited_fence_char(trimmed) {
            match fence {
                Some(open) if open == ch => fence = None,
                None => fence = Some(ch),
                _ => {}
            }
            continue;
        }
        if fence.is_some() {
            continue;
        }
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("//") {
            continue;
        }
        if is_attribute_line(trimmed) {
            continue;
        }
        if is_adornment(trimmed) {
            continue;
        }
        let prefix = structural_prefix_len(trimmed, true, true);
        push_line(content, line_start, line, prefix, &mut regions);
    }

    regions
}

fn scan_subtitle(content: &str) -> Vec<TextRegion> {
    let mut regions = Vec::new();
    let mut offset = 0usize;

    for raw in content.split_inclusive('\n') {
        let line_start = offset;
        offset += raw.len();
        let line = raw.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim();

        if trimmed.is_empty() {
            continue;
        }
        let upper = trimmed.to_ascii_uppercase();
        if upper.starts_with("WEBVTT")
            || upper.starts_with("NOTE")
            || upper.starts_with("STYLE")
            || upper.starts_with("REGION")
        {
            continue;
        }
        if trimmed.chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        if trimmed.contains("-->") {
            continue;
        }
        push_line(content, line_start, line, 0, &mut regions);
    }

    regions
}

/// Byte length of a leading structural marker (`#`, `=`, `-`, `*`, `+`, `.`, `1.`).
fn structural_prefix_len(t: &str, allow_equals: bool, allow_dot: bool) -> usize {
    if t.is_empty() {
        return 0;
    }
    let bytes = t.as_bytes();

    if allow_equals && bytes[0] == b'=' {
        let n = bytes.iter().take_while(|&&b| b == b'=').count();
        if n <= 6 {
            let rest = &t[n..];
            if rest.starts_with(' ') || rest.starts_with('\t') {
                return n + count_blank(rest);
            }
        }
        return 0;
    }

    match bytes[0] {
        b'-' | b'*' | b'+' => {
            let rest = &t[1..];
            if rest.starts_with(' ') || rest.starts_with('\t') {
                1 + count_blank(rest)
            } else {
                0
            }
        }
        b'.' if allow_dot => {
            let rest = &t[1..];
            if rest.starts_with(' ') || rest.starts_with('\t') {
                1 + count_blank(rest)
            } else {
                0
            }
        }
        b'0'..=b'9' => {
            let digits = bytes.iter().take_while(|&&b| b.is_ascii_digit()).count();
            if (1..=9).contains(&digits) {
                if let Some(rest) = t[digits..].strip_prefix('.') {
                    if rest.starts_with(' ') || rest.starts_with('\t') {
                        return digits + 1 + count_blank(rest);
                    }
                }
            }
            0
        }
        _ => 0,
    }
}

fn count_blank(s: &str) -> usize {
    s.len() - s.trim_start_matches([' ', '\t']).len()
}

/// A line made solely of three or more identical punctuation characters.
fn is_adornment(t: &str) -> bool {
    let mut chars = t.chars();
    let first = match chars.next() {
        Some(c) => c,
        None => return false,
    };
    if !matches!(
        first,
        '=' | '-' | '~' | '^' | '"' | '\'' | '+' | '*' | '_' | '#'
    ) {
        return false;
    }
    let count = t.chars().count();
    count >= 3 && t.chars().all(|c| c == first)
}

/// AsciiDoc delimited block fence: a whole line of 4+ identical `-`, `.` or `+`.
fn delimited_fence_char(t: &str) -> Option<char> {
    let mut chars = t.chars();
    let first = chars.next()?;
    if !matches!(first, '-' | '.' | '+') {
        return None;
    }
    let count = t.chars().take_while(|&c| c == first).count();
    if count >= 4 && count == t.chars().count() {
        Some(first)
    } else {
        None
    }
}

/// AsciiDoc attribute entry such as `:name: value`.
fn is_attribute_line(t: &str) -> bool {
    let rest = match t.strip_prefix(':') {
        Some(r) => r,
        None => return false,
    };
    match rest.find(':') {
        Some(pos) if pos > 0 => rest[..pos]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contents(content: &str, kind: DocFormatKind) -> Vec<String> {
        DocFormatExtractor::extract_regions(kind, content)
            .iter()
            .filter_map(|r| r.extract_content(content).map(|s| s.to_string()))
            .collect()
    }

    #[test]
    fn rst_extracts_prose_and_skips_code_block() {
        let rst = "标题\n====\n\n正文段落\n\n.. code-block:: rust\n\n    // 代码里的中文\n";
        assert_eq!(
            contents(rst, DocFormatKind::Rst),
            vec!["标题".to_string(), "正文段落".to_string()]
        );
    }

    #[test]
    fn rst_extracts_list_items() {
        let rst = "- 第一项\n- 第二项\n";
        assert_eq!(
            contents(rst, DocFormatKind::Rst),
            vec!["第一项".to_string(), "第二项".to_string()]
        );
    }

    #[test]
    fn asciidoc_extracts_heading_and_body() {
        let adoc = "== 标题\n\n正文\n\n----\n代码中文\n----\n";
        assert_eq!(
            contents(adoc, DocFormatKind::Asciidoc),
            vec!["标题".to_string(), "正文".to_string()]
        );
    }

    #[test]
    fn srt_skips_index_and_timeline() {
        let srt = "1\n00:00:01,000 --> 00:00:02,000\n第一句字幕\n\n2\n00:00:03,000 --> 00:00:04,000\n第二句字幕\n";
        assert_eq!(
            contents(srt, DocFormatKind::Srt),
            vec!["第一句字幕".to_string(), "第二句字幕".to_string()]
        );
    }

    #[test]
    fn vtt_skips_header_and_timeline() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n字幕内容\n";
        assert_eq!(
            contents(vtt, DocFormatKind::Vtt),
            vec!["字幕内容".to_string()]
        );
    }

    #[test]
    fn from_extension_maps_formats() {
        assert_eq!(
            DocFormatKind::from_extension("rst"),
            Some(DocFormatKind::Rst)
        );
        assert_eq!(
            DocFormatKind::from_extension("adoc"),
            Some(DocFormatKind::Asciidoc)
        );
        assert_eq!(
            DocFormatKind::from_extension("srt"),
            Some(DocFormatKind::Srt)
        );
        assert_eq!(
            DocFormatKind::from_extension("vtt"),
            Some(DocFormatKind::Vtt)
        );
        assert_eq!(DocFormatKind::from_extension("md"), None);
    }
}
