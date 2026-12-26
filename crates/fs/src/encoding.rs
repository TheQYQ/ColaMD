//! Encoding detection and conversion.
//!
//! Mirrors the Electron app's `filesystem/encoding.ts`: BOM check first,
//! then chardetng heuristic, with UTF-8 fallback.

use chardetng::EncodingDetector;
use encoding_rs::{Encoding, UTF_8};

/// Result of encoding detection.
pub struct DetectedEncoding {
    /// The detected encoding.
    pub encoding: &'static Encoding,
    /// Whether a BOM was present.
    pub had_bom: bool,
    /// The decoded text (BOM stripped).
    pub text: String,
}

/// Detects the encoding of raw bytes and decodes to a `String`.
///
/// Detection order (matching the Electron app):
/// 1. BOM check (UTF-8, UTF-16 LE, UTF-16 BE)
/// 2. chardetng heuristic
/// 3. UTF-8 fallback
pub fn decode_file(bytes: &[u8]) -> DetectedEncoding {
    // 1. BOM check.
    if let Some((encoding, bom_len)) = detect_bom(bytes) {
        let (text, _, _) = encoding.decode(&bytes[bom_len..]);
        return DetectedEncoding {
            encoding,
            had_bom: true,
            text: text.into_owned(),
        };
    }

    // 2. chardetng heuristic.
    let mut detector = EncodingDetector::new();
    detector.feed(bytes, true);
    let encoding = detector.guess(None, true);

    // 3. Decode with detected encoding (or UTF-8 fallback).
    let (text, _, _) = encoding.decode(bytes);
    DetectedEncoding {
        encoding,
        had_bom: false,
        text: text.into_owned(),
    }
}

/// Whether `encoding` cannot represent every character of `text`.
///
/// `encoding_rs` silently writes unmappable characters as `&#NNNN;` numeric
/// references; callers check this first so a save never changes the text's
/// meaning behind the user's back.
pub fn unencodable(text: &str, encoding: &'static Encoding) -> bool {
    if encoding == UTF_8 || encoding == encoding_rs::UTF_16LE || encoding == encoding_rs::UTF_16BE {
        return false;
    }
    encoding.encode(text).2
}

/// Encodes text back to bytes, optionally adding a BOM.
pub fn encode_text(text: &str, encoding: &'static Encoding, add_bom: bool) -> Vec<u8> {
    if encoding == encoding_rs::UTF_16LE || encoding == encoding_rs::UTF_16BE {
        let mut result =
            Vec::with_capacity(text.len().saturating_mul(2) + if add_bom { 2 } else { 0 });
        if add_bom {
            result.extend_from_slice(encoding_bom(encoding));
        }
        let little = encoding == encoding_rs::UTF_16LE;
        for unit in text.encode_utf16() {
            let bytes = if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            };
            result.extend_from_slice(&bytes);
        }
        return result;
    }
    let (encoded, _, _) = encoding.encode(text);
    if add_bom {
        let mut result = encoding_bom(encoding).to_vec();
        result.extend_from_slice(&encoded);
        result
    } else {
        encoded.into_owned()
    }
}

fn detect_bom(bytes: &[u8]) -> Option<(&'static Encoding, usize)> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        Some((UTF_8, 3))
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        Some((encoding_rs::UTF_16LE, 2))
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        Some((encoding_rs::UTF_16BE, 2))
    } else {
        None
    }
}

fn encoding_bom(encoding: &'static Encoding) -> &'static [u8] {
    if encoding == UTF_8 {
        &[0xEF, 0xBB, 0xBF]
    } else if encoding == encoding_rs::UTF_16LE {
        &[0xFF, 0xFE]
    } else if encoding == encoding_rs::UTF_16BE {
        &[0xFE, 0xFF]
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_utf8_no_bom() {
        let bytes = "Hello, world!".as_bytes();
        let result = decode_file(bytes);
        assert!(!result.had_bom);
        assert_eq!(result.text, "Hello, world!");
    }

    #[test]
    fn decode_utf8_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice("Hello".as_bytes());
        let result = decode_file(&bytes);
        assert!(result.had_bom);
        assert_eq!(result.text, "Hello");
    }

    #[test]
    fn decode_utf16le_bom() {
        let bytes = [0xFF, 0xFE, b'H', 0x00, b'i', 0x00];
        let result = decode_file(&bytes);
        assert!(result.had_bom);
        assert_eq!(result.text, "Hi");
    }

    #[test]
    fn encode_utf8_roundtrip() {
        let text = "Hello, 世界!";
        let bytes = encode_text(text, UTF_8, false);
        let result = decode_file(&bytes);
        assert_eq!(result.text, text);
    }

    #[test]
    fn encode_utf8_bom_roundtrip() {
        let text = "Hello";
        let bytes = encode_text(text, UTF_8, true);
        assert!(bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let result = decode_file(&bytes);
        assert!(result.had_bom);
        assert_eq!(result.text, text);
    }

    #[test]
    fn encode_utf16le_bom_roundtrip() {
        let text = "Hello, 世界 🚀\r\n";
        let bytes = encode_text(text, encoding_rs::UTF_16LE, true);
        assert!(bytes.starts_with(&[0xFF, 0xFE]));
        let result = decode_file(&bytes);
        assert_eq!(result.encoding, encoding_rs::UTF_16LE);
        assert!(result.had_bom);
        assert_eq!(result.text, text);
    }

    #[test]
    fn encode_utf16be_bom_roundtrip() {
        let text = "Hello, 世界 🚀\r\n";
        let bytes = encode_text(text, encoding_rs::UTF_16BE, true);
        assert!(bytes.starts_with(&[0xFE, 0xFF]));
        let result = decode_file(&bytes);
        assert_eq!(result.encoding, encoding_rs::UTF_16BE);
        assert!(result.had_bom);
        assert_eq!(result.text, text);
    }

    #[test]
    fn unmappable_characters_are_detected_before_encoding() {
        assert!(!unencodable("hello 世界", UTF_8));
        assert!(!unencodable("🚀 世界", encoding_rs::UTF_16LE));
        assert!(!unencodable("中文", encoding_rs::GBK));
        assert!(unencodable("🚀", encoding_rs::GBK));
    }

    #[test]
    fn encode_utf16le_no_bom_roundtrip() {
        let text = "Hi 世界";
        let bytes = encode_text(text, encoding_rs::UTF_16LE, false);
        assert_eq!(bytes, [b'H', 0, b'i', 0, b' ', 0, 0x16, 0x4E, 0x4C, 0x75]);
        let (decoded, _) = encoding_rs::UTF_16LE.decode_without_bom_handling(&bytes);
        assert_eq!(decoded, text);
    }
}
