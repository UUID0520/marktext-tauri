use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use crate::i18n::{t, t_with};
use crate::lock_unpoisoned;
use crate::shell_ops::find_executable;

#[derive(Debug, Clone, Copy)]
pub struct PandocExportFormat {
    pub id: &'static str,
    pub label: &'static str,
    pub target: &'static str,
    pub extension: &'static str,
}

pub const PANDOC_EXPORT_FORMATS: &[PandocExportFormat] = &[
    PandocExportFormat { id: "docx", label: "Word (.docx)", target: "docx", extension: ".docx" },
    PandocExportFormat { id: "odt", label: "OpenDocument (.odt)", target: "odt", extension: ".odt" },
    PandocExportFormat { id: "rtf", label: "RTF (.rtf)", target: "rtf", extension: ".rtf" },
    PandocExportFormat { id: "epub", label: "EPUB (.epub)", target: "epub3", extension: ".epub" },
    PandocExportFormat { id: "latex", label: "LaTeX (.tex)", target: "latex", extension: ".tex" },
    PandocExportFormat { id: "rst", label: "reStructuredText (.rst)", target: "rst", extension: ".rst" },
    PandocExportFormat { id: "org", label: "Org mode (.org)", target: "org", extension: ".org" },
    PandocExportFormat { id: "mediawiki", label: "MediaWiki (.wiki)", target: "mediawiki", extension: ".wiki" },
    PandocExportFormat { id: "textile", label: "Textile (.textile)", target: "textile", extension: ".textile" },
];

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PandocReaderOptions {
    #[serde(default)]
    pub github_alerts: bool,
    #[serde(default)]
    pub super_sub_script: bool,
    #[serde(default = "default_true")]
    pub footnotes: bool,
    #[serde(default = "default_true")]
    pub tex_math_dollars: bool,
    #[serde(default)]
    pub tex_math_gfm: bool,
    #[serde(default)]
    pub tex_math_single_backslash: bool,
    #[serde(default)]
    pub tex_math_double_backslash: bool,
    #[serde(default)]
    pub fancy_lists: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PandocExportPayload {
    pub markdown: String,
    pub target: String,
    pub output_path: String,
    pub source_dir: Option<String>,
    pub document_title: Option<String>,
    pub language: Option<String>,
    #[serde(default)]
    pub options: PandocReaderOptions,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PandocCommandInfo {
    pub command: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PandocExportResult {
    pub warnings: String,
    pub mirror_media: bool,
    pub links_media: bool,
    pub has_remote_media: bool,
}

static CACHED_PANDOC: Mutex<Option<String>> = Mutex::new(None);
static CACHED_EXTENSIONS: Mutex<Option<(HashMap<String, bool>, HashMap<String, bool>)>> =
    Mutex::new(None);

fn pandoc_preferred_locations() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(pf) = std::env::var("ProgramFiles") {
            dirs.push(Path::new(&pf).join("Pandoc").join("pandoc.exe"));
        }
        if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
            dirs.push(Path::new(&pf86).join("Pandoc").join("pandoc.exe"));
        }
        if let Ok(la) = std::env::var("LOCALAPPDATA") {
            dirs.push(Path::new(&la).join("Pandoc").join("pandoc.exe"));
        }
    }
    dirs
}

fn is_batch_file(p: &Path) -> bool {
    if !cfg!(windows) {
        return false;
    }
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("bat") || e.eq_ignore_ascii_case("cmd"))
        .unwrap_or(false)
}

pub fn resolve_pandoc_binary() -> Option<String> {
    if let Some(cached) = lock_unpoisoned(&CACHED_PANDOC).as_ref() {
        if Path::new(cached).is_file() {
            return Some(cached.clone());
        }
    }
    let override_var = std::env::var("MARKTEXT_PANDOC").ok();
    if let Some(ov) = &override_var {
        if is_batch_file(Path::new(ov)) {
            return None;
        }
    }
    let found = find_executable(
        "pandoc",
        override_var.as_deref(),
        &pandoc_preferred_locations(),
    )?;
    if is_batch_file(&found) {
        return None;
    }
    let resolved = found.to_string_lossy().into_owned();
    *lock_unpoisoned(&CACHED_PANDOC) = Some(resolved.clone());
    Some(resolved)
}

pub fn pandoc_exists() -> bool {
    resolve_pandoc_binary().is_some()
}

pub fn resolve_pandoc_command() -> PandocCommandInfo {
    PandocCommandInfo {
        command: resolve_pandoc_binary(),
    }
}

fn spawn_pandoc(binary: &str, args: &[String], cwd: Option<&str>, stdin_data: Option<&str>) -> Result<(i32, String, String), String> {
    let mut cmd = Command::new(binary);
    cmd.args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = cwd {
        if !dir.is_empty() && Path::new(dir).is_dir() {
            cmd.current_dir(dir);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    if let Some(input) = stdin_data {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
    } else {
        child.stdin.take();
    }
    let output = child.wait_with_output().map_err(|e| e.to_string())?;
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    Ok((code, stdout, stderr))
}

pub fn pandoc_convert(from: &str, to: &str, input_path: &str, extra_args: &[&str]) -> Result<String, String> {
    let binary = resolve_pandoc_binary()
        .ok_or_else(|| t("dialog.installPandoc"))?;
    let mut args = Vec::new();
    if !to.starts_with("markdown") {
        args.push("-s".into());
    }
    args.push(from.into());
    args.push("-t".into());
    args.push(to.into());
    for a in extra_args {
        args.push((*a).into());
    }
    args.push(input_path.into());
    let (code, stdout, stderr) = spawn_pandoc(&binary, &args, None, None)?;
    if code != 0 {
        return Err(if stderr.trim().is_empty() {
            format!("pandoc exited with code {}", code)
        } else {
            stderr.trim().to_string()
        });
    }
    Ok(stdout)
}

fn list_reader_extensions(binary: &str, format: &str) -> Option<HashMap<String, bool>> {
    let arg = format!("--list-extensions={}", format);
    let (code, stdout, _) = spawn_pandoc(binary, &[arg], None, None).ok()?;
    if code != 0 {
        return None;
    }
    let mut map = HashMap::new();
    for line in stdout.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix('+') {
            map.insert(rest.trim().to_string(), true);
        } else if let Some(rest) = t.strip_prefix('-') {
            map.insert(rest.trim().to_string(), false);
        }
    }
    if map.is_empty() {
        None
    } else {
        Some(map)
    }
}

fn get_reader_extensions(binary: &str) -> Option<(HashMap<String, bool>, HashMap<String, bool>)> {
    if let Some(cached) = lock_unpoisoned(&CACHED_EXTENSIONS).as_ref() {
        return Some(cached.clone());
    }
    let gfm = list_reader_extensions(binary, "gfm")?;
    let markdown = list_reader_extensions(binary, "markdown")?;
    let pair = (gfm, markdown);
    *lock_unpoisoned(&CACHED_EXTENSIONS) = Some(pair.clone());
    Some(pair)
}

fn commonmark_syntax() -> &'static HashSet<&'static str> {
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    SET.get_or_init(|| {
        [
            "all_symbols_escapable",
            "backtick_code_blocks",
            "escaped_line_breaks",
            "fenced_code_blocks",
            "intraword_underscores",
            "lists_without_preceding_blankline",
            "shortcut_reference_links",
            "space_in_atx_header",
            "startnum",
        ]
        .into_iter()
        .collect()
    })
}

pub fn get_pandoc_reader(
    opts: &PandocReaderOptions,
    extensions: Option<&(HashMap<String, bool>, HashMap<String, bool>)>,
) -> String {
    if opts.tex_math_single_backslash || opts.tex_math_double_backslash || opts.fancy_lists {
        let mut flags = String::new();
        if let Some((gfm, md)) = extensions {
            let mut names: Vec<&String> = md.keys().collect();
            names.sort();
            for name in names {
                let md_default = md.get(name).copied().unwrap_or(false);
                let want = match name.as_str() {
                    "superscript" | "subscript" => opts.super_sub_script,
                    "alerts" => opts.github_alerts,
                    "footnotes" => opts.footnotes,
                    "tex_math_dollars" => opts.tex_math_dollars,
                    "tex_math_single_backslash" => opts.tex_math_single_backslash,
                    "tex_math_double_backslash" => opts.tex_math_double_backslash,
                    "fancy_lists" => opts.fancy_lists,
                    _ => {
                        commonmark_syntax().contains(name.as_str())
                            || gfm.get(name).copied().unwrap_or(false)
                    }
                };
                if want && !md_default {
                    flags.push('+');
                    flags.push_str(name);
                } else if !want && md_default {
                    flags.push('-');
                    flags.push_str(name);
                }
            }
        } else {
            if !opts.tex_math_dollars {
                flags.push_str("-tex_math_dollars");
            }
            if opts.tex_math_single_backslash {
                flags.push_str("+tex_math_single_backslash");
            }
            if opts.tex_math_double_backslash {
                flags.push_str("+tex_math_double_backslash");
            }
        }
        return format!("markdown{}", flags);
    }

    let mut flags = String::new();
    if let Some((gfm, _)) = extensions {
        if gfm.contains_key("alerts") {
            flags.push_str(if opts.github_alerts { "+alerts" } else { "-alerts" });
        }
    }
    if opts.super_sub_script {
        flags.push_str("+superscript+subscript");
    }
    if !opts.footnotes {
        flags.push_str("-footnotes");
    }
    if !opts.tex_math_dollars {
        flags.push_str("-tex_math_dollars");
    }
    if let Some((gfm, _)) = extensions {
        if gfm.contains_key("tex_math_gfm") {
            flags.push_str(if opts.tex_math_gfm {
                "+tex_math_gfm"
            } else {
                "-tex_math_gfm"
            });
        }
    }
    format!("gfm{}", flags)
}

pub fn get_pandoc_language(locale: &str) -> String {
    let mut parts = locale.trim().split(['-', '_']);
    let lang = parts.next().unwrap_or("");
    let region = parts.next().unwrap_or("");
    if !lang.eq_ignore_ascii_case("zh") {
        return locale.to_string();
    }
    let reg_lower = region.to_ascii_lowercase();
    if matches!(reg_lower.as_str(), "hant" | "tw" | "hk" | "mo") {
        "zh-Hant".into()
    } else {
        "zh-Hans".into()
    }
}

pub fn is_remote_media(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("//")
}

fn collect_image_urls(node: &Value, urls: &mut Vec<String>) {
    match node {
        Value::Object(map) => {
            if map.get("t").and_then(|v| v.as_str()) == Some("Image") {
                if let Some(target) = map.get("c").and_then(|v| v.as_array()).and_then(|a| a.get(2)) {
                    if let Some(url) = target.as_array().and_then(|a| a.first()).and_then(|v| v.as_str()) {
                        urls.push(url.to_string());
                    }
                }
            }
            for v in map.values() {
                collect_image_urls(v, urls);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_image_urls(v, urls);
            }
        }
        _ => {}
    }
}

fn list_linked_media(binary: &str, input: &str, reader: &str) -> Vec<String> {
    let args = vec!["-f".into(), reader.into(), "-t".into(), "json".into()];
    let Ok((0, stdout, _)) = spawn_pandoc(binary, &args, None, Some(input)) else {
        return Vec::new();
    };
    let Ok(ast) = serde_json::from_str::<Value>(&stdout) else {
        return Vec::new();
    };
    let mut urls = Vec::new();
    collect_image_urls(&ast, &mut urls);
    urls
}

fn should_mirror_media(links: &[String], source_dir: Option<&str>, output_path: &str) -> bool {
    if links.is_empty() || links.iter().any(|u| is_remote_media(u)) {
        return false;
    }
    let resolvable = source_dir.is_some() || links.iter().all(|u| Path::new(u).is_absolute());
    if !resolvable {
        return false;
    }
    if let Some(src) = source_dir {
        let out_parent = Path::new(output_path).parent().unwrap_or_else(|| Path::new(""));
        if crate::filesystem::is_same_path(src, &out_parent.to_string_lossy()) {
            return false;
        }
    }
    true
}

pub fn pandoc_export_file(payload: &PandocExportPayload) -> Result<PandocExportResult, String> {
    let binary = resolve_pandoc_binary().ok_or_else(|| t("dialog.installPandoc"))?;
    let extensions = get_reader_extensions(&binary);
    let reader = get_pandoc_reader(&payload.options, extensions.as_ref());
    let links = list_linked_media(&binary, &payload.markdown, &reader);
    let links_media = matches!(
        payload.target.as_str(),
        "latex" | "rst" | "org" | "mediawiki" | "textile"
    );
    let mirror = links_media && should_mirror_media(&links, payload.source_dir.as_deref(), &payload.output_path);
    let has_remote_media = links.iter().any(|u| is_remote_media(u));

    let mut args = vec![
        "-f".into(),
        reader,
        "-t".into(),
        payload.target.clone(),
        "-s".into(),
    ];
    if let Some(title) = payload.document_title.as_deref().filter(|s| !s.is_empty()) {
        args.push(format!("--metadata=title:{}", title));
    }
    if let Some(lang) = payload.language.as_deref().filter(|s| !s.is_empty()) {
        args.push(format!("--metadata=lang:{}", get_pandoc_language(lang)));
    }
    if mirror {
        args.push("--extract-media=.".into());
        if let Some(src) = payload.source_dir.as_deref().filter(|s| !s.is_empty()) {
            args.push(format!("--resource-path={}", src));
        }
    }
    args.push("-o".into());
    args.push(payload.output_path.clone());

    let out_parent = Path::new(&payload.output_path)
        .parent()
        .map(|p| p.to_string_lossy().into_owned());
    let cwd = if mirror {
        out_parent.as_deref()
    } else {
        payload.source_dir.as_deref()
    };

    let (code, _, stderr) = spawn_pandoc(&binary, &args, cwd, Some(&payload.markdown))?;
    if code != 0 {
        return Err(if stderr.trim().is_empty() {
            format!("pandoc exited with code {}", code)
        } else {
            stderr.trim().to_string()
        });
    }

    Ok(PandocExportResult {
        warnings: stderr.trim().to_string(),
        mirror_media: mirror,
        links_media,
        has_remote_media,
    })
}

pub fn format_export_warning_message(warnings: &str, max_lines: usize) -> (String, String) {
    let all_lines: Vec<&str> = warnings.lines().collect();
    if all_lines.len() <= max_lines {
        return (t("dialog.exportWarning"), warnings.to_string());
    }
    let truncated = all_lines[..max_lines].join("\n");
    let more = all_lines.len() - max_lines;
    let more_s = more.to_string();
    let suffix = t_with("dialog.exportWarningMore", &[("count", more_s.as_str())]);
    (t("dialog.exportWarning"), format!("{}\n{}", truncated, suffix))
}

pub fn import_warning_title() -> String {
    t("dialog.importWarning")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn pandoc_language_maps_chinese_variants_and_preserves_others() {
        assert_eq!(get_pandoc_language("zh-CN"), "zh-Hans");
        assert_eq!(get_pandoc_language("zh_Hans"), "zh-Hans");
        assert_eq!(get_pandoc_language("zh-TW"), "zh-Hant");
        assert_eq!(get_pandoc_language("zh_HK"), "zh-Hant");
        assert_eq!(get_pandoc_language("zh-mo"), "zh-Hant");
        assert_eq!(get_pandoc_language("zh-Hant"), "zh-Hant");
        assert_eq!(get_pandoc_language("en-US"), "en-US");
        assert_eq!(get_pandoc_language("fr"), "fr");
    }

    #[test]
    fn remote_media_and_ast_image_collection() {
        assert!(is_remote_media("https://example.com/a.png"));
        assert!(is_remote_media("HTTP://example.com/a.png"));
        assert!(is_remote_media("//cdn.example.com/a.png"));
        assert!(!is_remote_media("./images/a.png"));
        assert!(!is_remote_media("/abs/path/a.png"));

        let ast = json!({
            "blocks": [
                {
                    "t": "Para",
                    "c": [
                        { "t": "Image", "c": [[], [], ["img/a.png", "title"]] },
                        { "t": "Str", "c": "text" },
                        { "t": "Image", "c": [[], [], ["https://example.com/b.png", ""]] }
                    ]
                }
            ]
        });
        let mut urls = Vec::new();
        collect_image_urls(&ast, &mut urls);
        assert_eq!(urls, vec!["img/a.png", "https://example.com/b.png"]);
    }

    #[test]
    fn pandoc_reader_builds_gfm_and_markdown_flags() {
        let mut gfm = HashMap::new();
        gfm.insert("alerts".to_string(), false);
        gfm.insert("tex_math_gfm".to_string(), true);

        let mut md = HashMap::new();
        md.insert("superscript".to_string(), true);
        md.insert("subscript".to_string(), true);
        md.insert("alerts".to_string(), false);
        md.insert("footnotes".to_string(), true);
        md.insert("tex_math_dollars".to_string(), true);
        md.insert("tex_math_single_backslash".to_string(), false);
        md.insert("tex_math_double_backslash".to_string(), false);
        md.insert("fancy_lists".to_string(), false);

        let exts = (gfm, md);

        let default_opts = PandocReaderOptions {
            footnotes: true,
            tex_math_dollars: true,
            ..Default::default()
        };
        assert_eq!(get_pandoc_reader(&default_opts, None), "gfm");
        assert_eq!(
            get_pandoc_reader(&default_opts, Some(&exts)),
            "gfm-alerts-tex_math_gfm"
        );

        let rich_gfm = PandocReaderOptions {
            github_alerts: true,
            super_sub_script: true,
            footnotes: false,
            tex_math_dollars: false,
            tex_math_gfm: true,
            ..Default::default()
        };
        assert_eq!(
            get_pandoc_reader(&rich_gfm, Some(&exts)),
            "gfm+alerts+superscript+subscript-footnotes-tex_math_dollars+tex_math_gfm"
        );

        let md_opts = PandocReaderOptions {
            tex_math_single_backslash: true,
            fancy_lists: true,
            github_alerts: true,
            footnotes: true,
            tex_math_dollars: false,
            ..Default::default()
        };
        let reader = get_pandoc_reader(&md_opts, Some(&exts));
        assert!(reader.starts_with("markdown"));
        assert!(reader.contains("+alerts"));
        assert!(reader.contains("+fancy_lists"));
        assert!(reader.contains("+tex_math_single_backslash"));
        assert!(reader.contains("-tex_math_dollars"));
        assert!(reader.contains("-superscript"));

        let fallback_md = get_pandoc_reader(&md_opts, None);
        assert_eq!(
            fallback_md,
            "markdown-tex_math_dollars+tex_math_single_backslash"
        );
    }

    #[test]
    fn should_mirror_media_checks_remote_and_same_dir() {
        let temp = tempfile::tempdir().unwrap();
        let src_dir = temp.path().join("src");
        let out_dir = temp.path().join("out");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::create_dir_all(&out_dir).unwrap();

        let src_str = src_dir.to_string_lossy().into_owned();
        let out_file = out_dir.join("doc.tex").to_string_lossy().into_owned();
        let same_out_file = src_dir.join("doc.tex").to_string_lossy().into_owned();

        assert!(!should_mirror_media(&[], Some(&src_str), &out_file));
        assert!(!should_mirror_media(
            &["https://example.com/a.png".into()],
            Some(&src_str),
            &out_file
        ));
        assert!(!should_mirror_media(
            &["a.png".into()],
            None,
            &out_file
        ));
        assert!(!should_mirror_media(
            &["a.png".into()],
            Some(&src_str),
            &same_out_file
        ));
        assert!(should_mirror_media(
            &["a.png".into()],
            Some(&src_str),
            &out_file
        ));
    }

    #[test]
    fn format_export_warning_truncates_when_exceeding_max_lines() {
        let (_, short_msg) = format_export_warning_message("w1\nw2", 5);
        assert_eq!(short_msg, "w1\nw2");

        let (_, long_msg) = format_export_warning_message("w1\nw2\nw3\nw4", 2);
        let lines: Vec<&str> = long_msg.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "w1");
        assert_eq!(lines[1], "w2");
    }
}
