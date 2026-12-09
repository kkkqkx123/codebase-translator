//! Supported-format capability checks.
//!
//! Helps surface mismatches between user `include` globs and the file formats
//! the parser can actually handle, so that an unsupported pattern such as
//! `**/*.dart` does not fail silently at runtime.

use std::borrow::Borrow;
use std::collections::HashSet;
use std::hash::Hash;

/// Extract the file extension targeted by a glob pattern, if any.
///
/// Only the final path segment is inspected. Patterns describing directories
/// (e.g. `vendor/**`) or wildcard-only suffixes return `None`.
pub fn extract_extension_from_pattern(pattern: &str) -> Option<String> {
    let tail = pattern.rsplit('/').next().unwrap_or(pattern);
    let dot = tail.rfind('.')?;
    let ext = &tail[dot + 1..];
    if ext.is_empty() || ext.contains('*') || ext.contains('?') || ext.contains('/') {
        return None;
    }
    Some(ext.to_ascii_lowercase())
}

/// Return `(pattern, extension)` pairs whose extension is not supported.
///
/// `supported` is expected to be the set returned by
/// [`ScannerLanguageConfig::all_extensions`](crate::parser::scanner::ScannerLanguageConfig::all_extensions).
pub fn unsupported_include_extensions<S>(
    patterns: &[String],
    supported: &HashSet<S>,
) -> Vec<(String, String)>
where
    S: Borrow<str> + Hash + Eq,
{
    let mut result = Vec::new();
    for pattern in patterns {
        if let Some(ext) = extract_extension_from_pattern(pattern) {
            if !supported.contains(ext.as_str()) {
                result.push((pattern.clone(), ext));
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_extensions() {
        assert_eq!(
            extract_extension_from_pattern("**/*.dart"),
            Some("dart".to_string())
        );
        assert_eq!(
            extract_extension_from_pattern("src/**/*.md"),
            Some("md".to_string())
        );
        assert_eq!(extract_extension_from_pattern("vendor/**"), None);
        assert_eq!(extract_extension_from_pattern("**/*"), None);
        assert_eq!(extract_extension_from_pattern("Makefile"), None);
    }

    #[test]
    fn detects_unsupported_extensions() {
        let supported: HashSet<&str> = ["rs", "md", "json"].into_iter().collect();
        let patterns = vec![
            "**/*.rs".to_string(),
            "**/*.dart".to_string(),
            "**/*.clj".to_string(),
            "**/*.md".to_string(),
            "vendor/**".to_string(),
        ];
        let result = unsupported_include_extensions(&patterns, &supported);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].1, "dart");
        assert_eq!(result[1].1, "clj");
    }
}
