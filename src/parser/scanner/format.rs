//! Format-aware extractors for document-style formats
//!
//! The generic character scanner identifies regions through comment/string
//! delimiters, which works well for source code but misses the actual
//! content of document-style formats: Markdown body text, HTML/XML tag
//! text and unquoted YAML/TOML values carry no delimiters at all.
//!
//! Each format gets a dedicated extractor that produces the same
//! [`TextRegion`] output as the generic scanner, so filtering,
//! deduplication, translation and write-back are reused unchanged.
//!
//! Extension dispatch ([`FormatExtractor::for_extension`]):
//!
//! - `md`, `markdown` → [`markdown::MarkdownExtractor`] (gated by
//!   `extraction.markdown_text`)
//! - `html`, `htm`, `xml`, `svg` → [`markup::MarkupExtractor`] (gated by
//!   `extraction.html_tag_text`)
//! - `yaml`, `yml`, `toml`, `ini`, `conf` → [`keyvalue::KeyValueExtractor`]
//!   (gated by `extraction.config_values`; plain `.txt` files keep the
//!   generic scanner behaviour)

pub mod doc_format;
pub mod json;
pub mod keyvalue;
pub mod markdown;
pub mod markup;

use crate::parser::scanner::region::{TextRegion, TextRegionType};

/// Switches for the format-aware extractors.
///
/// Mirrors the `[extraction]` flags `markdown_text`, `html_tag_text` and
/// `config_values` from the project configuration.
#[derive(Debug, Clone, Copy)]
pub struct FormatExtractionConfig {
    /// Extract Markdown body text (paragraphs, headings, list items).
    pub markdown_text: bool,
    /// Extract HTML/XML text nodes between tags.
    pub html_tag_text: bool,
    /// Extract unquoted YAML/TOML/INI values.
    pub config_values: bool,
    /// Extract reStructuredText / AsciiDoc body and subtitle text.
    pub doc_format_text: bool,
    /// Whether comment regions (Markdown/HTML `<!-- -->`) are extracted.
    pub comments: bool,
    /// Extract JSON/JSONC/JSON5 string **values** (keys are skipped).
    ///
    /// This is driven by `extraction.string_literals` so JSON keeps the
    /// default behaviour of not translating string literals.
    pub json_values: bool,
}

impl Default for FormatExtractionConfig {
    fn default() -> Self {
        Self {
            markdown_text: true,
            html_tag_text: true,
            config_values: true,
            doc_format_text: true,
            comments: true,
            json_values: false,
        }
    }
}

/// Format-aware extractor dispatched by file extension.
///
/// An enum instead of a trait object keeps dispatch deterministic and
/// allocation-free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatExtractor {
    /// Markdown body text extractor
    Markdown,
    /// HTML/XML tag-text extractor
    Markup,
    /// YAML/TOML/INI value extractor
    KeyValue,
    /// reStructuredText / AsciiDoc / subtitle extractor
    DocFormat(doc_format::DocFormatKind),
    /// JSON/JSONC/JSON5 string-value extractor
    Json,
}

impl FormatExtractor {
    /// Returns the format extractor responsible for `ext`, honoring the
    /// per-format extraction switches. Returns `None` when the extension is
    /// not a document-style format or its extractor is disabled, in which
    /// case the generic scanner keeps handling the file.
    pub fn for_extension(ext: &str, config: &FormatExtractionConfig) -> Option<Self> {
        let ext = ext.to_lowercase();
        match ext.as_str() {
            "md" | "markdown" if config.markdown_text => Some(Self::Markdown),
            "html" | "htm" | "xml" | "svg" if config.html_tag_text => Some(Self::Markup),
            "yaml" | "yml" | "toml" | "ini" | "conf" | "properties" if config.config_values => {
                Some(Self::KeyValue)
            }
            "rst" | "adoc" | "asciidoc" | "srt" | "vtt" if config.doc_format_text => {
                doc_format::DocFormatKind::from_extension(ext.as_str()).map(Self::DocFormat)
            }
            "json" | "jsonc" | "json5" if config.json_values => Some(Self::Json),
            _ => None,
        }
    }

    /// Dispatch by file name so extension-less files such as `.env` can use
    /// the key-value extractor.
    pub fn for_filename(filename: &str, config: &FormatExtractionConfig) -> Option<Self> {
        let name = filename
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(filename)
            .to_ascii_lowercase();

        if (name == ".env" || name.starts_with(".env.")) && config.config_values {
            return Some(Self::KeyValue);
        }

        let ext = std::path::Path::new(filename)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        Self::for_extension(ext, config)
    }

    /// Extracts translation regions from `content`.
    pub fn extract_regions(&self, content: &str) -> Vec<TextRegion> {
        match self {
            Self::Markdown => markdown::MarkdownExtractor::extract_regions(content),
            Self::Markup => markup::MarkupExtractor::extract_regions(content),
            Self::KeyValue => keyvalue::KeyValueExtractor::extract_regions(content),
            Self::DocFormat(kind) => {
                doc_format::DocFormatExtractor::extract_regions(*kind, content)
            }
            Self::Json => json::JsonExtractor::extract_regions(content),
        }
    }
}

/// Builds a region for an HTML-style comment (`<!-- ... -->`).
///
/// The full range spans the delimiters; the content range covers only the
/// inner text, mirroring how the generic scanner stores comment markers in
/// prefix/suffix so write-back preserves the original formatting.
pub(crate) fn comment_region(full_start: usize, full_end: usize) -> TextRegion {
    let inner_start = (full_start + 4).min(full_end);
    let inner_end = full_end.saturating_sub(3).max(inner_start);
    TextRegion::new(TextRegionType::BlockComment, full_start, full_end)
        .with_prefix("<!--")
        .with_suffix("-->")
        .with_content_range(inner_start, inner_end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_for_extension_dispatch() {
        let config = FormatExtractionConfig::default();
        assert_eq!(
            FormatExtractor::for_extension("md", &config),
            Some(FormatExtractor::Markdown)
        );
        assert_eq!(
            FormatExtractor::for_extension("MD", &config),
            Some(FormatExtractor::Markdown)
        );
        assert_eq!(
            FormatExtractor::for_extension("html", &config),
            Some(FormatExtractor::Markup)
        );
        assert_eq!(
            FormatExtractor::for_extension("svg", &config),
            Some(FormatExtractor::Markup)
        );
        assert_eq!(
            FormatExtractor::for_extension("yaml", &config),
            Some(FormatExtractor::KeyValue)
        );
        assert_eq!(
            FormatExtractor::for_extension("toml", &config),
            Some(FormatExtractor::KeyValue)
        );
        assert_eq!(
            FormatExtractor::for_extension("rst", &config),
            Some(FormatExtractor::DocFormat(doc_format::DocFormatKind::Rst))
        );
        assert_eq!(
            FormatExtractor::for_extension("srt", &config),
            Some(FormatExtractor::DocFormat(doc_format::DocFormatKind::Srt))
        );

        // Plain text keeps the generic scanner.
        assert_eq!(FormatExtractor::for_extension("txt", &config), None);
        // Source code extensions keep the generic scanner.
        assert_eq!(FormatExtractor::for_extension("rs", &config), None);
        assert_eq!(FormatExtractor::for_extension("unknown", &config), None);

        // Switches disable the corresponding extractor.
        let off = FormatExtractionConfig {
            markdown_text: false,
            html_tag_text: false,
            config_values: false,
            doc_format_text: false,
            comments: false,
            json_values: false,
        };
        assert_eq!(FormatExtractor::for_extension("md", &off), None);
        assert_eq!(FormatExtractor::for_extension("html", &off), None);
        assert_eq!(FormatExtractor::for_extension("yaml", &off), None);
        assert_eq!(FormatExtractor::for_extension("rst", &off), None);
        assert_eq!(FormatExtractor::for_extension("json", &off), None);

        let json = FormatExtractionConfig {
            json_values: true,
            ..FormatExtractionConfig::default()
        };
        assert_eq!(
            FormatExtractor::for_extension("json", &json),
            Some(FormatExtractor::Json)
        );
        assert_eq!(
            FormatExtractor::for_filename("settings/.env", &FormatExtractionConfig::default()),
            Some(FormatExtractor::KeyValue)
        );
        assert_eq!(
            FormatExtractor::for_extension("properties", &FormatExtractionConfig::default()),
            Some(FormatExtractor::KeyValue)
        );
    }

    #[test]
    fn test_comment_region_offsets() {
        let content = "<!-- 你好 -->";
        let region = comment_region(0, content.len());
        assert_eq!(region.region_type, TextRegionType::BlockComment);
        assert_eq!(region.extract_content(content), Some(" 你好 "));
        assert_eq!(region.extract_full(content), Some(content));
    }
}
