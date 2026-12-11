//! Core text scanner for extracting translatable text regions
//!
//! Uses character-by-character scanning to identify comments, strings,
//! and other text regions without relying on AST parsing.
//!
//! The scanner performs no language filtering: every matched region that
//! passes the type/length gates is emitted, and the Filter layer decides
//! language suitability afterwards.

use crate::parser::scanner::language::ScannerLanguageConfig;
use crate::parser::scanner::region::{PlaceholderSpan, TextRegion, TextRegionType};

/// Scanner configuration
///
/// The scanner extracts region types without any language filtering.
/// Language filtering is the sole responsibility of the Filter layer
/// (based on `translate.source_langs` / `filter.extract_languages`).
#[derive(Debug, Clone)]
pub struct ScannerConfig {
    /// Extract comments
    pub extract_comments: bool,
    /// Extract doc strings
    pub extract_doc_strings: bool,
    /// Extract strings (includes regular strings and template strings)
    pub extract_strings: bool,
    /// Minimum content length
    pub min_length: usize,
    /// Maximum content length
    pub max_length: usize,
}

impl Default for ScannerConfig {
    fn default() -> Self {
        Self {
            extract_comments: true,
            extract_doc_strings: true,
            extract_strings: false,
            min_length: 1,
            max_length: 10000,
        }
    }
}

impl ScannerConfig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_comments(mut self, extract: bool) -> Self {
        self.extract_comments = extract;
        self
    }

    pub fn with_doc_strings(mut self, extract: bool) -> Self {
        self.extract_doc_strings = extract;
        self
    }

    pub fn with_strings(mut self, extract: bool) -> Self {
        self.extract_strings = extract;
        self
    }

    pub fn with_min_length(mut self, len: usize) -> Self {
        self.min_length = len;
        self
    }

    pub fn with_max_length(mut self, len: usize) -> Self {
        self.max_length = len;
        self
    }

    pub fn should_extract_type(&self, region_type: TextRegionType) -> bool {
        match region_type {
            TextRegionType::LineComment | TextRegionType::BlockComment => self.extract_comments,
            TextRegionType::DocComment => self.extract_doc_strings,
            // All string types (including template strings) are controlled by extract_strings
            TextRegionType::SingleQuotedString
            | TextRegionType::DoubleQuotedString
            | TextRegionType::TemplateString
            | TextRegionType::RawString
            | TextRegionType::MultiLineString => self.extract_strings,
            // Free-text regions only come from format-aware extractors,
            // which have their own extraction switches. The generic scanner
            // never produces them.
            TextRegionType::Text => false,
        }
    }
}

/// Language-aware text scanner
pub struct TextScanner {
    /// Language configuration
    language: ScannerLanguageConfig,
    /// Scanner configuration
    config: ScannerConfig,
}

impl TextScanner {
    /// Create a new scanner with language config
    pub fn new(language: ScannerLanguageConfig, config: ScannerConfig) -> Self {
        Self { language, config }
    }

    /// Create a scanner from file extension
    pub fn from_extension(ext: &str, config: ScannerConfig) -> Option<Self> {
        ScannerLanguageConfig::from_extension(ext).map(|lang| Self::new(lang, config))
    }

    /// Scan content and extract all text regions containing target languages
    pub fn scan(&self, content: &str) -> Vec<TextRegion> {
        let mut regions = Vec::new();
        let bytes = content.as_bytes();
        let mut pos = 0;

        while pos < bytes.len() {
            if let Some(region) = self.try_scan_region(bytes, pos, content) {
                let next_pos = region.full_end;
                if let Some(accepted) = self.accept_or_fallback(region, content) {
                    regions.push(accepted);
                }
                pos = next_pos;
                continue;
            }

            pos += 1;
        }

        regions
    }

    /// Try to scan any type of text region starting at position
    fn try_scan_region(&self, bytes: &[u8], pos: usize, _content: &str) -> Option<TextRegion> {
        if pos >= bytes.len() {
            return None;
        }

        // C++ raw strings use a delimiter between R" and the opening
        // parenthesis (for example R"sql(...)sql"), which the generic raw
        // string scanner cannot represent.
        if self.language.name == "cpp" {
            if let Some(region) = self.scan_cpp_raw_string(bytes, pos) {
                return Some(region);
            }
        }

        // PostgreSQL dollar-quoted strings: $$...$$ or $tag$...$tag$.
        if self.language.name == "pgsql" {
            if let Some(region) = self.scan_pgsql_dollar_string(bytes, pos) {
                return Some(region);
            }
        }

        // Try doc comments first (longest prefix)
        for prefix in &self.language.doc_comment_prefixes {
            if bytes[pos..].starts_with(prefix.as_bytes()) {
                if prefix.starts_with("/*") || prefix.starts_with("/**") {
                    return self.scan_block_doc_comment(bytes, pos, prefix);
                } else if *prefix == "\"\"\"" || *prefix == "'''" {
                    return self.scan_multiline_string_with_type(
                        bytes,
                        pos,
                        prefix,
                        TextRegionType::DocComment,
                    );
                } else {
                    return self.scan_line_doc_comment(bytes, pos, prefix);
                }
            }
        }

        // Try block comments
        for (start, end) in &self.language.block_comment_delimiters {
            if bytes[pos..].starts_with(start.as_bytes()) {
                if self.is_doc_comment_start(bytes, pos, start) {
                    continue;
                }
                return self.scan_block_comment(bytes, pos, start, end);
            }
        }

        // Try line comments
        for prefix in &self.language.line_comment_prefixes {
            if self.prefix_matches(bytes, pos, prefix) {
                if self.is_doc_comment_or_block_start(bytes, pos, prefix) {
                    continue;
                }
                return self.scan_line_comment(bytes, pos, prefix);
            }
        }

        // Try raw strings
        for prefix in &self.language.raw_string_prefixes {
            if bytes[pos..].starts_with(prefix.as_bytes()) {
                if let Some(region) = self.scan_raw_string(bytes, pos, prefix) {
                    return Some(region);
                }
            }
        }

        // Try multi-line strings
        for delim in &self.language.multiline_delimiters {
            if bytes[pos..].starts_with(delim.as_bytes()) {
                return self.scan_multiline_string(bytes, pos, delim);
            }
        }

        // Try template strings
        if let Some(quote) = self.language.template_quote {
            if bytes[pos] == quote as u8 {
                return self.scan_template_string(bytes, pos);
            }
        }

        // Try regular strings
        for quote in &self.language.string_quotes {
            if bytes[pos] == *quote as u8 {
                return self.scan_quoted_string(bytes, pos, *quote);
            }
        }

        None
    }

    /// Check if position is a doc comment start (to skip in block comment matching)
    fn is_doc_comment_start(&self, bytes: &[u8], pos: usize, start: &str) -> bool {
        for doc_prefix in &self.language.doc_comment_prefixes {
            if doc_prefix.starts_with(start) && bytes[pos..].starts_with(doc_prefix.as_bytes()) {
                return true;
            }
        }
        false
    }

    /// Check if position is a doc comment or block comment start (to skip in line comment matching)
    fn is_doc_comment_or_block_start(&self, bytes: &[u8], pos: usize, prefix: &str) -> bool {
        for doc_prefix in &self.language.doc_comment_prefixes {
            if doc_prefix.starts_with(prefix) && bytes[pos..].starts_with(doc_prefix.as_bytes()) {
                return true;
            }
        }
        for (start, _) in &self.language.block_comment_delimiters {
            if start.starts_with(prefix) && bytes[pos..].starts_with(start.as_bytes()) {
                return true;
            }
        }
        false
    }

    /// Scan a line comment
    fn scan_line_comment(&self, bytes: &[u8], pos: usize, prefix: &str) -> Option<TextRegion> {
        let prefix_len = prefix.len();
        let mut end = pos + prefix_len;

        while end < bytes.len() && bytes[end] != b'\n' && bytes[end] != b'\r' {
            end += 1;
        }

        let content_start = pos + prefix_len;
        let content_start = if content_start < bytes.len() && bytes[content_start] == b' ' {
            content_start + 1
        } else {
            content_start
        };

        Some(
            TextRegion::new(TextRegionType::LineComment, pos, end)
                .with_prefix(prefix)
                .with_content_range(content_start, end),
        )
    }

    /// Scan a line doc comment
    fn scan_line_doc_comment(&self, bytes: &[u8], pos: usize, prefix: &str) -> Option<TextRegion> {
        let prefix_len = prefix.len();
        let mut end = pos + prefix_len;

        while end < bytes.len() && bytes[end] != b'\n' && bytes[end] != b'\r' {
            end += 1;
        }

        let content_start = pos + prefix_len;
        let content_start = if content_start < bytes.len() && bytes[content_start] == b' ' {
            content_start + 1
        } else {
            content_start
        };

        Some(
            TextRegion::new(TextRegionType::DocComment, pos, end)
                .with_prefix(prefix)
                .with_content_range(content_start, end),
        )
    }

    /// Scan a block comment
    fn scan_block_comment(
        &self,
        bytes: &[u8],
        pos: usize,
        start: &str,
        end: &str,
    ) -> Option<TextRegion> {
        let start_len = start.len();
        let mut current = pos + start_len;
        let mut depth = 1usize;
        let nested = self.nested_block_comments();

        while current + end.len() <= bytes.len() {
            if bytes[current..].starts_with(end.as_bytes()) {
                depth = depth.saturating_sub(1);
                if depth > 0 {
                    current += end.len();
                    continue;
                }

                let content_start = pos + start_len;
                let content_end = current;

                let content_start = if content_start < bytes.len() && bytes[content_start] == b' ' {
                    content_start + 1
                } else {
                    content_start
                };

                let content_end = if content_end > 0 && bytes[content_end - 1] == b' ' {
                    content_end - 1
                } else {
                    content_end
                };

                return Some(
                    TextRegion::new(TextRegionType::BlockComment, pos, current + end.len())
                        .with_prefix(start)
                        .with_suffix(end)
                        .with_content_range(content_start, content_end),
                );
            }
            if nested && bytes[current..].starts_with(b"/*") {
                depth += 1;
                current += 2;
                continue;
            }
            current += 1;
        }

        None
    }

    /// Scan a block doc comment
    fn scan_block_doc_comment(&self, bytes: &[u8], pos: usize, prefix: &str) -> Option<TextRegion> {
        let end_marker = "*/";
        let start_len = prefix.len();
        let mut current = pos + start_len;
        let mut depth = 1usize;
        let nested = self.nested_block_comments();

        while current + end_marker.len() <= bytes.len() {
            if bytes[current..].starts_with(end_marker.as_bytes()) {
                depth = depth.saturating_sub(1);
                if depth > 0 {
                    current += end_marker.len();
                    continue;
                }

                let content_start = pos + start_len;
                let content_end = current;

                let content_start = if content_start < bytes.len() && bytes[content_start] == b' ' {
                    content_start + 1
                } else {
                    content_start
                };

                let content_end = if content_end > 0 && bytes[content_end - 1] == b' ' {
                    content_end - 1
                } else {
                    content_end
                };

                return Some(
                    TextRegion::new(TextRegionType::DocComment, pos, current + end_marker.len())
                        .with_prefix(prefix)
                        .with_suffix(end_marker)
                        .with_content_range(content_start, content_end),
                );
            }
            if nested && bytes[current..].starts_with(b"/*") {
                depth += 1;
                current += 2;
                continue;
            }
            current += 1;
        }

        None
    }

    /// Scan a template string (handles nested expressions)
    fn scan_template_string(&self, bytes: &[u8], pos: usize) -> Option<TextRegion> {
        if bytes[pos] != b'`' {
            return None;
        }

        let mut end = pos + 1;
        let mut placeholders = Vec::new();

        while end < bytes.len() {
            match bytes[end] {
                b'\\' => {
                    end += 2;
                    continue;
                }
                b'`' => {
                    end += 1;
                    break;
                }
                b'$' if end + 1 < bytes.len() && bytes[end + 1] == b'{' => {
                    // Record the start position of the complete placeholder (including ${)
                    // Content starts at pos + 1 (after `), so we need to adjust for content-relative position
                    let placeholder_full_start = end; // Position of $
                    end += 2; // Skip ${

                    let mut brace_depth = 1;
                    while end < bytes.len() && brace_depth > 0 {
                        match bytes[end] {
                            b'{' => brace_depth += 1,
                            b'}' => brace_depth -= 1,
                            b'`' => {
                                if let Some(nested) = self.scan_template_string(bytes, end) {
                                    end = nested.full_end;
                                    continue;
                                }
                            }
                            b'\\' => end += 1,
                            _ => {}
                        }
                        end += 1;
                    }

                    // Calculate content-relative positions
                    // Content starts at pos + 1, so subtract (pos + 1) to get content-relative offset
                    let placeholder_start = placeholder_full_start - (pos + 1);
                    let placeholder_end = end - (pos + 1); // end points after }, so this is exclusive end

                    if placeholder_end > placeholder_start {
                        // Extract the COMPLETE placeholder including ${ and }
                        let original = String::from_utf8_lossy(&bytes[placeholder_full_start..end])
                            .to_string();

                        placeholders.push(PlaceholderSpan::new(
                            placeholder_start,
                            placeholder_end,
                            original,
                        ));
                    }
                }
                _ => {
                    end += 1;
                }
            }
        }

        Some(
            TextRegion::new(TextRegionType::TemplateString, pos, end)
                .with_prefix("`")
                .with_suffix("`")
                .with_content_range(pos + 1, end - 1)
                .with_placeholders(placeholders),
        )
    }

    /// Scan a quoted string
    fn scan_quoted_string(&self, bytes: &[u8], pos: usize, quote: char) -> Option<TextRegion> {
        let quote_byte = quote as u8;
        if bytes[pos] != quote_byte {
            return None;
        }

        let mut end = pos + 1;

        while end < bytes.len() {
            match bytes[end] {
                b'\\' => {
                    end += 2;
                    continue;
                }
                b'\n' | b'\r' => {
                    return None;
                }
                c if c == quote_byte => {
                    // SQL escapes a quote by doubling it: 'It''s'.
                    if self.is_sql_family()
                        && quote == '\''
                        && bytes.get(end + 1) == Some(&quote_byte)
                    {
                        end += 2;
                        continue;
                    }
                    end += 1;
                    break;
                }
                _ => {
                    end += 1;
                }
            }
        }

        let region_type = if quote == '"' {
            TextRegionType::DoubleQuotedString
        } else {
            TextRegionType::SingleQuotedString
        };

        Some(
            TextRegion::new(region_type, pos, end)
                .with_prefix(quote.to_string())
                .with_suffix(quote.to_string())
                .with_content_range(pos + 1, end - 1),
        )
    }

    /// Scan a PostgreSQL dollar-quoted string: `$$...$$` or `$tag$...$tag$`.
    fn scan_pgsql_dollar_string(&self, bytes: &[u8], pos: usize) -> Option<TextRegion> {
        if bytes.get(pos) != Some(&b'$') {
            return None;
        }

        let mut tag_end = pos + 1;
        while tag_end < bytes.len()
            && (bytes[tag_end].is_ascii_alphanumeric() || bytes[tag_end] == b'_')
        {
            tag_end += 1;
        }
        if bytes.get(tag_end) != Some(&b'$') {
            return None;
        }

        let delimiter = &bytes[pos..=tag_end];
        let content_start = tag_end + 1;
        let mut end = content_start;

        while end + delimiter.len() <= bytes.len() {
            if bytes[end..].starts_with(delimiter) {
                let full_end = end + delimiter.len();
                let prefix = String::from_utf8_lossy(&bytes[pos..content_start]).to_string();
                let suffix = String::from_utf8_lossy(delimiter).to_string();
                return Some(
                    TextRegion::new(TextRegionType::RawString, pos, full_end)
                        .with_prefix(prefix)
                        .with_suffix(suffix)
                        .with_content_range(content_start, end),
                );
            }
            end += 1;
        }

        None
    }

    /// Scan a C++ raw string: `R"delim(...)delim"`.
    ///
    /// C++ allows an optional encoding prefix (`u8R`, `LR`, `uR`, `UR`)
    /// and a delimiter of up to 16 characters between `R"` and `(`.
    fn scan_cpp_raw_string(&self, bytes: &[u8], pos: usize) -> Option<TextRegion> {
        const PREFIXES: [&[u8]; 5] = [b"u8R\"", b"LR\"", b"uR\"", b"UR\"", b"R\""];

        for prefix in PREFIXES {
            if !bytes[pos..].starts_with(prefix) {
                continue;
            }

            let mut delim_end = pos + prefix.len();
            let delim_start = delim_end;
            while delim_end < bytes.len()
                && bytes[delim_end] != b'('
                && delim_end - delim_start <= 16
                && !bytes[delim_end].is_ascii_whitespace()
                && bytes[delim_end] != b'\\'
                && bytes[delim_end] != b')'
            {
                delim_end += 1;
            }

            if delim_end >= bytes.len() || bytes[delim_end] != b'(' {
                return None;
            }

            let delim = &bytes[delim_start..delim_end];
            let content_start = delim_end + 1;
            let mut end = content_start;

            while end + delim.len() + 2 <= bytes.len() {
                if bytes[end] == b')'
                    && &bytes[end + 1..end + 1 + delim.len()] == delim
                    && bytes[end + 1 + delim.len()] == b'"'
                {
                    let full_end = end + delim.len() + 2;
                    let prefix_str =
                        String::from_utf8_lossy(&bytes[pos..content_start]).to_string();
                    let suffix = String::from_utf8_lossy(&bytes[end..full_end]).to_string();
                    return Some(
                        TextRegion::new(TextRegionType::RawString, pos, full_end)
                            .with_prefix(prefix_str)
                            .with_suffix(suffix)
                            .with_content_range(content_start, end),
                    );
                }
                end += 1;
            }

            return None;
        }

        None
    }

    /// Scan a raw string.
    ///
    /// Supported shapes:
    /// - Python: `r"..."`, `r"""..."""`, `rb"..."` and case variants.
    /// - Rust: `r"..."`, `r#"..."#`, `r##"..."##`, `br#...#`, `cr#...#`.
    /// - C#: `@"..."` with `""` as an escaped quote.
    fn scan_raw_string(&self, bytes: &[u8], pos: usize, prefix: &str) -> Option<TextRegion> {
        let prefix_bytes = prefix.as_bytes();
        let mut after_prefix = pos + prefix_bytes.len();

        let trailing_quotes = prefix_bytes
            .iter()
            .rev()
            .take_while(|b| **b == b'"' || **b == b'\'')
            .count();

        let (quote, quote_count, hash_count, content_start) = if trailing_quotes > 0 {
            let quote = *prefix_bytes.last()?;
            let hash_count = prefix_bytes.iter().filter(|b| **b == b'#').count();
            (quote, trailing_quotes, hash_count, pos + prefix_bytes.len())
        } else {
            // Python allows `r`/`R` followed by `b`/`B`.
            if matches!(prefix_bytes.last(), Some(b'r') | Some(b'R'))
                && matches!(bytes.get(after_prefix), Some(b'b') | Some(b'B'))
            {
                after_prefix += 1;
            }

            let mut hash_count = 0usize;
            while bytes.get(after_prefix) == Some(&b'#') {
                hash_count += 1;
                after_prefix += 1;
            }

            let quote = match bytes.get(after_prefix) {
                Some(b'"') => b'"',
                Some(b'\'') => b'\'',
                _ => return None,
            };

            let mut quote_count = 0usize;
            while bytes.get(after_prefix + quote_count) == Some(&quote) {
                quote_count += 1;
            }
            if quote_count == 0 {
                return None;
            }

            (quote, quote_count, hash_count, after_prefix + quote_count)
        };

        let mut end_delim = Vec::with_capacity(quote_count + hash_count);
        end_delim.extend(std::iter::repeat(quote).take(quote_count));
        end_delim.extend(std::iter::repeat(b'#').take(hash_count));

        let is_csharp_verbatim = matches!(prefix_bytes.first(), Some(b'@'))
            && matches!(prefix_bytes.last(), Some(b'"') | Some(b'\''));

        let mut end = content_start;
        while end + end_delim.len() <= bytes.len() {
            if bytes[end..].starts_with(&end_delim) {
                // In C# verbatim strings a doubled quote is an escaped quote,
                // not the end of the literal.
                if is_csharp_verbatim && end_delim.len() == 1 && bytes.get(end + 1) == Some(&quote)
                {
                    end += 2;
                    continue;
                }

                let content_end = end;
                let full_end = end + end_delim.len();
                let prefix_str = String::from_utf8_lossy(&bytes[pos..content_start]).to_string();
                let suffix = String::from_utf8_lossy(&end_delim).to_string();
                return Some(
                    TextRegion::new(TextRegionType::RawString, pos, full_end)
                        .with_prefix(prefix_str)
                        .with_suffix(suffix)
                        .with_content_range(content_start, content_end),
                );
            }
            end += 1;
        }

        None
    }

    /// Scan a multi-line string
    fn scan_multiline_string(&self, bytes: &[u8], pos: usize, delim: &str) -> Option<TextRegion> {
        self.scan_multiline_string_with_type(bytes, pos, delim, TextRegionType::MultiLineString)
    }

    /// Scan a multi-line string with specified region type
    fn scan_multiline_string_with_type(
        &self,
        bytes: &[u8],
        pos: usize,
        delim: &str,
        region_type: TextRegionType,
    ) -> Option<TextRegion> {
        let delim_len = delim.len();
        let mut end = pos + delim_len;

        // Skip the opening delimiter
        let content_start = end;

        // Find the closing delimiter
        while end + delim_len <= bytes.len() {
            if bytes[end..].starts_with(delim.as_bytes()) {
                let content_end = end;
                return Some(
                    TextRegion::new(region_type, pos, end + delim_len)
                        .with_prefix(delim)
                        .with_suffix(delim)
                        .with_content_range(content_start, content_end),
                );
            }
            end += 1;
        }

        None
    }

    /// Accept a region, or downgrade a doc-comment region when the
    /// corresponding extraction switch is disabled.
    ///
    /// This keeps the scanner's priority order intact while making the
    /// `doc_strings`, `comments` and `string_literals` switches independent:
    /// a Python triple-quoted string can fall back to a normal string when
    /// doc strings are disabled, and a `/**`/`///` comment can fall back to
    /// a block/line comment when only doc strings are disabled.
    fn accept_or_fallback(&self, mut region: TextRegion, content: &str) -> Option<TextRegion> {
        if self.should_extract(&region, content) {
            return Some(region);
        }

        if region.region_type != TextRegionType::DocComment {
            return None;
        }

        let prefix = region.prefix.as_str();
        if (prefix.starts_with("\"\"\"") || prefix.starts_with("'''"))
            && self.config.extract_strings
        {
            region.region_type = TextRegionType::MultiLineString;
            return self.should_extract(&region, content).then_some(region);
        }

        if self.config.extract_comments {
            if prefix.starts_with("/*") {
                region.region_type = TextRegionType::BlockComment;
                return self.should_extract(&region, content).then_some(region);
            }
            if prefix.starts_with("//") {
                region.region_type = TextRegionType::LineComment;
                return self.should_extract(&region, content).then_some(region);
            }
        }

        None
    }

    /// Prefix matching with a Batch-specific case-insensitive rule.
    ///
    /// Windows batch commands (`REM`) are case-insensitive, while all other
    /// configured prefixes remain case-sensitive.
    fn prefix_matches(&self, bytes: &[u8], pos: usize, prefix: &str) -> bool {
        let p = prefix.as_bytes();
        if pos + p.len() > bytes.len() {
            return false;
        }
        let actual = &bytes[pos..pos + p.len()];
        if self.language.name == "batch" {
            actual.eq_ignore_ascii_case(p)
        } else {
            actual == p
        }
    }

    /// Languages whose block comments may be nested.
    fn nested_block_comments(&self) -> bool {
        matches!(self.language.name, "rust" | "kotlin" | "swift" | "pgsql")
    }

    /// SQL-family languages use doubled single quotes as an escape.
    fn is_sql_family(&self) -> bool {
        matches!(self.language.name, "sql" | "mysql" | "pgsql")
    }

    /// Determine if a region should be extracted
    fn should_extract(&self, region: &TextRegion, content: &str) -> bool {
        if region.is_empty() {
            return false;
        }

        if !self.config.should_extract_type(region.region_type) {
            return false;
        }

        let text = match region.extract_content(content) {
            Some(t) => t,
            None => return false,
        };

        // Length thresholds are measured in characters (not bytes) so CJK text
        // is not truncated earlier than Latin text, and to match translation
        // APIs whose limits are defined in characters.
        (self.config.min_length..=self.config.max_length).contains(&text.chars().count())
    }

    /// Get the language configuration
    pub fn language(&self) -> &ScannerLanguageConfig {
        &self.language
    }

    /// Get the scanner configuration
    pub fn config(&self) -> &ScannerConfig {
        &self.config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_scanner(lang: &str) -> TextScanner {
        let config = ScannerConfig::new()
            .with_comments(true)
            .with_doc_strings(true);
        TextScanner::from_extension(lang, config).expect("Failed to create scanner")
    }

    #[test]
    fn test_scan_line_comment() {
        let scanner = create_test_scanner("js");
        let content = "// 这是注释\n";
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::LineComment);
        assert_eq!(regions[0].extract_content(content).unwrap(), "这是注释");
    }

    #[test]
    fn test_scan_block_comment() {
        let scanner = create_test_scanner("js");
        let content = "/* 这是块注释 */";
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::BlockComment);
        assert_eq!(regions[0].extract_content(content).unwrap(), "这是块注释");
    }

    #[test]
    fn test_scan_doc_comment() {
        let scanner = create_test_scanner("js");
        let content = "/** 这是文档注释 */";
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::DocComment);
    }

    #[test]
    fn test_scan_template_string() {
        let config = ScannerConfig::new()
            .with_comments(true)
            .with_doc_strings(true)
            .with_strings(true); // Template strings are now part of strings
        let scanner = TextScanner::from_extension("js", config).expect("Failed to create scanner");
        let content = r#"const msg = `你好 ${name}，欢迎！`;"#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::TemplateString);
        assert!(!regions[0].placeholders.is_empty());
    }

    #[test]
    fn test_scan_template_string_placeholder_positions() {
        let config = ScannerConfig::new().with_strings(true);
        let scanner = TextScanner::from_extension("js", config).expect("Failed to create scanner");

        // Test case 1: `${value}`
        let content1 = r#"`String ${value} here`"#;
        let regions1 = scanner.scan(content1);

        eprintln!("\n=== Test 1: {} ===", content1);
        eprintln!("Content length: {}", content1.len());
        assert_eq!(regions1.len(), 1);
        let region1 = &regions1[0];
        eprintln!(
            "Region: {}-{}, Content: {}-{}",
            region1.full_start, region1.full_end, region1.content_start, region1.content_end
        );
        eprintln!(
            "Extracted content: '{}'",
            region1.extract_content(content1).unwrap()
        );
        for (idx, ph) in region1.placeholders.iter().enumerate() {
            eprintln!(
                "Placeholder {}: '{}' at {}-{} (len={})",
                idx,
                ph.original,
                ph.start,
                ph.end,
                ph.len()
            );
        }

        // Test case 2: `${first} ${last}`
        let content2 = r#"`${first} ${last}`"#;
        let regions2 = scanner.scan(content2);

        eprintln!("\n=== Test 2: {} ===", content2);
        eprintln!("Content length: {}", content2.len());
        assert_eq!(regions2.len(), 1);
        let region2 = &regions2[0];
        eprintln!(
            "Region: {}-{}, Content: {}-{}",
            region2.full_start, region2.full_end, region2.content_start, region2.content_end
        );
        eprintln!(
            "Extracted content: '{}'",
            region2.extract_content(content2).unwrap()
        );
        for (idx, ph) in region2.placeholders.iter().enumerate() {
            eprintln!(
                "Placeholder {}: '{}' at {}-{} (len={})",
                idx,
                ph.original,
                ph.start,
                ph.end,
                ph.len()
            );
        }
    }

    #[test]
    fn test_scan_quoted_string() {
        let config = ScannerConfig::new().with_strings(true);
        let scanner = TextScanner::from_extension("js", config).expect("Failed to create scanner");
        let content = r#"const msg = "你好世界";"#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::DoubleQuotedString);
    }

    #[test]
    fn test_scan_python_multiline() {
        let config = ScannerConfig::new()
            .with_comments(true)
            .with_doc_strings(true)
            .with_strings(true);
        let scanner = TextScanner::from_extension("py", config).expect("Failed to create scanner");
        let content = "\"\"\"\n这是多行字符串\n第二行\n\"\"\"";
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::DocComment);
    }

    #[test]
    fn test_scan_without_language_filtering() {
        // The scanner emits every matching region regardless of language;
        // language suitability is decided later by the Filter layer.
        let scanner = create_test_scanner("js");
        let content = r#"// This is English comment
const msg = "Hello World";"#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::LineComment);
        assert_eq!(
            regions[0].extract_content(content).expect("content range"),
            "This is English comment"
        );
    }

    #[test]
    fn test_nested_template_string() {
        let config = ScannerConfig::new()
            .with_comments(true)
            .with_doc_strings(true)
            .with_strings(true); // Template strings are now part of strings
        let scanner = TextScanner::from_extension("js", config).expect("Failed to create scanner");
        let content = r#"const msg = `外层 ${`内层 ${value}`} 结束`;"#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::TemplateString);
    }

    #[test]
    fn test_scan_length_counts_chars_not_bytes() {
        // Length limits are measured in characters, not bytes: a 9-char CJK
        // comment (27 bytes) passes a max_length of 10.
        let config = ScannerConfig::new()
            .with_comments(true)
            .with_min_length(1)
            .with_max_length(10);
        let scanner = TextScanner::from_extension("js", config).expect("Failed to create scanner");

        let within_limit = "// 这是十个字符的注释";
        assert_eq!(scanner.scan(within_limit).len(), 1);

        let over_limit = "// 这是十一字符长度的注释哦"; // 12 chars
        assert_eq!(scanner.scan(over_limit).len(), 0);
    }

    fn scanner_with_strings(lang: &str) -> TextScanner {
        let config = ScannerConfig::new()
            .with_comments(true)
            .with_doc_strings(true)
            .with_strings(true);
        TextScanner::from_extension(lang, config).expect("scanner")
    }

    #[test]
    fn test_python_triple_quote_falls_back_to_string() {
        let config = ScannerConfig::new()
            .with_comments(true)
            .with_doc_strings(false)
            .with_strings(true);
        let scanner = TextScanner::from_extension("py", config).expect("scanner");
        let content = r#""""中文文档""""#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::MultiLineString);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "中文文档"
        );
    }

    #[test]
    fn test_python_raw_triple_quote_uses_three_quote_delimiter() {
        let scanner = scanner_with_strings("py");
        let content = r#"r"""中文内容""""#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::RawString);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "中文内容"
        );
    }

    #[test]
    fn test_rust_raw_string_with_two_hashes() {
        let scanner = scanner_with_strings("rs");
        let content = r###"r##"中文 "引号" 内容"##"###;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::RawString);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "中文 \"引号\" 内容"
        );
    }

    #[test]
    fn test_rust_inner_doc_comment_is_doc_type() {
        let scanner = scanner_with_strings("rs");
        let content = "//! 中文模块文档\n";
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::DocComment);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "中文模块文档"
        );
    }

    #[test]
    fn test_csharp_verbatim_doubled_quote() {
        let scanner = scanner_with_strings("cs");
        let content = r#"@"a""b 中文""#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::RawString);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "a\"\"b 中文"
        );
    }

    #[test]
    fn test_sql_doubled_quote_escape() {
        let scanner = scanner_with_strings("sql");
        let content = r#"'It''s 中文'"#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "It''s 中文"
        );
    }

    #[test]
    fn test_rust_nested_block_comment() {
        let scanner = scanner_with_strings("rs");
        let content = r#"/* 外层 /* 内层 */ 结束 */"#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::BlockComment);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "外层 /* 内层 */ 结束"
        );
    }

    #[test]
    fn test_cpp_raw_string_with_delimiter() {
        let scanner = scanner_with_strings("cpp");
        let content = r#"R"sql(中文内容)sql""#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::RawString);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "中文内容"
        );
    }

    #[test]
    fn test_java_text_block() {
        let scanner = scanner_with_strings("java");
        let content = r#""""中文文本块""""#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::MultiLineString);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "中文文本块"
        );
    }

    #[test]
    fn test_batch_rem_is_case_insensitive() {
        let scanner = scanner_with_strings("bat");
        let content = "rem 中文注释\n";
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::LineComment);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "中文注释"
        );
    }

    #[test]
    fn test_mysql_hash_comment() {
        let scanner = scanner_with_strings("mysql");
        let content = "# 中文注释\n";
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::LineComment);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "中文注释"
        );
    }

    #[test]
    fn test_pgsql_dollar_quoted_string() {
        let scanner = scanner_with_strings("pgsql");
        let content = "$tag$中文内容$tag$";
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::RawString);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "中文内容"
        );
    }

    #[test]
    fn test_pgsql_nested_block_comment() {
        let scanner = scanner_with_strings("pgsql");
        let content = r#"/* 外层 /* 内层 */ 结束 */"#;
        let regions = scanner.scan(content);

        assert_eq!(regions.len(), 1);
        assert_eq!(regions[0].region_type, TextRegionType::BlockComment);
        assert_eq!(
            regions[0].extract_content(content).expect("content"),
            "外层 /* 内层 */ 结束"
        );
    }
}
