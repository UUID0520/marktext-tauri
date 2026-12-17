use encoding_rs::Encoding as RsEncoding;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileEncoding {
    pub encoding: String,
    #[serde(default)]
    pub is_bom: bool,
}

impl Default for FileEncoding {
    fn default() -> Self {
        Self {
            encoding: "utf8".to_string(),
            is_bom: false,
        }
    }
}

pub fn encoding_display_name(enc: &FileEncoding) -> String {
    let base = match enc.encoding.as_str() {
        "utf8" => "UTF-8",
        "utf16be" => "UTF-16 BE",
        "utf16le" => "UTF-16 LE",
        "utf32be" => "UTF-32 BE",
        "utf32le" => "UTF-32 LE",
        "ascii" => "Western (ISO 8859-1)",
        "latin3" => "Western (ISO 8859-3)",
        "iso885915" => "Western (ISO 8859-15)",
        "cp1252" => "Western (Windows 1252)",
        "arabic" => "Arabic (ISO 8859-6)",
        "cp1256" => "Arabic (Windows 1256)",
        "latin4" => "Baltic (ISO 8859-4)",
        "cp1257" => "Baltic (Windows 1257)",
        "iso88592" => "Central European (ISO 8859-2)",
        "windows1250" => "Central European (Windows 1250)",
        "cp866" => "Cyrillic (CP 866)",
        "iso88595" => "Cyrillic (ISO 8859-5)",
        "koi8r" => "Cyrillic (KOI8-R)",
        "koi8u" => "Cyrillic (KOI8-U)",
        "cp1251" => "Cyrillic (Windows 1251)",
        "iso885913" => "Estonian (ISO 8859-13)",
        "greek" => "Greek (ISO 8859-7)",
        "cp1253" => "Greek (Windows 1253)",
        "hebrew" => "Hebrew (ISO 8859-8)",
        "cp1255" => "Hebrew (Windows 1255)",
        "latin5" => "Turkish (ISO 8859-9)",
        "cp1254" => "Turkish (Windows 1254)",
        "gb2312" => "Simplified Chinese (GB2312)",
        "gb18030" => "Simplified Chinese (GB18030)",
        "gbk" => "Simplified Chinese (GBK)",
        "big5" => "Traditional Chinese (Big5)",
        "big5hkscs" => "Traditional Chinese (Big5-HKSCS)",
        "shiftjis" => "Japanese (Shift JIS)",
        "eucjp" => "Japanese (EUC-JP)",
        "euckr" => "Korean (EUC-KR)",
        "latin6" => "Nordic (ISO 8859-10)",
        other => other,
    };
    if enc.is_bom {
        format!("{base} with BOM")
    } else {
        base.to_string()
    }
}

fn map_rs_encoding_to_marktext(enc: &'static RsEncoding) -> &'static str {
    match enc.name() {
        "UTF-8" => "utf8",
        "UTF-16BE" => "utf16be",
        "UTF-16LE" => "utf16le",
        "GBK" => "gbk",
        "gb18030" => "gb18030",
        "Big5" => "big5",
        "Shift_JIS" => "shiftjis",
        "EUC-JP" => "eucjp",
        "EUC-KR" => "euckr",
        "windows-1252" => "cp1252",
        "windows-1251" => "cp1251",
        "windows-1250" => "windows1250",
        "windows-1253" => "cp1253",
        "windows-1254" => "cp1254",
        "windows-1255" => "cp1255",
        "windows-1256" => "cp1256",
        "windows-1257" => "cp1257",
        "IBM866" => "cp866",
        "KOI8-R" => "koi8r",
        "KOI8-U" => "koi8u",
        "ISO-8859-2" => "iso88592",
        "ISO-8859-3" => "latin3",
        "ISO-8859-4" => "latin4",
        "ISO-8859-5" => "iso88595",
        "ISO-8859-6" => "arabic",
        "ISO-8859-7" => "greek",
        "ISO-8859-8" | "ISO-8859-8-I" => "hebrew",
        "ISO-8859-10" => "latin6",
        "ISO-8859-13" => "iso885913",
        "ISO-8859-15" => "iso885915",
        _ => "cp1252",
    }
}

fn marktext_to_rs_encoding(name: &str) -> Option<&'static RsEncoding> {
    let rs = match name.to_lowercase().replace(['-', '_'], "").as_str() {
        "utf8" | "unicode" => encoding_rs::UTF_8,
        "utf16be" => encoding_rs::UTF_16BE,
        "utf16le" => encoding_rs::UTF_16LE,
        "ascii" | "iso88591" => encoding_rs::WINDOWS_1252,
        "latin3" | "iso88593" => encoding_rs::ISO_8859_3,
        "iso885915" | "latin9" => encoding_rs::ISO_8859_15,
        "cp1252" | "windows1252" => encoding_rs::WINDOWS_1252,
        "arabic" | "iso88596" => encoding_rs::ISO_8859_6,
        "cp1256" | "windows1256" => encoding_rs::WINDOWS_1256,
        "latin4" | "iso88594" => encoding_rs::ISO_8859_4,
        "cp1257" | "windows1257" => encoding_rs::WINDOWS_1257,
        "iso88592" | "latin2" => encoding_rs::ISO_8859_2,
        "windows1250" | "cp1250" => encoding_rs::WINDOWS_1250,
        "cp866" | "ibm866" => encoding_rs::IBM866,
        "iso88595" => encoding_rs::ISO_8859_5,
        "koi8r" => encoding_rs::KOI8_R,
        "koi8u" => encoding_rs::KOI8_U,
        "cp1251" | "windows1251" => encoding_rs::WINDOWS_1251,
        "iso885913" => encoding_rs::ISO_8859_13,
        "greek" | "iso88597" => encoding_rs::ISO_8859_7,
        "cp1253" | "windows1253" => encoding_rs::WINDOWS_1253,
        "hebrew" | "iso88598" => encoding_rs::ISO_8859_8,
        "cp1255" | "windows1255" => encoding_rs::WINDOWS_1255,
        "latin5" | "cp1254" | "windows1254" => encoding_rs::WINDOWS_1254,
        "gb2312" | "gbk" => encoding_rs::GBK,
        "gb18030" => encoding_rs::GB18030,
        "big5" | "big5hkscs" => encoding_rs::BIG5,
        "shiftjis" | "sjs" => encoding_rs::SHIFT_JIS,
        "eucjp" => encoding_rs::EUC_JP,
        "euckr" => encoding_rs::EUC_KR,
        "latin6" | "iso885910" => encoding_rs::ISO_8859_10,
        _ => return None,
    };
    Some(rs)
}

pub fn is_supported_encoding(name: &str) -> bool {
    let norm = name.to_lowercase().replace(['-', '_'], "");
    matches!(norm.as_str(), "utf32be" | "utf32le") || marktext_to_rs_encoding(name).is_some()
}

pub fn guess_encoding(bytes: &[u8], auto_guess: bool) -> FileEncoding {
    if bytes.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        return FileEncoding {
            encoding: "utf32be".to_string(),
            is_bom: true,
        };
    }
    if bytes.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        return FileEncoding {
            encoding: "utf32le".to_string(),
            is_bom: true,
        };
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return FileEncoding {
            encoding: "utf8".to_string(),
            is_bom: true,
        };
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return FileEncoding {
            encoding: "utf16be".to_string(),
            is_bom: true,
        };
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return FileEncoding {
            encoding: "utf16le".to_string(),
            is_bom: true,
        };
    }

    if !auto_guess {
        return FileEncoding::default();
    }

    if !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok() {
        return FileEncoding::default();
    }

    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    let guessed = detector.guess(None, true);
    FileEncoding {
        encoding: map_rs_encoding_to_marktext(guessed).to_string(),
        is_bom: false,
    }
}

pub fn decode_bytes(bytes: &[u8], enc: &FileEncoding) -> Result<String, String> {
    let norm = enc.encoding.to_lowercase().replace(['-', '_'], "");
    if norm == "utf32be" || norm == "utf32le" {
        let le = norm == "utf32le";
        let payload = if enc.is_bom && bytes.len() >= 4 {
            &bytes[4..]
        } else {
            bytes
        };
        let mut out = String::new();
        for chunk in payload.chunks(4) {
            if chunk.len() < 4 {
                out.push('\u{FFFD}');
                continue;
            }
            let cp = if le {
                u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
            } else {
                u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]])
            };
            out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
        }
        return Ok(out);
    }

    let Some(rs_enc) = marktext_to_rs_encoding(&enc.encoding) else {
        return Err(format!("\"{}\" encoding is not supported.", enc.encoding));
    };

    let payload = if enc.is_bom {
        match norm.as_str() {
            "utf8" | "unicode" => bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes),
            "utf16le" => bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes),
            "utf16be" => bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes),
            _ => bytes,
        }
    } else {
        bytes
    };

    let (decoded, _) = rs_enc.decode_without_bom_handling(payload);
    Ok(decoded.into_owned())
}

fn encode_utf16(content: &str, le: bool, add_bom: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() * 2 + if add_bom { 2 } else { 0 });
    if add_bom {
        out.extend_from_slice(if le { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] });
    }
    for unit in content.encode_utf16() {
        let bytes = if le { unit.to_le_bytes() } else { unit.to_be_bytes() };
        out.extend_from_slice(&bytes);
    }
    out
}

fn encode_utf32(content: &str, le: bool, add_bom: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() * 4 + if add_bom { 4 } else { 0 });
    if add_bom {
        out.extend_from_slice(if le {
            &[0xFF, 0xFE, 0x00, 0x00]
        } else {
            &[0x00, 0x00, 0xFE, 0xFF]
        });
    }
    for ch in content.chars() {
        let cp = ch as u32;
        let bytes = if le { cp.to_le_bytes() } else { cp.to_be_bytes() };
        out.extend_from_slice(&bytes);
    }
    out
}

fn unrepresentable_sample(content: &str, rs_enc: &'static RsEncoding) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut sample = Vec::new();
    let mut buf = [0u8; 4];
    for ch in content.chars() {
        if !seen.insert(ch) {
            continue;
        }
        let s = ch.encode_utf8(&mut buf);
        let (_, _, had_errors) = rs_enc.encode(s);
        if had_errors {
            sample.push(format!("{:?}", ch.to_string()));
            if sample.len() >= 8 {
                break;
            }
        }
    }
    sample
}

pub fn encode_string(content: &str, enc: &FileEncoding) -> Result<Vec<u8>, String> {
    let norm = enc.encoding.to_lowercase().replace(['-', '_'], "");
    if norm == "utf16le" {
        return Ok(encode_utf16(content, true, enc.is_bom));
    }
    if norm == "utf16be" {
        return Ok(encode_utf16(content, false, enc.is_bom));
    }
    if norm == "utf32le" {
        return Ok(encode_utf32(content, true, enc.is_bom));
    }
    if norm == "utf32be" {
        return Ok(encode_utf32(content, false, enc.is_bom));
    }

    let Some(rs_enc) = marktext_to_rs_encoding(&enc.encoding) else {
        return Err(format!("\"{}\" encoding is not supported.", enc.encoding));
    };

    let (encoded, _, had_errors) = rs_enc.encode(content);
    if had_errors {
        let sample = unrepresentable_sample(content, rs_enc);
        let examples = if sample.is_empty() {
            String::new()
        } else {
            format!(" ({})", sample.join(", "))
        };
        return Err(format!(
            "Cannot save using \"{}\" because some characters{} cannot be represented. Open the Command Palette, run \"Change Encoding\", select UTF-8, and save again.",
            encoding_display_name(enc),
            examples
        ));
    }

    // Also strictly guard ASCII encoding against non-ASCII bytes when caller asked for `ascii`.
    if norm == "ascii" && content.chars().any(|c| (c as u32) > 0x7F) {
        let sample: Vec<String> = content
            .chars()
            .filter(|c| (*c as u32) > 0x7F)
            .take(8)
            .map(|c| format!("{:?}", c.to_string()))
            .collect();
        return Err(format!(
            "Cannot save using \"{}\" because some characters ({}) cannot be represented. Open the Command Palette, run \"Change Encoding\", select UTF-8, and save again.",
            encoding_display_name(enc),
            sample.join(", ")
        ));
    }

    if enc.is_bom && norm == "utf8" {
        let mut out = Vec::with_capacity(encoded.len() + 3);
        out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
        out.extend_from_slice(&encoded);
        return Ok(out);
    }

    Ok(encoded.into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_name_and_supported_check() {
        assert_eq!(
            encoding_display_name(&FileEncoding {
                encoding: "utf8".into(),
                is_bom: false,
            }),
            "UTF-8"
        );
        assert_eq!(
            encoding_display_name(&FileEncoding {
                encoding: "utf8".into(),
                is_bom: true,
            }),
            "UTF-8 with BOM"
        );
        assert_eq!(
            encoding_display_name(&FileEncoding {
                encoding: "custom-enc".into(),
                is_bom: true,
            }),
            "custom-enc with BOM"
        );

        assert!(is_supported_encoding("UTF-8"));
        assert!(is_supported_encoding("utf_16le"));
        assert!(is_supported_encoding("utf32be"));
        assert!(is_supported_encoding("shift_jis"));
        assert!(!is_supported_encoding("ebcdic-cp-us"));
    }

    #[test]
    fn guess_encoding_detects_boms_and_utf8() {
        assert_eq!(
            guess_encoding(&[0x00, 0x00, 0xFE, 0xFF, 0x00, 0x00, 0x00, 0x41], true),
            FileEncoding {
                encoding: "utf32be".into(),
                is_bom: true,
            }
        );
        assert_eq!(
            guess_encoding(&[0xFF, 0xFE, 0x00, 0x00, 0x41, 0x00, 0x00, 0x00], true),
            FileEncoding {
                encoding: "utf32le".into(),
                is_bom: true,
            }
        );
        assert_eq!(
            guess_encoding(&[0xEF, 0xBB, 0xBF, b'h', b'i'], true),
            FileEncoding {
                encoding: "utf8".into(),
                is_bom: true,
            }
        );
        assert_eq!(
            guess_encoding(&[0xFE, 0xFF, 0x00, b'A'], true),
            FileEncoding {
                encoding: "utf16be".into(),
                is_bom: true,
            }
        );
        assert_eq!(
            guess_encoding(&[0xFF, 0xFE, b'A', 0x00], true),
            FileEncoding {
                encoding: "utf16le".into(),
                is_bom: true,
            }
        );
        assert_eq!(
            guess_encoding("Hello 世界".as_bytes(), true),
            FileEncoding::default()
        );
        assert_eq!(
            guess_encoding(&[0xC4, 0xE3, 0xBA, 0xC3], false),
            FileEncoding::default()
        );
    }

    #[test]
    fn roundtrip_utf8_utf16_utf32_with_surrogates() {
        let sample = "Hello 世界 😀\nLine 2";
        for (encoding, is_bom) in [
            ("utf8", false),
            ("utf8", true),
            ("utf16le", false),
            ("utf16le", true),
            ("utf16be", false),
            ("utf16be", true),
            ("utf32le", false),
            ("utf32le", true),
            ("utf32be", false),
            ("utf32be", true),
        ] {
            let enc = FileEncoding {
                encoding: encoding.into(),
                is_bom,
            };
            let bytes = encode_string(sample, &enc).unwrap();
            let guessed = if is_bom {
                guess_encoding(&bytes, false)
            } else {
                enc.clone()
            };
            assert_eq!(guessed, enc);
            let decoded = decode_bytes(&bytes, &enc).unwrap();
            assert_eq!(decoded, sample);
        }
    }

    #[test]
    fn decode_utf32_truncated_trailing_bytes_uses_replacement() {
        let bytes = [0x00, 0x00, 0x00, b'A', 0x00, 0x00];
        let decoded = decode_bytes(
            &bytes,
            &FileEncoding {
                encoding: "utf32be".into(),
                is_bom: false,
            },
        )
        .unwrap();
        assert_eq!(decoded, "A\u{FFFD}");
    }

    #[test]
    fn encode_rejects_unrepresentable_and_unsupported_encodings() {
        let ascii = FileEncoding {
            encoding: "ascii".into(),
            is_bom: false,
        };
        assert!(encode_string("plain ascii", &ascii).is_ok());
        let err = encode_string("café", &ascii).unwrap_err();
        assert!(err.contains("Cannot save using"));

        let gbk = FileEncoding {
            encoding: "gbk".into(),
            is_bom: false,
        };
        assert!(encode_string("你好", &gbk).is_ok());
        assert!(encode_string("hello 😀", &gbk).is_err());

        let bad = FileEncoding {
            encoding: "unknown-codec".into(),
            is_bom: false,
        };
        assert!(encode_string("abc", &bad).is_err());
        assert!(decode_bytes(b"abc", &bad).is_err());
    }
}
