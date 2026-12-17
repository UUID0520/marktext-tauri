use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use crate::lock_unpoisoned;
use crate::session_host::emit_to_window;

const FILE_SEARCH_BATCH_SIZE: usize = 100;

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RipgrepOptions {
    pub is_regexp: Option<bool>,
    pub is_case_sensitive: Option<bool>,
    pub is_whole_word: Option<bool>,
    pub follow_symlinks: Option<bool>,
    pub max_file_size: Option<Value>,
    pub include_hidden: Option<bool>,
    pub no_ignore: Option<bool>,
    pub leading_context_line_count: Option<usize>,
    pub trailing_context_line_count: Option<usize>,
    pub inclusions: Option<Vec<String>>,
    pub exclusions: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RipgrepRequest {
    pub search_id: String,
    pub mode: String,
    pub directories: Vec<String>,
    #[serde(default)]
    pub pattern: String,
    #[serde(default)]
    pub options: RipgrepOptions,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RgMatch {
    match_text: String,
    line_text: String,
    range: [[usize; 2]; 2],
    leading_context_lines: Vec<Value>,
    trailing_context_lines: Vec<Value>,
}

struct ActiveSearch {
    cancelled: Arc<AtomicBool>,
    children: Arc<Mutex<Vec<u32>>>,
}

pub struct RipgrepManager {
    rg_path: String,
    active: Arc<Mutex<HashMap<String, ActiveSearch>>>,
}

impl RipgrepManager {
    pub fn new(rg_path: String) -> Self {
        Self {
            rg_path,
            active: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn cancel(&self, search_id: &str, window: Option<&tauri::WebviewWindow>) {
        let entry = lock_unpoisoned(&self.active).remove(search_id);
        if let Some(search) = entry {
            search.cancelled.store(true, Ordering::SeqCst);
            let pids = lock_unpoisoned(&search.children).clone();
            for pid in pids {
                kill_pid(pid);
            }
            if let Some(win) = window {
                emit_to_window(
                    win,
                    "mt::rg::cancelled",
                    json!({ "searchId": search_id }),
                );
            }
        }
    }

    pub fn start(&self, window: tauri::WebviewWindow, req: RipgrepRequest) -> bool {
        let cancelled = Arc::new(AtomicBool::new(false));
        let children = Arc::new(Mutex::new(Vec::new()));
        let search_id = req.search_id.clone();

        {
            let mut guard = lock_unpoisoned(&self.active);
            guard.insert(
                search_id.clone(),
                ActiveSearch {
                    cancelled: cancelled.clone(),
                    children: children.clone(),
                },
            );
        }

        if req.directories.is_empty() {
            lock_unpoisoned(&self.active).remove(&search_id);
            tauri::async_runtime::spawn(async move {
                tokio::task::yield_now().await;
                emit_to_window(&window, "mt::rg::done", json!({ "searchId": search_id }));
            });
            return true;
        }

        let rg_path = self.rg_path.clone();
        let active_map = self.active.clone();

        std::thread::spawn(move || {
            let mut errors = Vec::<String>::new();
            let mut pending_paths = 0usize;

            for dir in &req.directories {
                if cancelled.load(Ordering::SeqCst) {
                    break;
                }
                let res = if req.mode == "files" {
                    run_file_search(
                        &window,
                        &rg_path,
                        &search_id,
                        dir,
                        &req.options,
                        &cancelled,
                        &children,
                        &mut pending_paths,
                    )
                } else {
                    run_text_search(
                        &window,
                        &rg_path,
                        &search_id,
                        dir,
                        &req.pattern,
                        &req.options,
                        &cancelled,
                        &children,
                        &mut pending_paths,
                    )
                };
                if let Err(err) = res {
                    errors.push(err);
                }
            }

            lock_unpoisoned(&active_map).remove(&search_id);
            if cancelled.load(Ordering::SeqCst) {
                return;
            }
            if !errors.is_empty() {
                emit_to_window(
                    &window,
                    "mt::rg::error",
                    json!({ "searchId": search_id, "error": errors.join("\n") }),
                );
            } else {
                emit_to_window(&window, "mt::rg::done", json!({ "searchId": search_id }));
            }
        });

        true
    }
}

fn spawn_hidden(program: &str, args: &[String], cwd: &str) -> Result<Child, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn().map_err(|e| e.to_string())
}

fn kill_pid(pid: u32) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F", "/T"])
            .creation_flags(0x0800_0000)
            .output();
    }
    #[cfg(not(windows))]
    {
        let _ = Command::new("kill").args(["-TERM", &pid.to_string()]).output();
    }
}

fn prepare_globs(globs: Option<&Vec<String>>, project_root: &str) -> Vec<String> {
    let mut output = Vec::new();
    let project_name = Path::new(project_root)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    for raw in globs.into_iter().flatten() {
        let mut pat = raw.replace('\\', "/");
        if pat.is_empty() {
            continue;
        }
        if !project_name.is_empty() && pat == project_name {
            output.push("**/*".to_string());
            continue;
        }
        if !project_name.is_empty() && pat.starts_with(&format!("{}/", project_name)) {
            pat = pat[project_name.len() + 1..].to_string();
        }
        if pat.ends_with('/') {
            pat.pop();
        }
        if !pat.starts_with("**/") {
            pat = format!("**/{}", pat);
        }
        output.push(pat.clone());
        if pat.ends_with("/**") {
            output.push(pat);
        } else {
            output.push(format!("{}/**", pat));
        }
    }
    output
}

fn decode_text_input(val: &Value) -> String {
    if let Some(s) = val.get("text").and_then(|v| v.as_str()) {
        return s.to_string();
    }
    if let Some(b64) = val.get("bytes").and_then(|v| v.as_str()) {
        if let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(b64) {
            return String::from_utf8_lossy(&raw).into_owned();
        }
    }
    String::new()
}

fn byte_to_utf16_offset(s: &str, byte_idx: usize) -> usize {
    let clamped = byte_idx.min(s.len());
    let mut valid_idx = clamped;
    while valid_idx > 0 && !s.is_char_boundary(valid_idx) {
        valid_idx -= 1;
    }
    s[..valid_idx].encode_utf16().count()
}

fn position_from_column(lines: &[&str], column_utf16: usize) -> [usize; 2] {
    let mut current_len = 0usize;
    let mut current_line = 0usize;
    let mut prev_len = 0usize;
    while current_line < lines.len() && column_utf16 >= current_len {
        prev_len = current_len;
        current_len += lines[current_line].encode_utf16().count() + 1;
        current_line += 1;
    }
    if current_line == 0 {
        return [0, 0];
    }
    [current_line - 1, column_utf16.saturating_sub(prev_len)]
}

fn process_submatch(
    start_byte: usize,
    end_byte: usize,
    line_text_full: &str,
    offset_row: usize,
) -> ([[usize; 2]; 2], String) {
    let start_utf16 = byte_to_utf16_offset(line_text_full, start_byte);
    let end_utf16 = byte_to_utf16_offset(line_text_full, end_byte);
    let mut line_parts: Vec<&str> = line_text_full.split('\n').collect();
    let mut start = position_from_column(&line_parts, start_utf16);
    let mut end = position_from_column(&line_parts, end_utf16);

    let drop_front = start[0].min(line_parts.len());
    if drop_front > 0 {
        line_parts.drain(0..drop_front);
    }
    while !line_parts.is_empty() && end[0] < line_parts.len().saturating_sub(1) {
        line_parts.pop();
    }
    start[0] += offset_row;
    end[0] += offset_row;
    let mut joined = line_parts.join("\n");
    if joined.ends_with('\n') {
        joined.pop();
    }
    ([start, end], joined)
}

pub(crate) fn build_text_search_args(
    directory_path: &str,
    pattern: &str,
    options: &RipgrepOptions,
) -> Option<Vec<String>> {
    let is_regexp = options.is_regexp.unwrap_or(false);
    if !is_regexp && pattern.is_empty() {
        return None;
    }

    let mut args = vec!["--json".to_string()];
    let mut text_pattern: Option<String> = None;
    if is_regexp {
        let re_str = if pattern == "--" {
            "\\-\\-".to_string()
        } else {
            pattern.replace("\\/", "/")
        };
        if re_str.contains("\\n") {
            args.push("--multiline".into());
        }
        args.push("--regexp".into());
        args.push(re_str);
    } else {
        args.push("--fixed-strings".into());
        text_pattern = Some(pattern.to_string());
    }

    if options.is_case_sensitive.unwrap_or(false) {
        args.push("--case-sensitive".into());
    } else {
        args.push("--ignore-case".into());
    }
    if options.is_whole_word.unwrap_or(false) {
        args.push("--word-regexp".into());
    }
    if options.follow_symlinks.unwrap_or(false) {
        args.push("--follow".into());
    }
    if let Some(max_size) = &options.max_file_size {
        let s = match max_size {
            Value::String(v) => v.clone(),
            Value::Number(n) => n.to_string(),
            _ => String::new(),
        };
        if !s.is_empty() {
            args.push("--max-filesize".into());
            args.push(s);
        }
    }
    if options.include_hidden.unwrap_or(false) {
        args.push("--hidden".into());
    }
    if options.no_ignore.unwrap_or(false) {
        args.push("--no-ignore".into());
    }
    if let Some(n) = options.leading_context_line_count.filter(|&n| n > 0) {
        args.push("--before-context".into());
        args.push(n.to_string());
    }
    if let Some(n) = options.trailing_context_line_count.filter(|&n| n > 0) {
        args.push("--after-context".into());
        args.push(n.to_string());
    }
    for inc in prepare_globs(options.inclusions.as_ref(), directory_path) {
        args.push("--iglob".into());
        args.push(inc);
    }
    for exc in prepare_globs(options.exclusions.as_ref(), directory_path) {
        args.push("--iglob".into());
        args.push(format!("!{}", exc));
    }
    args.push("--".into());
    if let Some(tp) = text_pattern {
        args.push(tp);
    }
    args.push(directory_path.to_string());
    Some(args)
}

pub(crate) fn build_file_search_args(
    directory_path: &str,
    options: &RipgrepOptions,
) -> Vec<String> {
    let mut args = vec!["--files".to_string()];
    if options.follow_symlinks.unwrap_or(false) {
        args.push("--follow".into());
    }
    if options.include_hidden.unwrap_or(false) {
        args.push("--hidden".into());
    }
    if options.no_ignore.unwrap_or(false) {
        args.push("--no-ignore".into());
    }
    for inc in prepare_globs(options.inclusions.as_ref(), directory_path) {
        args.push("--iglob".into());
        args.push(inc);
    }
    for exc in prepare_globs(options.exclusions.as_ref(), directory_path) {
        args.push("--iglob".into());
        args.push(format!("!{}", exc));
    }
    args.push("--".into());
    args.push(directory_path.to_string());
    args
}

struct FileMatchAccumulator {
    leading_limit: usize,
    trailing_limit: usize,
    file_path: Option<String>,
    matches: Vec<RgMatch>,
    pending_leading: Vec<(usize, String)>,
    last_match_start_idx: Option<usize>,
    last_match_end_line: Option<usize>,
}

impl FileMatchAccumulator {
    fn new(leading_limit: usize, trailing_limit: usize) -> Self {
        Self {
            leading_limit,
            trailing_limit,
            file_path: None,
            matches: Vec::new(),
            pending_leading: Vec::new(),
            last_match_start_idx: None,
            last_match_end_line: None,
        }
    }

    fn reset(&mut self, path: Option<String>) {
        self.file_path = path;
        self.matches.clear();
        self.pending_leading.clear();
        self.last_match_start_idx = None;
        self.last_match_end_line = None;
    }

    fn push_context(&mut self, line_number: usize, raw_text: &str) {
        let text = raw_text.trim_end_matches(['\r', '\n']).to_string();
        if self.trailing_limit > 0 {
            if let (Some(start_idx), Some(end_line)) =
                (self.last_match_start_idx, self.last_match_end_line)
            {
                if line_number > end_line && line_number <= end_line + self.trailing_limit {
                    for m in &mut self.matches[start_idx..] {
                        m.trailing_context_lines.push(Value::String(text.clone()));
                    }
                }
            }
        }
        if self.leading_limit > 0 {
            self.pending_leading.push((line_number, text));
            if self.pending_leading.len() > self.leading_limit {
                let overflow = self.pending_leading.len() - self.leading_limit;
                self.pending_leading.drain(0..overflow);
            }
        }
    }

    fn push_match(&mut self, data: &Value) {
        let line_text_full = decode_text_input(&data["lines"]);
        let line_number = data["line_number"].as_u64().unwrap_or(1) as usize;
        let offset_row = line_number.saturating_sub(1);

        let leading: Vec<Value> = if self.leading_limit > 0 {
            self.pending_leading
                .iter()
                .filter(|(ln, _)| *ln < line_number && line_number - *ln <= self.leading_limit)
                .map(|(_, text)| Value::String(text.clone()))
                .collect()
        } else {
            Vec::new()
        };
        self.pending_leading.clear();

        let start_idx = self.matches.len();
        if let Some(submatches) = data["submatches"].as_array() {
            for sm in submatches {
                let start = sm["start"].as_u64().unwrap_or(0) as usize;
                let end = sm["end"].as_u64().unwrap_or(start as u64) as usize;
                let match_text = decode_text_input(&sm["match"]);
                let (range, line_text) =
                    process_submatch(start, end, &line_text_full, offset_row);
                self.matches.push(RgMatch {
                    match_text,
                    line_text,
                    range,
                    leading_context_lines: leading.clone(),
                    trailing_context_lines: Vec::new(),
                });
            }
        }
        if self.matches.len() > start_idx {
            let extra_lines = line_text_full
                .trim_end_matches(['\r', '\n'])
                .matches('\n')
                .count();
            self.last_match_start_idx = Some(start_idx);
            self.last_match_end_line = Some(line_number + extra_lines);
        }
    }

    fn take_completed(&mut self) -> Option<(String, Vec<RgMatch>)> {
        let path = self.file_path.take()?;
        let matches = std::mem::take(&mut self.matches);
        self.pending_leading.clear();
        self.last_match_start_idx = None;
        self.last_match_end_line = None;
        Some((path, matches))
    }
}

#[allow(clippy::too_many_arguments)]
fn run_text_search(
    window: &tauri::WebviewWindow,
    rg_path: &str,
    search_id: &str,
    directory_path: &str,
    pattern: &str,
    options: &RipgrepOptions,
    cancelled: &Arc<AtomicBool>,
    children: &Arc<Mutex<Vec<u32>>>,
    pending_paths: &mut usize,
) -> Result<(), String> {
    let Some(args) = build_text_search_args(directory_path, pattern, options) else {
        return Ok(());
    };

    let mut child = spawn_hidden(rg_path, &args, directory_path)?;
    lock_unpoisoned(children).push(child.id());

    let stdout = child.stdout.take().ok_or("Missing ripgrep stdout")?;
    let stderr = child.stderr.take();
    let stderr_handle = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut r) = stderr {
            use std::io::Read;
            let _ = r.read_to_string(&mut s);
        }
        s
    });

    let mut acc = FileMatchAccumulator::new(
        options.leading_context_line_count.unwrap_or(0),
        options.trailing_context_line_count.unwrap_or(0),
    );
    let reader = BufReader::new(stdout);
    for line_res in reader.lines() {
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
        let Ok(line) = line_res else {
            break;
        };
        if line.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        match msg.get("type").and_then(|v| v.as_str()) {
            Some("begin") => {
                if let Some(path_obj) = msg.pointer("/data/path") {
                    acc.reset(Some(decode_text_input(path_obj)));
                }
            }
            Some("context") => {
                let data = &msg["data"];
                let line_number = data["line_number"].as_u64().unwrap_or(0) as usize;
                let text = decode_text_input(&data["lines"]);
                acc.push_context(line_number, &text);
            }
            Some("match") => {
                acc.push_match(&msg["data"]);
            }
            Some("end") => {
                if let Some((file_path, matches)) = acc.take_completed() {
                    *pending_paths += 1;
                    emit_to_window(
                        window,
                        "mt::rg::progress",
                        json!({ "searchId": search_id, "num": *pending_paths }),
                    );
                    emit_to_window(
                        window,
                        "mt::rg::match",
                        json!({
                            "searchId": search_id,
                            "payload": {
                                "filePath": file_path,
                                "matches": matches,
                            }
                        }),
                    );
                }
            }
            _ => {}
        }
    }

    let status = child.wait().map_err(|e| e.to_string())?;
    let stderr_text = stderr_handle.join().unwrap_or_default();
    if let Some(code) = status.code() {
        if code > 1 && !cancelled.load(Ordering::SeqCst) {
            return Err(if stderr_text.trim().is_empty() {
                format!("Ripgrep exited with code {}", code)
            } else {
                stderr_text
            });
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_file_search(
    window: &tauri::WebviewWindow,
    rg_path: &str,
    search_id: &str,
    directory_path: &str,
    options: &RipgrepOptions,
    cancelled: &Arc<AtomicBool>,
    children: &Arc<Mutex<Vec<u32>>>,
    pending_paths: &mut usize,
) -> Result<(), String> {
    let args = build_file_search_args(directory_path, options);

    let mut child = spawn_hidden(rg_path, &args, directory_path)?;
    lock_unpoisoned(children).push(child.id());

    let stdout = child.stdout.take().ok_or("Missing ripgrep stdout")?;
    let stderr = child.stderr.take();
    let stderr_handle = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut r) = stderr {
            use std::io::Read;
            let _ = r.read_to_string(&mut s);
        }
        s
    });

    let mut batch: Vec<String> = Vec::with_capacity(FILE_SEARCH_BATCH_SIZE);
    let reader = BufReader::new(stdout);
    for line_res in reader.lines() {
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
        let Ok(line) = line_res else {
            break;
        };
        if line.is_empty() {
            continue;
        }
        *pending_paths += 1;
        batch.push(line);
        if batch.len() >= FILE_SEARCH_BATCH_SIZE {
            let chunk = std::mem::replace(&mut batch, Vec::with_capacity(FILE_SEARCH_BATCH_SIZE));
            emit_to_window(
                window,
                "mt::rg::progress",
                json!({ "searchId": search_id, "num": *pending_paths }),
            );
            emit_to_window(
                window,
                "mt::rg::match",
                json!({ "searchId": search_id, "results": chunk }),
            );
        }
    }

    if !batch.is_empty() && !cancelled.load(Ordering::SeqCst) {
        emit_to_window(
            window,
            "mt::rg::progress",
            json!({ "searchId": search_id, "num": *pending_paths }),
        );
        emit_to_window(
            window,
            "mt::rg::match",
            json!({ "searchId": search_id, "results": batch }),
        );
    }

    let status = child.wait().map_err(|e| e.to_string())?;
    let stderr_text = stderr_handle.join().unwrap_or_default();
    if let Some(code) = status.code() {
        if code > 1 && !cancelled.load(Ordering::SeqCst) {
            return Err(if stderr_text.trim().is_empty() {
                format!("Ripgrep exited with code {}", code)
            } else {
                stderr_text
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_search_args_include_exclusions() {
        let opts = RipgrepOptions {
            inclusions: Some(vec!["*.md".into()]),
            exclusions: Some(vec!["node_modules".into(), "*.tmp".into()]),
            ..Default::default()
        };
        let args = build_file_search_args("/workspace/docs", &opts);
        assert_eq!(args[0], "--files");
        assert!(args.iter().any(|a| a == "!**/*.tmp"));
        assert!(args.iter().any(|a| a == "!**/node_modules"));
    }

    #[test]
    fn text_search_guards_empty_non_regexp_pattern() {
        let opts = RipgrepOptions {
            is_regexp: Some(false),
            ..Default::default()
        };
        assert!(build_text_search_args("/workspace/docs", "", &opts).is_none());
        assert!(build_text_search_args("/workspace/docs", "hello", &opts).is_some());
    }

    #[test]
    fn context_lines_attach_to_leading_and_trailing_matches() {
        let mut acc = FileMatchAccumulator::new(2, 2);
        acc.reset(Some("doc.md".into()));
        acc.push_context(1, "line 1\n");
        acc.push_context(2, "line 2\n");
        acc.push_match(&json!({
            "lines": { "text": "match target\n" },
            "line_number": 3,
            "submatches": [{ "match": { "text": "target" }, "start": 6, "end": 12 }]
        }));
        acc.push_context(4, "after 1\n");
        acc.push_context(5, "after 2\n");

        let (path, matches) = acc.take_completed().unwrap();
        assert_eq!(path, "doc.md");
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].leading_context_lines, vec![json!("line 1"), json!("line 2")]);
        assert_eq!(matches[0].trailing_context_lines, vec![json!("after 1"), json!("after 2")]);
    }
}
