use std::path::{Path, PathBuf};
use std::process::Command;
use crate::filesystem::is_dangerous_executable_file;
use crate::i18n::{t, t_with};

pub fn extra_path_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(pd) = std::env::var("ProgramData") {
            dirs.push(Path::new(&pd).join("chocolatey").join("bin"));
        }
        if let Ok(up) = std::env::var("USERPROFILE") {
            dirs.push(Path::new(&up).join("scoop").join("shims"));
        }
        if let Ok(la) = std::env::var("LOCALAPPDATA") {
            dirs.push(Path::new(&la).join("Microsoft").join("WinGet").join("Links"));
        }
    }
    #[cfg(not(windows))]
    {
        for p in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
            dirs.push(PathBuf::from(p));
        }
        if let Ok(home) = std::env::var("HOME") {
            dirs.push(Path::new(&home).join(".local").join("share").join("pnpm"));
            dirs.push(Path::new(&home).join(".local").join("bin"));
        }
    }
    dirs
}

pub fn find_executable(command: &str, override_path: Option<&str>, preferred: &[PathBuf]) -> Option<PathBuf> {
    if let Some(ov) = override_path.filter(|s| !s.trim().is_empty()) {
        let p = PathBuf::from(ov);
        if p.is_file() {
            return Some(p);
        }
        return None;
    }

    for cand in preferred {
        if cand.is_file() {
            return Some(cand.clone());
        }
    }

    let trimmed = command.trim();
    if trimmed.is_empty() || trimmed.contains('/') || trimmed.contains('\\') {
        return None;
    }

    let suffixes: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into())
            .split(';')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect()
    } else {
        vec![String::new()]
    };

    let mut search_dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    search_dirs.extend(extra_path_dirs());

    for dir in search_dirs {
        for ext in &suffixes {
            let candidate = dir.join(format!("{}{}", trimmed, ext));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        let exact = dir.join(trimmed);
        if exact.is_file() {
            return Some(exact);
        }
    }
    None
}

pub fn command_exists(name: &str) -> bool {
    find_executable(name, None, &[]).is_some()
}

pub fn open_external(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let op = windows::core::w!("open");
        let target = HSTRING::from(url);
        let res = unsafe { ShellExecuteW(None, op, &target, None, None, SW_SHOWNORMAL) };
        if (res.0 as isize) <= 32 {
            return Err(format!("ShellExecuteW failed ({})", res.0 as isize));
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        Command::new("xdg-open").arg(url).spawn().map(|_| ()).map_err(|e| e.to_string())
    }
}

pub fn open_path(full_path: &str) -> Result<(), String> {
    open_external(full_path)
}

pub fn unsafe_executable_prompt(pathname: &Path) -> (String, String, String, String, String) {
    let title = t("dialog.unsafeFileTitle");
    let file_name = pathname
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let message = t("dialog.unsafeFileMessage");
    let detail = t_with("dialog.unsafeFileDetail", &[("name", file_name)]);
    let open_anyway = t("dialog.openAnyway");
    let cancel = t("dialog.cancel");
    (title, message, detail, open_anyway, cancel)
}

pub fn needs_unsafe_executable_confirm(pathname: &Path) -> bool {
    is_dangerous_executable_file(&pathname.to_string_lossy())
}

pub fn show_item_in_folder(full_path: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let cleaned = crate::filesystem::clean_path_string(Path::new(full_path));
        let normalized = cleaned.replace('/', "\\").replace('"', "");
        let raw = format!("/select,\"{}\"", normalized);
        Command::new("explorer.exe")
            .raw_arg(raw)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .args(["-R", full_path])
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let parent = Path::new(full_path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| full_path.to_string());
        Command::new("xdg-open")
            .arg(parent)
            .spawn()
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

pub fn add_recent_document_os(file_path: &str) {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::Win32::UI::Shell::{SHAddToRecentDocs, SHARD_PATHW};
        let wide = HSTRING::from(file_path);
        unsafe {
            SHAddToRecentDocs(SHARD_PATHW.0 as u32, Some(wide.as_ptr() as *const _));
        }
    }
    #[cfg(not(windows))]
    {
        let _ = file_path;
    }
}

pub fn clear_recent_documents_os() {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Shell::{SHAddToRecentDocs, SHARD_PIDL};
        unsafe {
            SHAddToRecentDocs(SHARD_PIDL.0 as u32, None);
        }
    }
}
