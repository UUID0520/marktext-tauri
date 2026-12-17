use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;
use regex::Regex;
use serde::Deserialize;
use serde_json::Value;
use tempfile::TempDir;
use crate::filesystem::is_image_file;
use crate::shell_ops::find_executable;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadPreferences {
    pub current_uploader: String,
    #[serde(default)]
    pub cli_script: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadRequest {
    #[serde(default)]
    pub pathname: String,
    pub image: Value,
    pub is_path: bool,
    pub preferences: UploadPreferences,
}

fn ansi_sgr_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\x1b\[[0-9;]*m").unwrap())
}

fn kv_url_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)(?:success|succeeded|uploaded)\s*:?\s*(https?://\S+)").unwrap())
}

fn parse_picgo_output(text: &str) -> Option<String> {
    let cleaned = ansi_sgr_re().replace_all(text, "");
    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if (line.starts_with('{') && line.ends_with('}'))
            || (line.starts_with('[') && line.ends_with(']'))
        {
            if let Ok(obj) = serde_json::from_str::<Value>(line) {
                if obj.get("success").and_then(|v| v.as_bool()) == Some(true) {
                    if let Some(url) = obj.get("imgUrl").and_then(|v| v.as_str()) {
                        return Some(url.to_string());
                    }
                    if let Some(arr) = obj.get("result").and_then(|v| v.as_array()) {
                        if let Some(last) = arr.last().and_then(|v| v.as_str()) {
                            return Some(last.to_string());
                        }
                    }
                    if let Some(url) = obj.get("url").and_then(|v| v.as_str()) {
                        return Some(url.to_string());
                    }
                }
            }
        }
        if let Some(caps) = kv_url_re().captures(line) {
            if let Some(url) = caps.get(1) {
                return Some(url.as_str().to_string());
            }
        }
    }
    if let Some((_, tail)) = cleaned.rsplit_once("[PicGo SUCCESS]:") {
        let cand = tail.trim();
        if cand.to_ascii_lowercase().starts_with("http://")
            || cand.to_ascii_lowercase().starts_with("https://")
        {
            return Some(cand.to_string());
        }
    }
    None
}

pub(crate) fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn upload_by_picgo(local_path: &str) -> Result<String, String> {
    if local_path.contains(['\0', '\r', '\n']) {
        return Err("Invalid image path".to_string());
    }
    let cmd_path = find_executable("picgo", None, &[])
        .ok_or_else(|| "PicGo command not found in PATH".to_string())?;
    let mut c = Command::new(&cmd_path);
    c.args(["u", local_path]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let output = c.output().map_err(|e| e.to_string())?;

    if !output.status.success() {
        let err_s = String::from_utf8_lossy(&output.stderr);
        let out_s = String::from_utf8_lossy(&output.stdout);
        return Err(format!("PicGo upload failed: {}\n{}", err_s, out_s));
    }

    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    parse_picgo_output(&combined).ok_or_else(|| {
        format!(
            "PicGo upload error: cannot parse output\n{}",
            truncate_chars(&combined, 400)
        )
    })
}

fn upload_by_cli(cli_script: &str, local_path: &str) -> Result<String, String> {
    if cli_script.trim().is_empty() {
        return Err("CLI script is not configured".into());
    }
    let mut c = Command::new(cli_script);
    c.arg(local_path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    let output = c.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

fn upload_from_path(image_path: &str, prefs: &UploadPreferences) -> Result<String, String> {
    match prefs.current_uploader.as_str() {
        "picgo" => upload_by_picgo(image_path),
        "cliScript" => upload_by_cli(&prefs.cli_script, image_path),
        other => Err(format!("Unsupported uploader: {}", other)),
    }
}

pub fn handle_upload(req: UploadRequest) -> Result<String, String> {
    if req.is_path {
        let image_rel = req
            .image
            .as_str()
            .ok_or_else(|| "Invalid image path".to_string())?;
        let base_dir = Path::new(&req.pathname)
            .parent()
            .unwrap_or_else(|| Path::new(""));
        let resolved = base_dir.join(image_rel);
        let resolved_str = resolved.to_string_lossy();
        if !is_image_file(&resolved_str) {
            return Ok(image_rel.to_string());
        }
        return upload_from_path(&resolved_str, &req.preferences);
    }

    let name = req
        .image
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let suffix = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e))
        .unwrap_or_default();

    let mut bytes = Vec::new();
    if let Some(arr) = req.image.get("data").and_then(|v| v.as_array()) {
        for v in arr {
            if let Some(b) = v.as_u64() {
                bytes.push(b as u8);
            }
        }
    }

    let tmp_dir = TempDir::with_prefix("marktext-upload-").map_err(|e| e.to_string())?;
    let ts = chrono::Utc::now().timestamp_millis();
    let tmp_path = tmp_dir.path().join(format!("{}{}", ts, suffix));
    std::fs::write(&tmp_path, &bytes).map_err(|e| e.to_string())?;
    upload_from_path(&tmp_path.to_string_lossy(), &req.preferences)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncate_chars_handles_multibyte_cjk_without_panic() {
        // 200 CJK chars = 600 bytes (> 400 bytes, <= 400 chars); old byte-slice would panic on byte 400.
        let cjk = "上传失败错误日志：图片太大无法处理！".repeat(30);
        let truncated = truncate_chars(&cjk, 400);
        assert_eq!(truncated.chars().count(), 400);
        assert!(cjk.starts_with(&truncated));

        let short = "中文成功";
        assert_eq!(truncate_chars(short, 400), short);
    }
}
