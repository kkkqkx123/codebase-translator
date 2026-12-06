//! Pure-code comment detection
//!
//! Detects comments whose content is entirely code (no natural-language
//! phrases), so they can be skipped instead of being sent to translation.
//!
//! Design principle: **never misclassify a translatable comment as code**
//! (a missed code-only comment merely wastes one API call, while a wrongly
//! skipped comment silently loses documentation). Therefore a line only
//! counts as "code" when it matches strong code structures AND contains no
//! natural-language phrase (two letter words separated by a space) AND no
//! CJK characters (CJK text has no reliable word boundaries, so any CJK
//! content is always preserved).

use once_cell::sync::Lazy;
use regex::Regex;

/// Natural-language phrase: two letter-only words separated by a single
/// space ("fix this", "use here"). Code lines like "foo(bar); baz.qux()"
/// never contain such a pair — their space-separated words are always glued
/// to code symbols (parens, semicolons, dots).
static NATURAL_PHRASE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[a-zA-Z]+ [a-zA-Z]+").expect("Invalid natural phrase regex"));

fn is_cjk_char(c: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&c)
        || ('\u{3400}'..='\u{4DBF}').contains(&c)
        || ('\u{3040}'..='\u{30FF}').contains(&c)
        || ('\u{AC00}'..='\u{D7AF}').contains(&c)
}

/// Detector for comments that consist purely of code
pub struct PureCodeCommentDetector;

impl PureCodeCommentDetector {
    /// Check if a cleaned comment contains no translatable content
    ///
    /// # Arguments
    /// * `text` - comment content with markers removed
    /// * `is_doc` - whether this is a documentation comment (///, /**, """)
    pub fn is_pure_code(text: &str, is_doc: bool) -> bool {
        if is_doc {
            Self::is_pure_code_doc(text)
        } else {
            Self::is_pure_code_plain(text)
        }
    }

    /// Plain comments (// and /* */): every non-empty line must be a code line
    fn is_pure_code_plain(text: &str) -> bool {
        let lines: Vec<&str> = text
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();

        if lines.is_empty() {
            return false;
        }

        lines.iter().all(|l| Self::is_code_line(l))
    }

    /// Doc comments: strip Markdown fenced blocks (``` / ~~~) first; the
    /// comment is "pure code" only when fences exist and everything outside
    /// them has no letters (i.e. there is no prose to translate).
    fn is_pure_code_doc(text: &str) -> bool {
        let (has_fence, outside) = Self::strip_fenced_blocks(text);

        if !has_fence {
            return false;
        }

        let lines: Vec<&str> = outside
            .lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect();

        // Fenced code with no prose outside: nothing translatable
        lines.iter().all(|l| !Self::has_letters(l))
    }

    /// Remove fenced code blocks from text; returns whether any fence existed
    fn strip_fenced_blocks(text: &str) -> (bool, String) {
        let mut outside = String::new();
        let mut has_fence = false;
        let mut in_fence = false;
        // Fence delimiter of the current block (``` or ~~~, possibly indented)
        let mut fence_delim = String::new();

        for line in text.lines() {
            let trimmed = line.trim();
            if !in_fence {
                if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
                    has_fence = true;
                    in_fence = true;
                    fence_delim = trimmed[..3].to_string();
                } else {
                    outside.push_str(line);
                    outside.push('\n');
                }
            } else if trimmed.starts_with(&fence_delim) {
                in_fence = false;
            }
        }

        (has_fence, outside)
    }

    /// A line is "code" when it has strong code structures, no natural-
    /// language phrase, and no CJK characters.
    fn is_code_line(line: &str) -> bool {
        if line.chars().any(is_cjk_char) || NATURAL_PHRASE_RE.is_match(line) {
            return false;
        }
        Self::has_code_structure(line)
    }

    fn has_letters(line: &str) -> bool {
        line.chars().any(char::is_alphabetic)
    }

    /// Strong code-structure signals (symbols-only constructs)
    fn has_code_structure(line: &str) -> bool {
        let t = line.trim();
        t.contains('(') && t.contains(')')
            || t.contains("::")
            || t.contains("->")
            || t.contains("=>")
            || t.contains('[') && t.contains(']')
            || t.ends_with(';')
            || t.ends_with('{')
            || t.ends_with('}')
            || t.starts_with('#')
            || t.contains('=')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_code_only_line_comment_is_pure_code() {
        assert!(PureCodeCommentDetector::is_pure_code("items[0]", false));
        assert!(PureCodeCommentDetector::is_pure_code(
            "foo(bar); baz.qux()",
            false
        ));
        assert!(PureCodeCommentDetector::is_pure_code(
            "a.b.c::d -> e",
            false
        ));
        assert!(PureCodeCommentDetector::is_pure_code("x = 1;", false));
    }

    #[test]
    fn test_comment_with_letters_is_preserved() {
        // Contains natural-language phrases or CJK: must never be treated
        // as code
        assert!(!PureCodeCommentDetector::is_pure_code(
            "使用 items[0] 获取第一项",
            false
        ));
        assert!(!PureCodeCommentDetector::is_pure_code(
            "use items[0] here",
            false
        ));
        assert!(!PureCodeCommentDetector::is_pure_code(
            "TODO: fix this",
            false
        ));
        assert!(!PureCodeCommentDetector::is_pure_code("初始化配置", false));
    }

    #[test]
    fn test_doc_with_prose_and_fence_is_preserved() {
        let text = "示例代码\n```\nlet x = 1;\n```\n";
        assert!(!PureCodeCommentDetector::is_pure_code(text, true));
    }

    #[test]
    fn test_doc_fenced_code_only_is_pure_code() {
        let text = "```\nlet x = 1;\nfoo.bar();\n```\n";
        assert!(PureCodeCommentDetector::is_pure_code(text, true));
    }

    #[test]
    fn test_doc_without_fence_is_preserved() {
        // No fence: never treat as pure code (could be prose)
        assert!(!PureCodeCommentDetector::is_pure_code("foo(bar);", true));
    }
}
