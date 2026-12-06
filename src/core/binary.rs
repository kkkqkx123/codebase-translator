//! Binary file detection helpers
//!
//! Lightweight content-based sniffing used as a safety net before parsing.
//! Files that carry a known binary signature or contain NUL bytes are almost
//! certainly not translatable text, so the workflow can skip them before
//! spending memory and CPU on encoding detection and scanning.

/// Common binary file signatures (magic numbers) matched at offset 0.
const MAGIC_SIGNATURES: &[&[u8]] = &[
    b"\x89PNG\r\n\x1a\n",   // PNG
    b"\xff\xd8\xff",        // JPEG
    b"GIF87a",              // GIF
    b"GIF89a",              // GIF
    b"%PDF-",               // PDF
    b"PK\x03\x04",          // ZIP (docx/xlsx/jar/apk included)
    b"PK\x05\x06",          // empty ZIP
    b"PK\x07\x08",          // spanned ZIP
    b"\x1f\x8b",            // GZIP
    b"BZh",                 // BZIP2
    b"\xfd7zXZ\x00",        // XZ
    b"7z\xbc\xaf\x27\x1c",  // 7-Zip
    b"Rar!\x1a\x07",        // RAR
    b"\x7fELF",             // ELF executable / shared object
    b"MZ",                  // PE executable (exe/dll)
    b"\xfe\xed\xfa\xce",    // Mach-O 32-bit
    b"\xfe\xed\xfa\xcf",    // Mach-O 64-bit
    b"\xcf\xfa\xed\xfe",    // Mach-O 64-bit (little endian)
    b"\xca\xfe\xba\xbe",    // Java class file
    b"SQLite format 3\x00", // SQLite database
    b"wOFF",                // WOFF font
    b"wOF2",                // WOFF2 font
    b"OTTO",                // OTF font
    b"\x00\x00\x01\x00",    // ICO
    b"ID3",                 // MP3
    b"fLaC",                // FLAC
    b"OggS",                // OGG
    b"R\xcc\xcc\xcc",       // (reserved) non-text leading control bytes
    b"\xd0\xcf\x11\xe0",    // MS Compound File (doc/xls/ppt legacy)
];

/// Number of leading bytes scanned for NUL bytes.
const NUL_SCAN_WINDOW: usize = 8192;

/// Returns true when the content looks like a binary file.
///
/// Detection strategy (cheap, high-recall heuristics):
/// 1. Known magic number at offset 0 (or at offset 4 for ISO-BMFF
///    containers such as MP4/MOV, whose `ftyp` box sits after the size field).
/// 2. A NUL byte within the first [`NUL_SCAN_WINDOW`] bytes — valid UTF-8
///    text never contains NUL, and UTF-16 text files are not supported
///    inputs anyway.
pub fn is_likely_binary(content: &[u8]) -> bool {
    if content.is_empty() {
        return false;
    }

    if MAGIC_SIGNATURES.iter().any(|sig| content.starts_with(sig)) {
        return true;
    }

    // ISO-BMFF containers (MP4, MOV, M4A): "ftyp" brand at offset 4.
    if content.len() >= 8 && &content[4..8] == b"ftyp" {
        return true;
    }

    let window_len = content.len().min(NUL_SCAN_WINDOW);
    content[..window_len].contains(&0u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_plain_text_is_not_binary() {
        assert!(!is_likely_binary(b"Hello, world!"));
        let chinese = "这是一个中文注释文件\nfn main() {}\n";
        assert!(!is_likely_binary(chinese.as_bytes()));
    }

    #[test]
    fn test_empty_content_is_not_binary() {
        assert!(!is_likely_binary(b""));
    }

    #[test]
    fn test_known_magic_numbers() {
        assert!(is_likely_binary(b"\x89PNG\r\n\x1a\n..."));
        assert!(is_likely_binary(b"\xff\xd8\xff\xe0rest"));
        assert!(is_likely_binary(b"%PDF-1.7 ..."));
        assert!(is_likely_binary(b"PK\x03\x04..."));
        assert!(is_likely_binary(b"\x1f\x8b\x08\x00..."));
        assert!(is_likely_binary(b"\x7fELF..."));
        assert!(is_likely_binary(b"MZ\x90\x00\x03..."));
        assert!(is_likely_binary(b"\xca\xfe\xba\xbe..."));
        assert!(is_likely_binary(b"SQLite format 3\x00"));
    }

    #[test]
    fn test_iso_bmff_ftyp() {
        // MP4: 4-byte size then "ftyp" brand.
        assert!(is_likely_binary(b"\x00\x00\x00\x18ftypmp42..."));
        assert!(is_likely_binary(b"\x00\x00\x00\x20ftypisom..."));
    }

    #[test]
    fn test_nul_byte_detection() {
        assert!(is_likely_binary(b"some text\x00with nul"));
        // NUL beyond the scan window is ignored.
        let mut late_nul = vec![b'a'; NUL_SCAN_WINDOW + 16];
        late_nul[NUL_SCAN_WINDOW + 8] = 0;
        assert!(!is_likely_binary(&late_nul));
    }

    #[test]
    fn test_utf16_content_is_detected_as_binary() {
        // UTF-16LE "Hi" contains NUL bytes and is not a supported input.
        assert!(is_likely_binary(b"H\x00i\x00"));
    }

    #[test]
    fn test_text_with_binary_prefix_crossing() {
        // A text file that merely contains the word "MZ" inside is not binary;
        // only the leading bytes matter.
        assert!(!is_likely_binary(b"note about MZ files\n"));
        assert!(!is_likely_binary(b"PKzip is a tool mentioned in docs\n"));
    }
}
