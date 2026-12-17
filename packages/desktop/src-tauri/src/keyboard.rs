use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use serde::{Deserialize, Serialize};
use crate::preferences::atomic_write_string;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyboardLayoutInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyCharacters {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_shift: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_alt_gr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with_shift_alt_gr: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyboardInfo {
    pub layout: KeyboardLayoutInfo,
    pub keymap: BTreeMap<String, KeyCharacters>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrefKeybindingsPayload {
    pub default_keybindings: HashMap<String, String>,
    pub user_keybindings: HashMap<String, String>,
}

#[cfg(windows)]
fn translate_vk(vk: u32, scan_code: u32, hkl: windows::Win32::UI::Input::KeyboardAndMouse::HKL, shift: bool, alt_gr: bool) -> Option<String> {
    use windows::Win32::UI::Input::KeyboardAndMouse::ToUnicodeEx;
    let mut state = [0u8; 256];
    if shift {
        state[0x10] = 0x80; // VK_SHIFT
    }
    if alt_gr {
        state[0x11] = 0x80; // VK_CONTROL
        state[0x12] = 0x80; // VK_MENU
    }
    let mut buf = [0u16; 8];
    // Bit 2 (0x4) in wFlags prevents mutating active kernel dead-key state on Windows 10+.
    let count = unsafe { ToUnicodeEx(vk, scan_code, &state, &mut buf, 0x4, Some(hkl)) };
    if count == 0 {
        return None;
    }
    let len = count.unsigned_abs() as usize;
    let len = len.min(buf.len());
    let text = String::from_utf16_lossy(&buf[..len]);
    let ch = text.chars().next()?;
    if ch.is_control() && ch != ' ' {
        return None;
    }
    Some(text)
}

#[cfg(windows)]
pub fn get_keyboard_info() -> KeyboardInfo {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetKeyboardLayout, GetKeyboardLayoutNameW, MapVirtualKeyExW, MAPVK_VSC_TO_VK_EX,
    };

    let hkl = unsafe { GetKeyboardLayout(0) };
    let mut klid_buf = [0u16; 9];
    let ok = unsafe { GetKeyboardLayoutNameW(&mut klid_buf) }.is_ok();
    let klid = if ok {
        let end = klid_buf.iter().position(|&c| c == 0).unwrap_or(klid_buf.len());
        String::from_utf16_lossy(&klid_buf[..end])
    } else {
        "00000409".to_string()
    };

    let mut keymap = BTreeMap::new();
    const SCANCODES: &[(u32, &str)] = &[
        (0x1E, "KeyA"), (0x30, "KeyB"), (0x2E, "KeyC"), (0x20, "KeyD"),
        (0x12, "KeyE"), (0x21, "KeyF"), (0x22, "KeyG"), (0x23, "KeyH"),
        (0x17, "KeyI"), (0x24, "KeyJ"), (0x25, "KeyK"), (0x26, "KeyL"),
        (0x32, "KeyM"), (0x31, "KeyN"), (0x18, "KeyO"), (0x19, "KeyP"),
        (0x10, "KeyQ"), (0x13, "KeyR"), (0x1F, "KeyS"), (0x14, "KeyT"),
        (0x16, "KeyU"), (0x2F, "KeyV"), (0x11, "KeyW"), (0x2D, "KeyX"),
        (0x15, "KeyY"), (0x2C, "KeyZ"),
        (0x02, "Digit1"), (0x03, "Digit2"), (0x04, "Digit3"), (0x05, "Digit4"),
        (0x06, "Digit5"), (0x07, "Digit6"), (0x08, "Digit7"), (0x09, "Digit8"),
        (0x0A, "Digit9"), (0x0B, "Digit0"),
        (0x39, "Space"), (0x0C, "Minus"), (0x0D, "Equal"),
        (0x1A, "BracketLeft"), (0x1B, "BracketRight"), (0x2B, "Backslash"),
        (0x27, "Semicolon"), (0x28, "Quote"), (0x29, "Backquote"),
        (0x33, "Comma"), (0x34, "Period"), (0x35, "Slash"),
        (0x56, "IntlBackslash"),
        (0xE035, "NumpadDivide"), (0x37, "NumpadMultiply"),
        (0x4A, "NumpadSubtract"), (0x4E, "NumpadAdd"),
        (0x4F, "Numpad1"), (0x50, "Numpad2"), (0x51, "Numpad3"),
        (0x4B, "Numpad4"), (0x4C, "Numpad5"), (0x4D, "Numpad6"),
        (0x47, "Numpad7"), (0x48, "Numpad8"), (0x49, "Numpad9"),
        (0x52, "Numpad0"), (0x53, "NumpadDecimal"),
    ];

    for &(sc, code) in SCANCODES {
        let vk = unsafe { MapVirtualKeyExW(sc, MAPVK_VSC_TO_VK_EX, Some(hkl)) };
        if vk == 0 {
            continue;
        }
        let value = translate_vk(vk, sc & 0xFF, hkl, false, false);
        let with_shift = translate_vk(vk, sc & 0xFF, hkl, true, false);
        let with_alt_gr = translate_vk(vk, sc & 0xFF, hkl, false, true);
        let with_shift_alt_gr = translate_vk(vk, sc & 0xFF, hkl, true, true);
        keymap.insert(
            code.to_string(),
            KeyCharacters {
                value,
                with_shift,
                with_alt_gr,
                with_shift_alt_gr,
            },
        );
    }

    KeyboardInfo {
        layout: KeyboardLayoutInfo {
            name: Some(klid.clone()),
            layout: Some(klid.clone()),
            id: Some(klid),
        },
        keymap,
    }
}

#[cfg(not(windows))]
pub fn get_keyboard_info() -> KeyboardInfo {
    let mut keymap = BTreeMap::new();
    for ch in b'a'..=b'z' {
        let lower = (ch as char).to_string();
        let upper = (ch as char).to_ascii_uppercase().to_string();
        keymap.insert(
            format!("Key{}", upper),
            KeyCharacters {
                value: Some(lower),
                with_shift: Some(upper),
                with_alt_gr: None,
                with_shift_alt_gr: None,
            },
        );
    }
    for d in b'0'..=b'9' {
        let c = (d as char).to_string();
        keymap.insert(
            format!("Digit{}", c),
            KeyCharacters {
                value: Some(c),
                ..Default::default()
            },
        );
    }
    KeyboardInfo {
        layout: KeyboardLayoutInfo {
            name: Some("us".into()),
            layout: Some("us".into()),
            id: Some("us".into()),
        },
        keymap,
    }
}

fn default_bindings_list() -> Vec<(&'static str, &'static str)> {
    if cfg!(target_os = "macos") {
        vec![
            ("mt.hide", "Command+H"),
            ("mt.hide-others", "Command+Option+H"),
            ("file.preferences", "Command+,"),
            ("file.new-window", "Command+N"),
            ("file.new-tab", "Command+T"),
            ("file.open-file", "Command+O"),
            ("file.open-folder", "Command+Shift+O"),
            ("file.save", "Command+S"),
            ("file.save-as", "Command+Shift+S"),
            ("file.move-file", ""),
            ("file.rename-file", ""),
            ("file.print", ""),
            ("file.close-tab", "Command+W"),
            ("file.close-window", "Command+Shift+W"),
            ("file.quit", "Command+Q"),
            ("file.export-file.pdf", "Ctrl+Alt+E"),
            ("edit.undo", "Command+Z"),
            ("edit.redo", "Command+Shift+Z"),
            ("edit.cut", "Command+X"),
            ("edit.copy", "Command+C"),
            ("edit.paste", "Command+V"),
            ("edit.copy-as-rich", "Command+Shift+C"),
            ("edit.copy-as-html", ""),
            ("edit.paste-as-plaintext", "Command+Shift+V"),
            ("edit.select-all", "Command+A"),
            ("edit.duplicate", "Shift+Command+E"),
            ("edit.create-paragraph", "Shift+Command+N"),
            ("edit.delete-paragraph", "Shift+Command+D"),
            ("edit.find", "Command+F"),
            ("edit.find-next", "Cmd+G"),
            ("edit.find-previous", "Cmd+Shift+G"),
            ("edit.replace", "Command+Option+F"),
            ("edit.find-in-folder", "Shift+Command+F"),
            ("edit.screenshot", "Command+Option+A"),
            ("paragraph.heading-1", "Command+1"),
            ("paragraph.heading-2", "Command+2"),
            ("paragraph.heading-3", "Command+3"),
            ("paragraph.heading-4", "Command+4"),
            ("paragraph.heading-5", "Command+5"),
            ("paragraph.heading-6", "Command+6"),
            ("paragraph.upgrade-heading", "Command+="),
            ("paragraph.degrade-heading", "Command+-"),
            ("paragraph.table", "Command+Shift+T"),
            ("paragraph.code-fence", "Command+Option+C"),
            ("paragraph.quote-block", "Command+Option+Q"),
            ("paragraph.math-formula", "Command+Option+M"),
            ("paragraph.html-block", "Command+Option+J"),
            ("paragraph.order-list", "Command+Option+O"),
            ("paragraph.bullet-list", "Command+Option+U"),
            ("paragraph.task-list", "Command+Option+X"),
            ("paragraph.loose-list-item", "Command+Option+L"),
            ("paragraph.paragraph", "Command+0"),
            ("paragraph.horizontal-line", "Command+Option+-"),
            ("paragraph.front-matter", "Command+Option+Y"),
            ("format.strong", "Command+B"),
            ("format.emphasis", "Command+I"),
            ("format.underline", "Command+U"),
            ("format.superscript", ""),
            ("format.subscript", ""),
            ("format.highlight", "Shift+Command+H"),
            ("format.inline-code", "Control+Command+C"),
            ("format.inline-math", "Shift+Command+M"),
            ("format.strike", "Command+D"),
            ("format.hyperlink", "Command+L"),
            ("format.image", "Command+Shift+I"),
            ("format.clear-format", "Shift+Command+R"),
            ("window.minimize", "Command+M"),
            ("window.toggle-always-on-top", ""),
            ("window.zoomIn", ""),
            ("window.resetZoom", ""),
            ("window.zoomOut", ""),
            ("window.toggle-full-screen", "Ctrl+Command+F"),
            ("view.read-only-mode", "Command+Control+R"),
            ("view.command-palette", "Command+Shift+P"),
            ("view.source-code-mode", "Command+Option+S"),
            ("view.typewriter-mode", "Command+Option+T"),
            ("view.focus-mode", "Command+Shift+J"),
            ("view.toggle-sidebar", "Command+J"),
            ("view.toggle-toc", "Command+K"),
            ("view.toggle-tabbar", "Command+Option+B"),
            ("view.toggle-dev-tools", "Command+Option+I"),
            ("view.dev-reload", "Command+Option+R"),
            ("view.reload-images", "Command+R"),
            ("tabs.cycleForward", "Ctrl+Tab"),
            ("tabs.cycleBackward", "Ctrl+Shift+Tab"),
            ("tabs.switchToLeft", "Command+PageUp"),
            ("tabs.switchToRight", "Command+PageDown"),
            ("tabs.switchToFirst", "Ctrl+1"),
            ("tabs.switchToSecond", "Ctrl+2"),
            ("tabs.switchToThird", "Ctrl+3"),
            ("tabs.switchToFourth", "Ctrl+4"),
            ("tabs.switchToFifth", "Ctrl+5"),
            ("tabs.switchToSixth", "Ctrl+6"),
            ("tabs.switchToSeventh", "Ctrl+7"),
            ("tabs.switchToEighth", "Ctrl+8"),
            ("tabs.switchToNinth", "Ctrl+9"),
            ("tabs.switchToTenth", "Ctrl+0"),
            ("file.quick-open", "Command+P"),
            ("file.quick-open-recent", "Control+R"),
        ]
    } else if cfg!(target_os = "linux") {
        vec![
            ("mt.hide", ""),
            ("mt.hide-others", ""),
            ("file.new-window", "Ctrl+N"),
            ("file.new-tab", "Ctrl+T"),
            ("file.open-file", "Ctrl+O"),
            ("file.open-folder", "Ctrl+Shift+O"),
            ("file.save", "Ctrl+S"),
            ("file.save-as", "Ctrl+Shift+S"),
            ("file.move-file", ""),
            ("file.rename-file", ""),
            ("file.print", ""),
            ("file.preferences", "Ctrl+,"),
            ("file.close-tab", "Ctrl+W"),
            ("file.close-window", "Ctrl+Shift+W"),
            ("file.quit", "Ctrl+Q"),
            ("file.export-file.pdf", "Ctrl+Alt+E"),
            ("edit.undo", "Ctrl+Z"),
            ("edit.redo", "Ctrl+Shift+Z"),
            ("edit.cut", "Ctrl+X"),
            ("edit.copy", "Ctrl+C"),
            ("edit.paste", "Ctrl+V"),
            ("edit.copy-as-rich", "Ctrl+Shift+C"),
            ("edit.copy-as-html", ""),
            ("edit.paste-as-plaintext", "Ctrl+Shift+V"),
            ("edit.select-all", "Ctrl+A"),
            ("edit.duplicate", "Ctrl+Shift+E"),
            ("edit.create-paragraph", "Ctrl+Shift+N"),
            ("edit.delete-paragraph", "Ctrl+Shift+D"),
            ("edit.find", "Ctrl+F"),
            ("edit.find-next", "F3"),
            ("edit.find-previous", "Shift+F3"),
            ("edit.replace", "Ctrl+R"),
            ("edit.find-in-folder", "Ctrl+Shift+F"),
            ("edit.screenshot", ""),
            ("paragraph.heading-1", "Ctrl+Alt+1"),
            ("paragraph.heading-2", "Ctrl+Alt+2"),
            ("paragraph.heading-3", "Ctrl+Alt+3"),
            ("paragraph.heading-4", "Ctrl+Alt+4"),
            ("paragraph.heading-5", "Ctrl+Alt+5"),
            ("paragraph.heading-6", "Ctrl+Alt+6"),
            ("paragraph.upgrade-heading", "Ctrl+Plus"),
            ("paragraph.degrade-heading", "Ctrl+-"),
            ("paragraph.table", "Ctrl+Shift+T"),
            ("paragraph.code-fence", "Ctrl+Shift+K"),
            ("paragraph.quote-block", "Ctrl+Shift+Q"),
            ("paragraph.math-formula", "Ctrl+Alt+M"),
            ("paragraph.html-block", "Ctrl+Alt+H"),
            ("paragraph.order-list", "Ctrl+G"),
            ("paragraph.bullet-list", "Ctrl+H"),
            ("paragraph.task-list", "Ctrl+Shift+X"),
            ("paragraph.loose-list-item", "Ctrl+Shift+L"),
            ("paragraph.paragraph", "Ctrl+Shift+0"),
            ("paragraph.horizontal-line", "Ctrl+_"),
            ("paragraph.front-matter", "Ctrl+Shift+Y"),
            ("format.strong", "Ctrl+B"),
            ("format.emphasis", "Ctrl+I"),
            ("format.underline", "Ctrl+U"),
            ("format.superscript", ""),
            ("format.subscript", ""),
            ("format.highlight", "Ctrl+Shift+H"),
            ("format.inline-code", "Ctrl+Y"),
            ("format.inline-math", "Ctrl+Shift+M"),
            ("format.strike", "Ctrl+D"),
            ("format.hyperlink", "Ctrl+L"),
            ("format.image", "Ctrl+Shift+I"),
            ("format.clear-format", "Ctrl+Shift+R"),
            ("window.minimize", "Ctrl+M"),
            ("window.toggle-always-on-top", ""),
            ("window.zoomIn", ""),
            ("window.resetZoom", ""),
            ("window.zoomOut", ""),
            ("window.toggle-full-screen", "F11"),
            ("view.read-only-mode", "Ctrl+Alt+R"),
            ("view.command-palette", "Ctrl+Shift+P"),
            ("view.source-code-mode", "Ctrl+E"),
            ("view.typewriter-mode", "Ctrl+Shift+G"),
            ("view.focus-mode", "Ctrl+Shift+J"),
            ("view.toggle-sidebar", "Ctrl+J"),
            ("view.toggle-toc", "Ctrl+K"),
            ("view.toggle-tabbar", "Ctrl+Shift+B"),
            ("view.toggle-dev-tools", "Ctrl+Alt+I"),
            ("view.dev-reload", "Ctrl+F5"),
            ("view.reload-images", "F5"),
            ("tabs.cycleForward", "Ctrl+Tab"),
            ("tabs.cycleBackward", "Ctrl+Shift+Tab"),
            ("tabs.switchToLeft", "Ctrl+PageUp"),
            ("tabs.switchToRight", "Ctrl+PageDown"),
            ("tabs.switchToFirst", "Ctrl+1"),
            ("tabs.switchToSecond", "Ctrl+2"),
            ("tabs.switchToThird", "Ctrl+3"),
            ("tabs.switchToFourth", "Ctrl+4"),
            ("tabs.switchToFifth", "Ctrl+5"),
            ("tabs.switchToSixth", "Ctrl+6"),
            ("tabs.switchToSeventh", "Ctrl+7"),
            ("tabs.switchToEighth", "Ctrl+8"),
            ("tabs.switchToNinth", "Ctrl+9"),
            ("tabs.switchToTenth", "Ctrl+0"),
            ("file.quick-open", "Ctrl+P"),
            ("file.quick-open-recent", ""),
        ]
    } else {
        vec![
            ("mt.hide", ""),
            ("mt.hide-others", ""),
            ("file.new-window", "Ctrl+N"),
            ("file.new-tab", "Ctrl+T"),
            ("file.open-file", "Ctrl+O"),
            ("file.open-folder", "Ctrl+Shift+O"),
            ("file.save", "Ctrl+S"),
            ("file.save-as", "Ctrl+Shift+S"),
            ("file.move-file", ""),
            ("file.rename-file", ""),
            ("file.print", ""),
            ("file.preferences", "Ctrl+,"),
            ("file.close-tab", "Ctrl+W"),
            ("file.close-window", "Ctrl+Shift+W"),
            ("file.quit", "Ctrl+Q"),
            ("file.export-file.pdf", "Ctrl+Alt+E"),
            ("edit.undo", "Ctrl+Z"),
            ("edit.redo", "Ctrl+Y"),
            ("edit.cut", "Ctrl+X"),
            ("edit.copy", "Ctrl+C"),
            ("edit.paste", "Ctrl+V"),
            ("edit.copy-as-rich", "Ctrl+Shift+C"),
            ("edit.copy-as-html", ""),
            ("edit.paste-as-plaintext", "Ctrl+Shift+V"),
            ("edit.select-all", "Ctrl+A"),
            ("edit.duplicate", "Ctrl+Alt+D"),
            ("edit.create-paragraph", "Ctrl+Shift+N"),
            ("edit.delete-paragraph", "Ctrl+Shift+D"),
            ("edit.find", "Ctrl+F"),
            ("edit.find-next", "F3"),
            ("edit.find-previous", "Shift+F3"),
            ("edit.replace", "Ctrl+R"),
            ("edit.find-in-folder", "Ctrl+Shift+F"),
            ("edit.screenshot", ""),
            ("paragraph.heading-1", ""),
            ("paragraph.heading-2", ""),
            ("paragraph.heading-3", ""),
            ("paragraph.heading-4", ""),
            ("paragraph.heading-5", ""),
            ("paragraph.heading-6", ""),
            ("paragraph.upgrade-heading", "Ctrl+Plus"),
            ("paragraph.degrade-heading", "Ctrl+-"),
            ("paragraph.table", "Ctrl+Shift+T"),
            ("paragraph.code-fence", "Ctrl+Shift+K"),
            ("paragraph.quote-block", "Ctrl+Shift+Q"),
            ("paragraph.math-formula", "Ctrl+Alt+N"),
            ("paragraph.html-block", "Ctrl+Alt+H"),
            ("paragraph.order-list", "Ctrl+G"),
            ("paragraph.bullet-list", "Ctrl+H"),
            ("paragraph.task-list", "Ctrl+Alt+X"),
            ("paragraph.loose-list-item", "Ctrl+Alt+L"),
            ("paragraph.paragraph", "Ctrl+Shift+0"),
            ("paragraph.horizontal-line", "Ctrl+Shift+U"),
            ("paragraph.front-matter", "Ctrl+Alt+Y"),
            ("format.strong", "Ctrl+B"),
            ("format.emphasis", "Ctrl+I"),
            ("format.underline", "Ctrl+U"),
            ("format.superscript", ""),
            ("format.subscript", ""),
            ("format.highlight", "Ctrl+Shift+H"),
            ("format.inline-code", "Ctrl+`"),
            ("format.inline-math", "Ctrl+Shift+M"),
            ("format.strike", "Ctrl+D"),
            ("format.hyperlink", "Ctrl+L"),
            ("format.image", "Ctrl+Shift+I"),
            ("format.clear-format", "Ctrl+Shift+R"),
            ("window.minimize", "Ctrl+M"),
            ("window.toggle-always-on-top", ""),
            ("window.zoomIn", ""),
            ("window.resetZoom", ""),
            ("window.zoomOut", ""),
            ("window.toggle-full-screen", "F11"),
            ("view.read-only-mode", "Ctrl+Alt+R"),
            ("view.command-palette", "Ctrl+Shift+P"),
            ("view.source-code-mode", "Ctrl+E"),
            ("view.typewriter-mode", "Ctrl+Shift+G"),
            ("view.focus-mode", "Ctrl+Shift+J"),
            ("view.toggle-sidebar", "Ctrl+J"),
            ("view.toggle-toc", "Ctrl+K"),
            ("view.toggle-tabbar", "Ctrl+Shift+B"),
            ("view.toggle-dev-tools", "Ctrl+Alt+I"),
            ("view.dev-reload", "Ctrl+F5"),
            ("view.reload-images", "F5"),
            ("tabs.cycleForward", "Ctrl+Tab"),
            ("tabs.cycleBackward", "Ctrl+Shift+Tab"),
            ("tabs.switchToLeft", "Ctrl+PageUp"),
            ("tabs.switchToRight", "Ctrl+PageDown"),
            ("tabs.switchToFirst", "Ctrl+1"),
            ("tabs.switchToSecond", "Ctrl+2"),
            ("tabs.switchToThird", "Ctrl+3"),
            ("tabs.switchToFourth", "Ctrl+4"),
            ("tabs.switchToFifth", "Ctrl+5"),
            ("tabs.switchToSixth", "Ctrl+6"),
            ("tabs.switchToSeventh", "Ctrl+7"),
            ("tabs.switchToEighth", "Ctrl+8"),
            ("tabs.switchToNinth", "Ctrl+9"),
            ("tabs.switchToTenth", "Ctrl+0"),
            ("file.quick-open", "Ctrl+P"),
            ("file.quick-open-recent", ""),
        ]
    }
}

fn normalize_accelerator_key(accel: &str) -> String {
    let mut mods: Vec<&'static str> = Vec::new();
    let mut key = String::new();
    for raw in accel.split('+') {
        let part = raw.trim();
        match part.to_ascii_lowercase().as_str() {
            "commandorcontrol" | "cmdorctrl" => {
                mods.push(if cfg!(target_os = "macos") { "command" } else { "control" });
            }
            "ctrl" | "control" => mods.push("control"),
            "cmd" | "command" | "super" | "meta" => mods.push("command"),
            "alt" | "option" => mods.push("alt"),
            "altgr" => mods.push("altgr"),
            "shift" => mods.push("shift"),
            other => key = other.to_string(),
        }
    }
    mods.sort_unstable();
    mods.dedup();
    format!("{}+{}", mods.join("+"), key)
}

pub fn is_valid_accelerator(accel: &str) -> bool {
    if accel.is_empty() {
        return false;
    }
    let parts: Vec<&str> = accel.split('+').map(|s| s.trim()).collect();
    if parts.is_empty() || parts.iter().any(|p| p.is_empty()) {
        return false;
    }
    let mut has_key = false;
    for part in parts {
        match part.to_ascii_lowercase().as_str() {
            "command" | "cmd" | "control" | "ctrl" | "commandorcontrol" | "cmdorctrl" | "alt"
            | "option" | "altgr" | "shift" | "super" | "meta" => {}
            _ => {
                if has_key {
                    return false;
                }
                has_key = true;
            }
        }
    }
    has_key
}

struct KeybindingsInner {
    defaults: HashMap<String, String>,
    user_keybindings: HashMap<String, String>,
    keys: HashMap<String, String>,
}

pub struct KeybindingsManager {
    config_path: PathBuf,
    safe_mode: bool,
    inner: RwLock<KeybindingsInner>,
}

impl KeybindingsManager {
    pub fn new(user_data_path: &str, safe_mode: bool) -> Self {
        let config_path = Path::new(user_data_path).join("keybindings.json");
        let defaults: HashMap<String, String> = default_bindings_list()
            .into_iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let manager = Self {
            config_path,
            safe_mode,
            inner: RwLock::new(KeybindingsInner {
                defaults: defaults.clone(),
                user_keybindings: HashMap::new(),
                keys: defaults,
            }),
        };
        manager.load_local_keybindings();
        manager
    }

    fn load_local_keybindings(&self) {
        if self.safe_mode || !self.config_path.is_file() {
            return;
        }
        let Ok(content) = fs::read_to_string(&self.config_path) else {
            return;
        };
        let Ok(serde_json::Value::Object(raw_obj)) = serde_json::from_str::<serde_json::Value>(&content) else {
            log::warn!("Invalid keybinding configuration: failed to parse keybindings.json.");
            return;
        };

        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let mut user_accels = HashMap::new();
        for (key, val) in raw_obj {
            if guard.defaults.contains_key(&key) {
                if let Some(accel) = val.as_str() {
                    if accel.is_empty() || is_valid_accelerator(accel) {
                        user_accels.insert(key, accel.to_string());
                    } else {
                        log::warn!("\"{}\" is not a valid accelerator.", accel);
                    }
                }
            }
        }

        let mut seen = HashSet::new();
        for (key, val) in &user_accels {
            if !val.is_empty() {
                let norm = normalize_accelerator_key(val);
                if !seen.insert(norm) {
                    log::error!(
                        "Invalid keybindings.json configuration: Duplicate value for \"{}\"!",
                        key
                    );
                    return;
                }
            }
        }

        if user_accels.is_empty() {
            return;
        }

        let mut accelerators = guard.defaults.clone();
        let entries: Vec<(String, String)> = user_accels
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (user_key, user_val) in entries {
            if !user_val.is_empty() {
                let user_norm = normalize_accelerator_key(&user_val);
                let matched_key = accelerators
                    .iter()
                    .find(|(_, v)| !v.is_empty() && normalize_accelerator_key(v) == user_norm)
                    .map(|(k, _)| k.clone());
                if let Some(conflict_key) = matched_key {
                    accelerators.insert(conflict_key.clone(), String::new());
                    user_accels.entry(conflict_key).or_insert_with(String::new);
                }
            }
            accelerators.insert(user_key, user_val);
        }
        guard.keys = accelerators;
        guard.user_keybindings = user_accels;
    }

    pub fn get_accelerator(&self, id: &str) -> Option<String> {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard.keys.get(id).filter(|v| !v.is_empty()).cloned()
    }

    pub fn get_all_keys(&self) -> HashMap<String, String> {
        self.inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .keys
            .clone()
    }

    pub fn get_pref_keybindings(&self) -> PrefKeybindingsPayload {
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        PrefKeybindingsPayload {
            default_keybindings: guard.defaults.clone(),
            user_keybindings: guard.user_keybindings.clone(),
        }
    }

    pub fn set_user_keybindings(&self, user: HashMap<String, String>) -> bool {
        let json_text = match serde_json::to_string_pretty(&user) {
            Ok(s) => s,
            Err(_) => return false,
        };
        if atomic_write_string(&self.config_path, &json_text).is_err() {
            return false;
        }
        {
            let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
            guard.keys = guard.defaults.clone();
            guard.user_keybindings.clear();
        }
        self.load_local_keybindings();
        true
    }

    pub fn ensure_config_file(&self) -> PathBuf {
        if !self.config_path.is_file() {
            let _ = atomic_write_string(&self.config_path, "{\n\n\n}\n");
        }
        self.config_path.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accelerator_validation_and_normalization() {
        assert!(is_valid_accelerator("Ctrl+S"));
        assert!(is_valid_accelerator("Ctrl+Shift+O"));
        assert!(is_valid_accelerator("F11"));
        assert!(is_valid_accelerator("CommandOrControl+B"));

        assert!(!is_valid_accelerator(""));
        assert!(!is_valid_accelerator("Ctrl+"));
        assert!(!is_valid_accelerator("+S"));
        assert!(!is_valid_accelerator("Ctrl+A+B"));
        assert!(!is_valid_accelerator("Ctrl+Shift"));

        assert_eq!(
            normalize_accelerator_key("Shift+Control+S"),
            normalize_accelerator_key("Ctrl+Shift+S")
        );
        assert_eq!(normalize_accelerator_key("Ctrl+S"), "control+s");
    }

    #[test]
    fn keybindings_manager_overrides_resolves_conflicts_and_honors_safe_mode() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_string_lossy().into_owned();

        let mgr = KeybindingsManager::new(&dir, false);
        assert_eq!(mgr.get_accelerator("file.save").as_deref(), Some("Ctrl+S"));

        // Assign Ctrl+O (currently file.open-file) to file.save and verify conflict unbinding.
        let mut custom = HashMap::new();
        custom.insert("file.save".into(), "Ctrl+O".into());
        assert!(mgr.set_user_keybindings(custom));
        assert_eq!(mgr.get_accelerator("file.save").as_deref(), Some("Ctrl+O"));
        assert_eq!(mgr.get_accelerator("file.open-file"), None);

        let prefs = mgr.get_pref_keybindings();
        assert_eq!(prefs.default_keybindings.get("file.save").map(String::as_str), Some("Ctrl+S"));
        assert_eq!(prefs.user_keybindings.get("file.save").map(String::as_str), Some("Ctrl+O"));
        assert_eq!(prefs.user_keybindings.get("file.open-file").map(String::as_str), Some(""));

        let safe_mgr = KeybindingsManager::new(&dir, true);
        assert_eq!(safe_mgr.get_accelerator("file.save").as_deref(), Some("Ctrl+S"));
        assert_eq!(safe_mgr.get_accelerator("file.open-file").as_deref(), Some("Ctrl+O"));
    }

    #[test]
    fn keybindings_manager_rejects_duplicate_user_accelerators_and_creates_config() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_string_lossy().into_owned();
        fs::write(
            temp.path().join("keybindings.json"),
            r#"{"file.save": "Ctrl+Alt+Z", "file.open-file": "Ctrl+Alt+Z"}"#,
        )
        .unwrap();

        let mgr = KeybindingsManager::new(&dir, false);
        // Duplicate user bindings leave defaults intact.
        assert_eq!(mgr.get_accelerator("file.save").as_deref(), Some("Ctrl+S"));

        let temp2 = tempfile::tempdir().unwrap();
        let mgr2 = KeybindingsManager::new(&temp2.path().to_string_lossy(), false);
        let cfg = mgr2.ensure_config_file();
        assert!(cfg.is_file());
        let raw = fs::read_to_string(cfg).unwrap();
        assert!(serde_json::from_str::<serde_json::Value>(&raw).is_ok());
    }
}
