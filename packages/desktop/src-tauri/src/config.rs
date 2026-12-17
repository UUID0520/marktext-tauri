use std::sync::LazyLock;
use regex::Regex;

pub const MARKDOWN_EXTENSIONS: &[&str] = &[
    "markdown", "mdown", "mkdn", "md", "mkd", "mdwn", "mdtxt", "mdtext", "mdx", "text", "txt",
];

pub const IMAGE_EXTENSIONS: &[&str] = &["jpeg", "jpg", "png", "gif", "svg", "webp"];

pub const PANDOC_EXTENSIONS: &[&str] = &[
    "html", "docx", "odt", "latex", "tex", "ltx", "rst", "rest", "org", "wiki", "dokuwiki",
    "textile", "opml", "epub",
];

pub const DANGEROUS_EXECUTABLE_EXTENSIONS: &[&str] = &[
    "exe", "com", "scr", "pif", "cpl", "msi", "msp", "msc", "gadget", "application", "bat",
    "cmd", "js", "jse", "vbs", "vbe", "wsf", "wsh", "ws", "wsc", "hta", "ps1", "ps1xml", "ps2",
    "ps2xml", "psc1", "psc2", "psd1", "psm1", "lnk", "inf", "reg", "scf", "jar", "jnlp",
    "command", "app", "desktop", "appimage", "run",
];

pub const BLACK_LIST: &[&str] = &["$RECYCLE.BIN"];

pub const GITHUB_REPO_URL: &str = "https://github.com/marktext/marktext";

pub const THEME_IDS: &[&str] = &[
    "light",
    "ayu-light",
    "catppuccin-latte",
    "everforest-light",
    "graphite",
    "gruvbox-light",
    "rose-pine-dawn",
    "solarized-light",
    "tokyo-night-light",
    "ulysses",
    "dark",
    "ayu-dark",
    "ayu-mirage",
    "catppuccin-mocha",
    "cyberdream",
    "dracula",
    "everforest-dark",
    "gruvbox-dark",
    "horizon-dark",
    "kanagawa",
    "material-dark",
    "monokai-pro",
    "nightfox",
    "nord",
    "one-dark",
    "oxocarbon-dark",
    "palenight",
    "rose-pine",
    "rose-pine-moon",
    "solarized-dark",
    "synthwave-84",
    "tokyo-night",
    "tokyo-night-storm",
];

pub static LINE_ENDING_REG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:\r\n|\n)").unwrap());

pub static URL_REG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^https?://([a-z0-9\-._~]+\.[a-z]{2,}|[0-9.]+|localhost|\[[a-f0-9.:]+\])(:[0-9]{1,5})?(/[\S]+)?").unwrap()
});

#[cfg(target_os = "macos")]
pub const TITLE_BAR_HEIGHT: i32 = 21;
#[cfg(not(target_os = "macos"))]
pub const TITLE_BAR_HEIGHT: i32 = 32;

pub fn markdown_inclusions() -> Vec<String> {
    MARKDOWN_EXTENSIONS.iter().map(|ext| format!("*.{ext}")).collect()
}

pub fn export_extension(export_type: &str) -> Option<&'static str> {
    match export_type {
        "styledHtml" => Some(".html"),
        "pdf" => Some(".pdf"),
        _ => None,
    }
}

pub fn is_dark_theme_id(theme: Option<&str>) -> bool {
    let Some(t) = theme else {
        return false;
    };
    matches!(
        t,
        "dark"
            | "material-dark"
            | "dracula"
            | "nord"
            | "catppuccin-mocha"
            | "gruvbox-dark"
            | "tokyo-night"
            | "tokyo-night-storm"
            | "solarized-dark"
            | "ayu-dark"
            | "ayu-mirage"
            | "everforest-dark"
            | "rose-pine"
            | "rose-pine-moon"
            | "monokai-pro"
            | "synthwave-84"
            | "horizon-dark"
            | "palenight"
            | "oxocarbon-dark"
            | "kanagawa"
            | "nightfox"
            | "cyberdream"
            | "one-dark"
    )
}

pub fn get_theme_background_color(theme: Option<&str>) -> &'static str {
    if let Some(t) = theme {
        match t {
            "ayu-dark" => return "#0a0e14",
            "ayu-light" => return "#fafafa",
            "ayu-mirage" => return "#1f2430",
            "catppuccin-latte" => return "#eff1f5",
            "catppuccin-mocha" => return "#1e1e2e",
            "cyberdream" => return "#16181a",
            "dark" => return "#282828",
            "dracula" => return "#282a36",
            "everforest-dark" => return "#2d353b",
            "everforest-light" => return "#fdf6e3",
            "graphite" => return "#f7f7f7",
            "gruvbox-dark" => return "#282828",
            "gruvbox-light" => return "#fbf1c7",
            "horizon-dark" => return "#1c1e26",
            "kanagawa" => return "#1f1f28",
            "material-dark" => return "#34393f",
            "monokai-pro" => return "#2d2a2e",
            "nightfox" => return "#192330",
            "nord" => return "#2e3440",
            "one-dark" => return "#282c34",
            "oxocarbon-dark" => return "#161616",
            "palenight" => return "#292d3e",
            "rose-pine" => return "#191724",
            "rose-pine-dawn" => return "#faf4ed",
            "rose-pine-moon" => return "#232136",
            "solarized-dark" => return "#002b36",
            "solarized-light" => return "#fdf6e3",
            "synthwave-84" => return "#262335",
            "tokyo-night" => return "#1a1b26",
            "tokyo-night-light" => return "#d5d6db",
            "tokyo-night-storm" => return "#24283b",
            "ulysses" => return "#f3f3f3",
            _ => {}
        }
    }
    if is_dark_theme_id(theme) {
        "#282828"
    } else {
        "#ffffff"
    }
}

pub fn sanitize_filename(name: Option<&str>) -> String {
    let raw = name.unwrap_or("");
    let cleaned: String = raw
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            _ => ch,
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "Untitled".to_string()
    } else {
        trimmed.to_string()
    }
}
