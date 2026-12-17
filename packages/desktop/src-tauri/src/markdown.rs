use crate::config::LINE_ENDING_REG;
use crate::encoding::{
    decode_bytes, encode_string, guess_encoding, is_supported_encoding, FileEncoding,
};
use crate::filesystem::{
    atomic_write_bytes, content_sha256_bytes, is_directory, is_markdown_file,
    normalize_and_resolve_path, system_time_ms, has_markdown_extension, clean_path_string,
    resolve_absolute_path,
};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DiskBaseline {
    Present {
        exists: bool,
        #[serde(rename = "sizeBytes")]
        size_bytes: u64,
        #[serde(rename = "mtimeMs")]
        mtime_ms: f64,
        #[serde(rename = "rawSha256")]
        raw_sha256: String,
    },
    Missing {
        exists: bool,
    },
}

impl DiskBaseline {
    pub fn exists(&self) -> bool {
        match self {
            DiskBaseline::Present { exists, .. } | DiskBaseline::Missing { exists } => *exists,
        }
    }

    pub fn raw_sha256(&self) -> Option<&str> {
        match self {
            DiskBaseline::Present {
                exists: true,
                raw_sha256,
                ..
            } => Some(raw_sha256),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SaveFormatState {
    pub encoding: FileEncoding,
    pub line_ending: String,
    pub adjust_line_ending_on_save: bool,
    pub trim_trailing_newline: i64,
}

#[derive(Debug, Clone)]
pub struct MarkdownDocumentRaw {
    pub raw_baseline: DiskBaseline,
    pub is_pending_creation: bool,
    pub markdown: String,
    pub filename: String,
    pub pathname: String,
    pub encoding: FileEncoding,
    pub line_ending: String,
    pub adjust_line_ending_on_save: bool,
    pub trim_trailing_newline: i64,
    pub is_mixed_line_endings: bool,
}

#[derive(Debug, Clone)]
pub struct NormalizedCliPath {
    pub is_dir: bool,
    pub path: String,
    pub allow_missing: bool,
}

pub fn convert_line_endings(text: &str, line_ending: &str) -> String {
    let normalized = text.replace("\r\n", "\n");
    if line_ending == "crlf" {
        normalized.replace('\n', "\r\n")
    } else {
        normalized
    }
}

fn has_lf_only(text: &str) -> bool {
    let bytes = text.as_bytes();
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' && (idx == 0 || bytes[idx - 1] != b'\r') {
            return true;
        }
    }
    false
}

pub fn normalize_markdown_path(pathname: &str) -> Option<NormalizedCliPath> {
    let is_dir = is_directory(pathname);
    if is_dir || is_markdown_file(pathname) {
        let resolved = normalize_and_resolve_path(pathname);
        if !resolved.is_empty() {
            return Some(NormalizedCliPath {
                is_dir,
                path: resolved,
                allow_missing: false,
            });
        }
    }
    None
}

pub fn normalize_cli_markdown_path(pathname: &str) -> Option<NormalizedCliPath> {
    if fs::symlink_metadata(pathname).is_ok() {
        return normalize_markdown_path(pathname);
    }
    if !has_markdown_extension(pathname) {
        return None;
    }
    let abs = resolve_absolute_path(pathname);
    let parent = abs.parent()?;
    if !parent.is_dir() {
        return None;
    }
    Some(NormalizedCliPath {
        is_dir: false,
        path: clean_path_string(&abs),
        allow_missing: true,
    })
}

pub fn load_markdown_file(
    pathname: &str,
    preferred_eol: &str,
    auto_guess_encoding: bool,
    mut trim_trailing_newline: i64,
    auto_normalize_line_endings: bool,
) -> Result<MarkdownDocumentRaw, String> {
    let resolved = resolve_absolute_path(pathname);
    let buffer = fs::read(&resolved).map_err(|e| e.to_string())?;
    let meta = fs::metadata(&resolved).map_err(|e| e.to_string())?;
    let encoding = guess_encoding(&buffer, auto_guess_encoding);
    if !is_supported_encoding(&encoding.encoding) {
        return Err(format!("\"{}\" encoding is not supported.", encoding.encoding));
    }

    let mut markdown = decode_bytes(&buffer, &encoding)?;
    let is_lf = has_lf_only(&markdown);
    let is_crlf = markdown.contains("\r\n");
    let is_mixed_line_endings = is_lf && is_crlf;
    let is_unknown_ending = !is_lf && !is_crlf;

    let line_ending = if is_lf && !is_crlf {
        "lf".to_string()
    } else if is_crlf && !is_lf {
        "crlf".to_string()
    } else {
        preferred_eol.to_string()
    };

    let mut adjust_line_ending_on_save = false;
    if is_mixed_line_endings || is_unknown_ending || line_ending != "lf" {
        markdown = convert_line_endings(&markdown, "lf");
        adjust_line_ending_on_save = !auto_normalize_line_endings && line_ending != "lf";
    }

    if trim_trailing_newline == 2 {
        if markdown.is_empty() {
            trim_trailing_newline = 3;
        } else if markdown.ends_with("\n\n") {
            trim_trailing_newline = 2;
        } else if markdown.ends_with('\n') {
            trim_trailing_newline = 1;
        } else {
            trim_trailing_newline = 0;
        }
    }

    let clean = clean_path_string(&resolved);
    let filename = Path::new(&clean)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled")
        .to_string();

    Ok(MarkdownDocumentRaw {
        markdown,
        raw_baseline: DiskBaseline::Present {
            exists: true,
            size_bytes: buffer.len() as u64,
            mtime_ms: system_time_ms(meta.modified()),
            raw_sha256: content_sha256_bytes(&buffer),
        },
        is_pending_creation: false,
        filename,
        pathname: clean,
        encoding,
        line_ending,
        adjust_line_ending_on_save,
        trim_trailing_newline,
        is_mixed_line_endings,
    })
}

pub fn load_cli_markdown_file(
    pathname: &str,
    default_encoding: &str,
    preferred_eol: &str,
    auto_guess_encoding: bool,
    trim_trailing_newline: i64,
    auto_normalize_line_endings: bool,
) -> Result<MarkdownDocumentRaw, String> {
    let resolved = resolve_absolute_path(pathname);
    match load_markdown_file(
        pathname,
        preferred_eol,
        auto_guess_encoding,
        trim_trailing_newline,
        auto_normalize_line_endings,
    ) {
        Ok(raw) => Ok(raw),
        Err(_) if !resolved.exists() => {
            let parent = resolved.parent().ok_or_else(|| "Missing parent dir".to_string())?;
            fs::metadata(parent).map_err(|e| e.to_string())?;
            let clean = clean_path_string(&resolved);
            let filename = resolved
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled")
                .to_string();
            Ok(MarkdownDocumentRaw {
                pathname: clean,
                filename,
                markdown: String::new(),
                raw_baseline: DiskBaseline::Missing { exists: false },
                is_pending_creation: true,
                encoding: FileEncoding {
                    encoding: default_encoding.to_string(),
                    is_bom: false,
                },
                line_ending: preferred_eol.to_string(),
                adjust_line_ending_on_save: preferred_eol != "lf",
                trim_trailing_newline,
                is_mixed_line_endings: false,
            })
        }
        Err(err) => Err(err),
    }
}

pub fn write_markdown_file(
    pathname: &str,
    content: &str,
    options: &SaveFormatState,
) -> Result<(), String> {
    write_markdown_file_returning_baseline(pathname, content, options).map(|_| ())
}

pub fn write_markdown_file_returning_baseline(
    pathname: &str,
    content: &str,
    options: &SaveFormatState,
) -> Result<DiskBaseline, String> {
    let output_text = if options.adjust_line_ending_on_save {
        convert_line_endings(content, &options.line_ending)
    } else {
        content.to_string()
    };
    let bytes = encode_string(&output_text, &options.encoding)?;
    atomic_write_bytes(pathname, &bytes)?;
    let mtime_ms = fs::metadata(pathname)
        .map(|m| system_time_ms(m.modified()))
        .unwrap_or(0.0);
    Ok(DiskBaseline::Present {
        exists: true,
        size_bytes: bytes.len() as u64,
        mtime_ms,
        raw_sha256: content_sha256_bytes(&bytes),
    })
}

#[allow(dead_code)]
fn _keep_regex_check() -> &'static str {
    let _ = &*LINE_ENDING_REG;
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_ending_conversion_and_detection() {
        assert_eq!(convert_line_endings("a\nb\r\nc", "crlf"), "a\r\nb\r\nc");
        assert_eq!(convert_line_endings("a\r\nb\nc", "lf"), "a\nb\nc");
        assert!(!has_lf_only("a\r\nb\r\n"));
        assert!(has_lf_only("a\r\nb\nc"));
        assert!(has_lf_only("\n"));
        assert!(!has_lf_only("single line"));
    }

    #[test]
    fn disk_baseline_accessors() {
        let present = DiskBaseline::Present {
            exists: true,
            size_bytes: 10,
            mtime_ms: 1.0,
            raw_sha256: "abc".into(),
        };
        assert!(present.exists());
        assert_eq!(present.raw_sha256(), Some("abc"));

        let missing = DiskBaseline::Missing { exists: false };
        assert!(!missing.exists());
        assert_eq!(missing.raw_sha256(), None);
    }

    #[test]
    fn load_and_write_markdown_handles_crlf_lf_mixed_and_trim_states() {
        let temp = tempfile::tempdir().unwrap();

        let crlf_path = temp.path().join("crlf.md");
        fs::write(&crlf_path, b"line1\r\nline2\r\n").unwrap();
        let raw = load_markdown_file(
            &crlf_path.to_string_lossy(),
            "lf",
            true,
            2,
            false,
        )
        .unwrap();
        assert_eq!(raw.markdown, "line1\nline2\n");
        assert_eq!(raw.line_ending, "crlf");
        assert!(raw.adjust_line_ending_on_save);
        assert!(!raw.is_mixed_line_endings);
        assert_eq!(raw.trim_trailing_newline, 1);
        assert!(raw.raw_baseline.exists());

        let fmt = SaveFormatState {
            encoding: raw.encoding.clone(),
            line_ending: raw.line_ending.clone(),
            adjust_line_ending_on_save: raw.adjust_line_ending_on_save,
            trim_trailing_newline: raw.trim_trailing_newline,
        };
        let out_path = temp.path().join("out.md");
        write_markdown_file(&out_path.to_string_lossy(), "hello\nworld\n", &fmt).unwrap();
        assert_eq!(fs::read(&out_path).unwrap(), b"hello\r\nworld\r\n");

        let mixed_path = temp.path().join("mixed.md");
        fs::write(&mixed_path, b"a\r\nb\nc\n\n").unwrap();
        let mixed = load_markdown_file(
            &mixed_path.to_string_lossy(),
            "lf",
            true,
            2,
            false,
        )
        .unwrap();
        assert!(mixed.is_mixed_line_endings);
        assert_eq!(mixed.line_ending, "lf");
        assert_eq!(mixed.markdown, "a\nb\nc\n\n");
        assert_eq!(mixed.trim_trailing_newline, 2);

        let empty_path = temp.path().join("empty.md");
        fs::write(&empty_path, b"").unwrap();
        let empty = load_markdown_file(&empty_path.to_string_lossy(), "lf", true, 2, false).unwrap();
        assert_eq!(empty.trim_trailing_newline, 3);

        let no_nl_path = temp.path().join("single.md");
        fs::write(&no_nl_path, b"text").unwrap();
        let no_nl = load_markdown_file(&no_nl_path.to_string_lossy(), "lf", true, 2, false).unwrap();
        assert_eq!(no_nl.trim_trailing_newline, 0);
    }

    #[test]
    fn cli_missing_markdown_path_and_load_behave_as_pending_creation() {
        let temp = tempfile::tempdir().unwrap();
        let missing_md = temp.path().join("draft.md");
        let norm = normalize_cli_markdown_path(&missing_md.to_string_lossy()).unwrap();
        assert!(!norm.is_dir);
        assert!(norm.allow_missing);

        let loaded = load_cli_markdown_file(
            &missing_md.to_string_lossy(),
            "utf8",
            "crlf",
            true,
            2,
            false,
        )
        .unwrap();
        assert!(loaded.is_pending_creation);
        assert!(!loaded.raw_baseline.exists());
        assert_eq!(loaded.line_ending, "crlf");
        assert!(loaded.adjust_line_ending_on_save);

        let non_md = temp.path().join("image.png");
        assert!(normalize_cli_markdown_path(&non_md.to_string_lossy()).is_none());

        let missing_parent = temp.path().join("no-such-dir").join("doc.md");
        assert!(normalize_cli_markdown_path(&missing_parent.to_string_lossy()).is_none());
        assert!(load_cli_markdown_file(
            &missing_parent.to_string_lossy(),
            "utf8",
            "lf",
            true,
            2,
            false,
        )
        .is_err());
    }
}
