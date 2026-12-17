use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use chrono::Datelike;
use serde::{Deserialize, Serialize};
use crate::cli::CliArgs;
use crate::config;

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub user_data_path: String,
    pub log_path: String,
    pub preferences_path: String,
    pub data_center_path: String,
    pub resources_path: String,
    pub ripgrep_binary: String,
    pub cwd: String,
}

#[derive(Debug, Clone)]
pub struct AppEnvironment {
    pub paths: AppPaths,
    pub debug: bool,
    pub is_dev_mode: bool,
    pub verbose: usize,
    pub safe_mode: bool,
    pub disable_spellcheck: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootPaths {
    pub resources: String,
    pub user_data: String,
    pub cwd: String,
    pub ripgrep_binary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootInfo {
    pub platform: String,
    pub arch: String,
    pub versions: HashMap<String, String>,
    pub env: HashMap<String, String>,
    pub paths: BootPaths,
    pub is_updatable: bool,
    #[serde(rename = "MARKDOWN_INCLUSIONS")]
    pub markdown_inclusions: Vec<String>,
}

fn default_user_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(dir) = dirs::config_dir() {
            return dir.join("MyMark");
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(dir) = dirs::config_dir() {
            return dir.join("MyMark");
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")).join(".mymark")
}

fn resolve_resources_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let candidates = [
                parent.to_path_buf(),
                parent.join("resources"),
                parent.join("_up_"),
                parent.join("../.."),
                parent.join("../../.."),
            ];
            for cand in candidates {
                if cand.join("static").exists()
                    || cand.join("resources/bin/rg.exe").exists()
                    || cand.join("bin/rg.exe").exists()
                {
                    return cand;
                }
            }
            return parent.to_path_buf();
        }
    }
    PathBuf::from(".")
}

pub fn resolve_ripgrep_binary(resources_dir: &Path) -> String {
    if let Ok(override_path) = std::env::var("MARKTEXT_RIPGREP_PATH") {
        if !override_path.trim().is_empty() {
            return override_path;
        }
    }
    let bin_name = if cfg!(windows) { "rg.exe" } else { "rg" };
    let candidates = [
        resources_dir.join("resources").join("bin").join(bin_name),
        resources_dir.join("bin").join(bin_name),
        resources_dir.join(bin_name),
        PathBuf::from("src-tauri/resources/bin").join(bin_name),
        PathBuf::from("packages/desktop/src-tauri/resources/bin").join(bin_name),
    ];
    for candidate in candidates {
        if candidate.is_file() {
            return dunce_or_clean(&candidate);
        }
    }
    bin_name.to_string()
}

fn dunce_or_clean(p: &Path) -> String {
    let s = p.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return stripped.to_string();
        }
    }
    s
}

pub fn setup_environment(args: &CliArgs) -> AppEnvironment {
    let user_data_dir = match &args.user_data_dir {
        Some(custom) if !custom.trim().is_empty() => PathBuf::from(custom),
        _ => default_user_data_dir(),
    };
    let now = chrono::Local::now();
    let log_dir = user_data_dir
        .join("logs")
        .join(format!("{}{}", now.year(), now.month()));
    let resources_dir = resolve_resources_dir();
    let rg_bin = resolve_ripgrep_binary(&resources_dir);
    let cwd = std::env::current_dir()
        .map(|p| dunce_or_clean(&p))
        .unwrap_or_default();

    let paths = AppPaths {
        user_data_path: dunce_or_clean(&user_data_dir),
        log_path: dunce_or_clean(&log_dir),
        preferences_path: dunce_or_clean(&user_data_dir),
        data_center_path: dunce_or_clean(&user_data_dir),
        resources_path: dunce_or_clean(&resources_dir),
        ripgrep_binary: rg_bin,
        cwd,
    };

    let _ = fs::create_dir_all(&paths.user_data_path);
    let _ = fs::create_dir_all(&paths.log_path);

    let is_dev_mode = cfg!(debug_assertions);
    let debug = args.debug || std::env::var_os("MARKTEXT_DEBUG").is_some() || is_dev_mode;

    AppEnvironment {
        paths,
        debug,
        is_dev_mode,
        verbose: args.verbose,
        safe_mode: args.safe,
        disable_spellcheck: args.disable_spellcheck,
    }
}

pub fn build_boot_info(env: &AppEnvironment) -> BootInfo {
    let mut picked_env = HashMap::new();
    for key in [
        "NODE_ENV",
        "APPIMAGE",
        "MARKTEXT_VERSION",
        "MARKTEXT_VERSION_STRING",
        "MARKTEXT_RIPGREP_PATH",
        "PATH",
        "HOME",
    ] {
        if let Ok(val) = std::env::var(key) {
            picked_env.insert(key.to_string(), val);
        }
    }
    picked_env
        .entry("MARKTEXT_VERSION".to_string())
        .or_insert_with(|| env!("CARGO_PKG_VERSION").to_string());
    picked_env
        .entry("MARKTEXT_VERSION_STRING".to_string())
        .or_insert_with(|| format!("v{}", env!("CARGO_PKG_VERSION")));

    let mut versions = HashMap::new();
    versions.insert("tauri".to_string(), "2".to_string());
    versions.insert("app".to_string(), env!("CARGO_PKG_VERSION").to_string());

    let platform = if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        "linux"
    }
    .to_string();

    let arch = if cfg!(target_arch = "x86_64") {
        "x64"
    } else if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        std::env::consts::ARCH
    }
    .to_string();

    BootInfo {
        platform,
        arch,
        versions,
        env: picked_env,
        paths: BootPaths {
            resources: env.paths.resources_path.clone(),
            user_data: env.paths.user_data_path.clone(),
            cwd: env.paths.cwd.clone(),
            ripgrep_binary: env.paths.ripgrep_binary.clone(),
        },
        is_updatable: false,
        markdown_inclusions: config::markdown_inclusions(),
    }
}
