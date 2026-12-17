use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use serde::Deserialize;
use tauri::menu::{
    CheckMenuItem, ContextMenu, Menu, MenuItem, PredefinedMenuItem, Submenu, SubmenuBuilder,
};
use tauri::{AppHandle, LogicalPosition, Manager, Position, WebviewWindow, Wry};
use crate::i18n::t;
use crate::keyboard::KeybindingsManager;
use crate::lock_unpoisoned;
use crate::pandoc::PANDOC_EXPORT_FORMATS;
use crate::preferences::PreferencesStore;
use crate::recent_documents::{RecentDocument, RecentDocumentsStore};
use crate::shell_ops::{add_recent_document_os, clear_recent_documents_os};

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SelectionFormatState {
    pub formats: Option<HashMap<String, bool>>,
    #[serde(default)]
    pub selection: serde_json::Value,
    #[serde(default)]
    pub affiliation: serde_json::Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MenuTemplateItem {
    pub id: Option<String>,
    pub label: Option<String>,
    #[serde(rename = "type")]
    pub item_type: Option<String>,
    pub accelerator: Option<String>,
    pub enabled: Option<bool>,
    pub visible: Option<bool>,
    pub checked: Option<bool>,
    pub role: Option<String>,
    pub submenu: Option<Vec<MenuTemplateItem>>,
}

#[derive(Debug, Clone, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct MenuPopupPosition {
    pub x: Option<f64>,
    pub y: Option<f64>,
}

const READING_MODE_IDS: &[&str] = &[
    "saveMenuItem",
    "saveAsMenuItem",
    "moveToMenuItem",
    "file.rename-file",
    "convertToMenuItem",
    "importMenuItem",
    "undoMenuItem",
    "redoMenuItem",
    "cutMenuItem",
    "pasteMenuItem",
    "pasteAsPlainTextMenuItem",
    "duplicateMenuItem",
    "createParagraphMenuItem",
    "deleteParagraphMenuItem",
    "replaceMenuItem",
    "screenshotMenuItem",
    "lineEndingMenuItem",
    "paragraphMenu",
    "formatMenu",
    "sourceCodeModeMenuItem",
    "typewriterModeMenuItem",
    "focusModeMenuItem",
];

fn normalize_muda_accelerator(accel: Option<String>) -> Option<String> {
    let raw = accel?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parts: Vec<String> = trimmed
        .split('+')
        .map(|part| match part.trim() {
            "Plus" => "Equal".into(),
            "," => "Comma".into(),
            "`" => "Backquote".into(),
            "-" => "Minus".into(),
            "=" => "Equal".into(),
            "_" => "Shift+Minus".into(),
            "PageUp" => "PageUp".into(),
            "PageDown" => "PageDown".into(),
            other => other.to_string(),
        })
        .collect();
    Some(parts.join("+"))
}

fn new_item(
    app: &AppHandle<Wry>,
    id: &str,
    label: &str,
    enabled: bool,
    accel: Option<String>,
) -> tauri::Result<MenuItem<Wry>> {
    let mapped = normalize_muda_accelerator(accel);
    if let Some(ref a) = mapped {
        if let Ok(item) = MenuItem::with_id(app, id, label, enabled, Some(a.as_str())) {
            return Ok(item);
        }
    }
    MenuItem::with_id(app, id, label, enabled, None::<&str>)
}

fn new_check(
    app: &AppHandle<Wry>,
    id: &str,
    label: &str,
    enabled: bool,
    checked: bool,
    accel: Option<String>,
) -> tauri::Result<CheckMenuItem<Wry>> {
    let mapped = normalize_muda_accelerator(accel);
    if let Some(ref a) = mapped {
        if let Ok(item) =
            CheckMenuItem::with_id(app, id, label, enabled, checked, Some(a.as_str()))
        {
            return Ok(item);
        }
    }
    CheckMenuItem::with_id(app, id, label, enabled, checked, None::<&str>)
}

#[derive(Debug, Clone)]
struct PreservedMenuFlags {
    is_settings: bool,
    native_attached: bool,
    source_code_mode: bool,
    reading_mode: bool,
    has_document: bool,
    typewriter: bool,
    focus: bool,
    sidebar: bool,
    tab_bar: bool,
    toc: bool,
    always_on_top: bool,
    line_ending: String,
}

impl PreservedMenuFlags {
    fn new(is_settings: bool, native_attached: bool, source_code_mode: bool) -> Self {
        Self {
            is_settings,
            native_attached,
            source_code_mode,
            reading_mode: false,
            has_document: !is_settings,
            typewriter: false,
            focus: false,
            sidebar: false,
            tab_bar: false,
            toc: false,
            always_on_top: false,
            line_ending: if cfg!(windows) {
                "crlf".to_string()
            } else {
                "lf".to_string()
            },
        }
    }
}

pub struct WindowMenuState {
    flags: PreservedMenuFlags,
    pub menu: Option<Menu<Wry>>,
    pub items: HashMap<String, MenuItem<Wry>>,
    pub checks: HashMap<String, CheckMenuItem<Wry>>,
    pub submenus: HashMap<String, Submenu<Wry>>,
    pub recent_submenu: Option<Submenu<Wry>>,
    pub recent_items: Vec<MenuItem<Wry>>,
    pub underlying_enabled: HashMap<String, bool>,
}

impl WindowMenuState {
    fn empty(flags: PreservedMenuFlags) -> Self {
        Self {
            flags,
            menu: None,
            items: HashMap::new(),
            checks: HashMap::new(),
            submenus: HashMap::new(),
            recent_submenu: None,
            recent_items: Vec::new(),
            underlying_enabled: HashMap::new(),
        }
    }

    fn set_enabled_base(&mut self, id: &str, enabled: bool) {
        self.underlying_enabled.insert(id.to_string(), enabled);
        if self.flags.reading_mode && READING_MODE_IDS.contains(&id) {
            return;
        }
        if let Some(it) = self.items.get(id) {
            let _ = it.set_enabled(enabled);
        }
        if let Some(chk) = self.checks.get(id) {
            let _ = chk.set_enabled(enabled);
        }
        if let Some(sub) = self.submenus.get(id) {
            let _ = sub.set_enabled(enabled);
        }
    }

    fn set_checked(&self, id: &str, checked: bool) {
        if let Some(chk) = self.checks.get(id) {
            let _ = chk.set_checked(checked);
        }
    }

    fn sync_preserved_flags_to_widgets(&mut self) {
        let f = self.flags.clone();
        self.set_checked("sideBarMenuItem", f.sidebar);
        self.set_checked("tabBarMenuItem", f.tab_bar);
        self.set_checked("tableOfContentsMenuItem", f.toc);
        self.set_checked("typewriterModeMenuItem", f.typewriter);
        self.set_checked("focusModeMenuItem", f.focus);
        self.set_checked("sourceCodeModeMenuItem", f.source_code_mode);
        self.set_checked("readOnlyModeMenuItem", f.reading_mode);
        self.set_checked("alwaysOnTopMenuItem", f.always_on_top);
        self.set_checked("crlfLineEndingMenuItem", f.line_ending == "crlf");
        self.set_checked("lfLineEndingMenuItem", f.line_ending != "crlf");
        self.set_enabled_base("typewriterModeMenuItem", !f.source_code_mode);
        self.set_enabled_base("focusModeMenuItem", !f.source_code_mode);
        self.apply_reading_mode(f.reading_mode, f.has_document);
    }

    pub fn apply_reading_mode(&mut self, reading: bool, has_document: bool) {
        self.flags.reading_mode = reading;
        self.flags.has_document = has_document;
        self.set_checked("readOnlyModeMenuItem", reading);
        for &id in READING_MODE_IDS {
            let base = self.underlying_enabled.get(id).copied().unwrap_or(true);
            let eff = if reading { false } else { base };
            if let Some(it) = self.items.get(id) {
                let _ = it.set_enabled(eff);
            }
            if let Some(chk) = self.checks.get(id) {
                let _ = chk.set_enabled(eff);
            }
            if let Some(sub) = self.submenus.get(id) {
                let _ = sub.set_enabled(eff);
            }
        }
    }
}

pub struct AppMenuManager {
    preferences: Arc<PreferencesStore>,
    keybindings: Arc<KeybindingsManager>,
    recent_docs: Arc<RecentDocumentsStore>,
    windows: Mutex<HashMap<String, WindowMenuState>>,
}

impl AppMenuManager {
    pub fn new(
        preferences: Arc<PreferencesStore>,
        keybindings: Arc<KeybindingsManager>,
        recent_docs: Arc<RecentDocumentsStore>,
    ) -> Self {
        Self {
            preferences,
            keybindings,
            recent_docs,
            windows: Mutex::new(HashMap::new()),
        }
    }

    pub fn add_recently_used_document(&self, app: &AppHandle<Wry>, file_path: &str) {
        add_recent_document_os(file_path);
        let docs = self.recent_docs.add(file_path);
        self.refresh_recent_submenus(app, &docs);
    }

    pub fn relocate_recently_used_documents(
        &self,
        app: &AppHandle<Wry>,
        old_path: &str,
        new_path: &str,
    ) {
        let docs = self.recent_docs.relocate(old_path, new_path);
        self.refresh_recent_submenus(app, &docs);
    }

    pub fn remove_recently_used_document(&self, app: &AppHandle<Wry>, file_path: &str) {
        let docs = self.recent_docs.remove(file_path);
        self.refresh_recent_submenus(app, &docs);
    }

    pub fn get_recently_used_documents(&self) -> Vec<String> {
        self.recent_docs
            .read()
            .into_iter()
            .map(|d| d.pathname)
            .collect()
    }

    pub fn clear_recently_used_documents(&self, app: &AppHandle<Wry>) {
        clear_recent_documents_os();
        self.recent_docs.clear();
        self.refresh_recent_submenus(app, &[]);
    }

    fn refresh_recent_submenus(&self, app: &AppHandle<Wry>, docs: &[RecentDocument]) {
        let mut guard = lock_unpoisoned(&self.windows);
        for state in guard.values_mut() {
            let Some(sub) = state.recent_submenu.clone() else {
                continue;
            };
            while let Ok(Some(item)) = sub.remove_at(0) {
                let _ = item;
            }
            state.recent_items.clear();
            for doc in docs.iter().take(12) {
                let id = format!("recent.open:{}", doc.pathname);
                if let Ok(it) = new_item(app, &id, &doc.pathname, true, None) {
                    let _ = sub.append(&it);
                    state.recent_items.push(it);
                }
            }
            if docs.len() > 12 {
                if let Ok(more) = new_item(
                    app,
                    "file.open-recent-more",
                    &t("menu.file.openRecentMore"),
                    true,
                    None,
                ) {
                    let _ = sub.append(&more);
                    state.recent_items.push(more);
                }
            }
            if !docs.is_empty() {
                if let Ok(sep) = PredefinedMenuItem::separator(app) {
                    let _ = sub.append(&sep);
                }
            }
            if let Ok(clr) = new_item(
                app,
                "file.clear-recent",
                &t("menu.file.clearRecentlyUsed"),
                true,
                None,
            ) {
                let _ = sub.append(&clr);
                state.recent_items.push(clr);
            }
        }
    }

    /// Registers a settings window; builds the native menu immediately only when
    /// `attach_native` is true (defers allocation in custom titlebar mode).
    pub fn register_settings_window(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        attach_native: bool,
    ) -> tauri::Result<Option<Menu<Wry>>> {
        let flags = PreservedMenuFlags::new(true, attach_native, false);
        if attach_native {
            let state = self.construct_settings_state(app, flags)?;
            let menu = state.menu.clone();
            lock_unpoisoned(&self.windows).insert(label.to_string(), state);
            Ok(menu)
        } else {
            lock_unpoisoned(&self.windows)
                .insert(label.to_string(), WindowMenuState::empty(flags));
            Ok(None)
        }
    }

    /// Registers an editor window; builds the native menu immediately only when
    /// `attach_native` is true (defers allocation in custom titlebar mode).
    pub fn register_editor_window(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        source_code_mode: bool,
        attach_native: bool,
    ) -> tauri::Result<Option<Menu<Wry>>> {
        let flags = PreservedMenuFlags::new(false, attach_native, source_code_mode);
        if attach_native {
            let state = self.construct_editor_state(app, flags)?;
            let menu = state.menu.clone();
            lock_unpoisoned(&self.windows).insert(label.to_string(), state);
            Ok(menu)
        } else {
            lock_unpoisoned(&self.windows)
                .insert(label.to_string(), WindowMenuState::empty(flags));
            Ok(None)
        }
    }

    fn construct_settings_state(
        &self,
        app: &AppHandle<Wry>,
        flags: PreservedMenuFlags,
    ) -> tauri::Result<WindowMenuState> {
        let mut items = HashMap::new();
        let mut checks = HashMap::new();
        let mut submenus = HashMap::new();
        let menu = Menu::new(app)?;

        let file_sub = self.build_file_submenu(app, &mut items, &mut checks, &mut submenus)?;
        let edit_sub = SubmenuBuilder::new(app, t("menu.edit.edit"))
            .item(&new_item(app, "pref.cut", &t("menu.edit.cut"), true, self.keybindings.get_accelerator("edit.cut"))?)
            .item(&new_item(app, "pref.copy", &t("menu.edit.copy"), true, self.keybindings.get_accelerator("edit.copy"))?)
            .item(&new_item(app, "pref.paste", &t("menu.edit.paste"), true, self.keybindings.get_accelerator("edit.paste"))?)
            .separator()
            .item(&new_item(app, "pref.selectAll", &t("menu.edit.selectAll"), true, self.keybindings.get_accelerator("edit.select-all"))?)
            .build()?;
        let win_sub = self.build_window_submenu(app, &mut items, &mut checks)?;
        let theme_sub = self.build_theme_submenu(app, &mut checks)?;
        let help_sub = self.build_help_submenu(app, &mut items)?;

        let (file_m, recent_sub, recent_items) = file_sub;
        menu.append(&file_m)?;
        menu.append(&edit_sub)?;
        menu.append(&win_sub)?;
        menu.append(&theme_sub)?;
        menu.append(&help_sub)?;

        let mut state = WindowMenuState {
            flags,
            menu: Some(menu),
            items,
            checks,
            submenus,
            recent_submenu: Some(recent_sub),
            recent_items,
            underlying_enabled: HashMap::new(),
        };
        state.sync_preserved_flags_to_widgets();
        Ok(state)
    }

    fn construct_editor_state(
        &self,
        app: &AppHandle<Wry>,
        flags: PreservedMenuFlags,
    ) -> tauri::Result<WindowMenuState> {
        let mut items = HashMap::new();
        let mut checks = HashMap::new();
        let mut submenus = HashMap::new();
        let menu = Menu::new(app)?;

        if cfg!(target_os = "macos") {
            let mt_sub = self.build_macos_app_submenu(app, &mut items)?;
            menu.append(&mt_sub)?;
        }

        let (file_sub, recent_sub, recent_items) =
            self.build_file_submenu(app, &mut items, &mut checks, &mut submenus)?;
        let edit_sub = self.build_edit_submenu(app, &mut items, &mut checks, &mut submenus)?;
        let para_sub = self.build_paragraph_submenu(app, &mut checks)?;
        submenus.insert("paragraphMenu".into(), para_sub.clone());
        let fmt_sub = self.build_format_submenu(app, &mut items, &mut checks)?;
        submenus.insert("formatMenu".into(), fmt_sub.clone());
        let win_sub = self.build_window_submenu(app, &mut items, &mut checks)?;
        let theme_sub = self.build_theme_submenu(app, &mut checks)?;
        let view_sub = self.build_view_submenu(app, &mut items, &mut checks)?;
        let help_sub = self.build_help_submenu(app, &mut items)?;

        menu.append(&file_sub)?;
        menu.append(&edit_sub)?;
        menu.append(&para_sub)?;
        menu.append(&fmt_sub)?;
        menu.append(&win_sub)?;
        menu.append(&theme_sub)?;
        menu.append(&view_sub)?;
        menu.append(&help_sub)?;

        let mut state = WindowMenuState {
            flags,
            menu: Some(menu),
            items,
            checks,
            submenus,
            recent_submenu: Some(recent_sub),
            recent_items,
            underlying_enabled: HashMap::new(),
        };
        state.sync_preserved_flags_to_widgets();
        Ok(state)
    }

    pub fn remove_window(&self, label: &str) {
        lock_unpoisoned(&self.windows).remove(label);
    }

    pub fn get_window_menu(&self, label: &str) -> Option<Menu<Wry>> {
        lock_unpoisoned(&self.windows)
            .get(label)
            .and_then(|s| s.menu.clone())
    }

    pub fn rebuild_all(&self, app: &AppHandle<Wry>) {
        let existing: Vec<(String, PreservedMenuFlags, bool)> = lock_unpoisoned(&self.windows)
            .iter()
            .map(|(k, v)| (k.clone(), v.flags.clone(), v.menu.is_some()))
            .collect();
        for (label, flags, was_built) in existing {
            if !flags.native_attached && !was_built {
                // Deferred menu hasn't been constructed yet; it will build with current prefs on demand.
                continue;
            }
            let built = if flags.is_settings {
                self.construct_settings_state(app, flags.clone())
            } else {
                self.construct_editor_state(app, flags.clone())
            };
            if let Ok(state) = built {
                let native_menu = if flags.native_attached {
                    state.menu.clone()
                } else {
                    None
                };
                lock_unpoisoned(&self.windows).insert(label.clone(), state);
                if let Some(menu) = native_menu {
                    if let Some(win) = app.get_webview_window(&label) {
                        let _ = win.set_menu(menu);
                    }
                }
            }
        }
    }

    pub fn popup_application_menu(
        &self,
        app: &AppHandle<Wry>,
        window: &WebviewWindow<Wry>,
        x: f64,
        y: f64,
    ) {
        let label = window.label().to_string();
        let menu_opt = {
            let guard = lock_unpoisoned(&self.windows);
            guard.get(&label).and_then(|s| s.menu.clone())
        };
        let menu = match menu_opt {
            Some(m) => Some(m),
            None => {
                let flags = {
                    let guard = lock_unpoisoned(&self.windows);
                    guard.get(&label).map(|s| s.flags.clone())
                };
                let Some(flags) = flags else {
                    return;
                };
                let built = if flags.is_settings {
                    self.construct_settings_state(app, flags)
                } else {
                    self.construct_editor_state(app, flags)
                };
                match built {
                    Ok(state) => {
                        let m = state.menu.clone();
                        lock_unpoisoned(&self.windows).insert(label, state);
                        m
                    }
                    Err(err) => {
                        log::warn!("Failed to lazily build application menu: {}", err);
                        None
                    }
                }
            }
        };
        if let Some(menu) = menu {
            let _ = menu.popup_at(
                window.as_ref().window(),
                Position::Logical(LogicalPosition::new(x, y)),
            );
        }
    }

    pub fn update_sidebar_menu(&self, label: &str, visible: bool) {
        if let Some(state) = lock_unpoisoned(&self.windows).get_mut(label) {
            state.flags.sidebar = visible;
            state.set_checked("sideBarMenuItem", visible);
        }
    }

    pub fn update_line_ending_menu(&self, label: &str, line_ending: &str) {
        if let Some(state) = lock_unpoisoned(&self.windows).get_mut(label) {
            state.flags.line_ending = line_ending.to_string();
            state.set_checked("crlfLineEndingMenuItem", line_ending == "crlf");
            state.set_checked("lfLineEndingMenuItem", line_ending != "crlf");
        }
    }

    pub fn update_format_menu(&self, label: &str, is_disabled: bool, payload: &SelectionFormatState) {
        let mut guard = lock_unpoisoned(&self.windows);
        let Some(state) = guard.get_mut(label) else {
            return;
        };
        let format_ids = [
            ("strongMenuItem", "strong"),
            ("emphasisMenuItem", "em"),
            ("underlineMenuItem", "u"),
            ("superscriptMenuItem", "sup"),
            ("subscriptMenuItem", "sub"),
            ("highlightMenuItem", "mark"),
            ("inlineCodeMenuItem", "inline_code"),
            ("inlineMathMenuItem", "inline_math"),
            ("strikeMenuItem", "del"),
            ("hyperlinkMenuItem", "link"),
            ("imageMenuItem", "image"),
            ("clearFormatMenuItem", "clear"),
        ];
        for (menu_id, key) in format_ids {
            state.set_enabled_base(menu_id, !is_disabled);
            if key != "clear" {
                let checked = payload
                    .formats
                    .as_ref()
                    .and_then(|m| m.get(key))
                    .copied()
                    .unwrap_or(false);
                state.set_checked(menu_id, checked);
            }
        }
    }

    pub fn update_paragraph_menu(&self, label: &str, payload: &SelectionFormatState) {
        let mut guard = lock_unpoisoned(&self.windows);
        let Some(state) = guard.get_mut(label) else {
            return;
        };
        let aff_type = payload
            .affiliation
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let para_ids = [
            ("paragraphMenuItem", "p"),
            ("heading1MenuItem", "atx-heading1"),
            ("heading2MenuItem", "atx-heading2"),
            ("heading3MenuItem", "atx-heading3"),
            ("heading4MenuItem", "atx-heading4"),
            ("heading5MenuItem", "atx-heading5"),
            ("heading6MenuItem", "atx-heading6"),
            ("tableMenuItem", "table"),
            ("codeFencesMenuItem", "code-fence"),
            ("quoteBlockMenuItem", "block-quote"),
            ("githubAlertsMenuItem", "alert"),
            ("mathBlockMenuItem", "math-block"),
            ("htmlBlockMenuItem", "html-block"),
            ("orderListMenuItem", "order-list"),
            ("bulletListMenuItem", "bullet-list"),
            ("taskListMenuItem", "task-list"),
            ("horizontalLineMenuItem", "thematic-break"),
            ("frontMatterMenuItem", "frontmatter"),
        ];
        for (id, kind) in para_ids {
            state.set_checked(id, aff_type == kind);
        }
    }

    pub fn update_view_layout(&self, label: &str, change: &serde_json::Value) {
        let mut guard = lock_unpoisoned(&self.windows);
        let Some(state) = guard.get_mut(label) else {
            return;
        };
        if let Some(v) = change.get("showSideBar").and_then(|b| b.as_bool()) {
            state.flags.sidebar = v;
            state.set_checked("sideBarMenuItem", v);
        }
        if let Some(v) = change.get("showTabBar").and_then(|b| b.as_bool()) {
            state.flags.tab_bar = v;
            state.set_checked("tabBarMenuItem", v);
        }
        if let Some(v) = change.get("showToc").and_then(|b| b.as_bool()) {
            state.flags.toc = v;
            state.set_checked("tableOfContentsMenuItem", v);
        }
        if let Some(v) = change.get("typewriter").and_then(|b| b.as_bool()) {
            state.flags.typewriter = v;
            state.set_checked("typewriterModeMenuItem", v);
        }
        if let Some(v) = change.get("focus").and_then(|b| b.as_bool()) {
            state.flags.focus = v;
            state.set_checked("focusModeMenuItem", v);
        }
        if let Some(v) = change.get("sourceCode").and_then(|b| b.as_bool()) {
            state.flags.source_code_mode = v;
            state.set_checked("sourceCodeModeMenuItem", v);
            state.set_enabled_base("typewriterModeMenuItem", !v);
            state.set_enabled_base("focusModeMenuItem", !v);
        }
    }

    pub fn update_reading_mode(&self, label: &str, reading: bool, has_document: bool) {
        if let Some(state) = lock_unpoisoned(&self.windows).get_mut(label) {
            state.apply_reading_mode(reading, has_document);
        }
    }

    pub fn update_always_on_top(&self, label: &str, flag: bool) {
        if let Some(state) = lock_unpoisoned(&self.windows).get_mut(label) {
            state.flags.always_on_top = flag;
            state.set_checked("alwaysOnTopMenuItem", flag);
        }
    }

    pub fn update_source_code_mode(&self, label: &str, enabled: bool) {
        if let Some(state) = lock_unpoisoned(&self.windows).get_mut(label) {
            state.flags.source_code_mode = enabled;
            state.set_checked("sourceCodeModeMenuItem", enabled);
            state.set_enabled_base("typewriterModeMenuItem", !enabled);
            state.set_enabled_base("focusModeMenuItem", !enabled);
        }
    }

    pub fn update_theme_checks(&self) {
        let current = self.preferences.get_string("theme", "light");
        let follow = self.preferences.get_bool("followSystemTheme", false);
        let guard = lock_unpoisoned(&self.windows);
        for state in guard.values() {
            for &id in crate::config::THEME_IDS {
                state.set_checked(&format!("theme.{}", id), !follow && current == id);
            }
        }
    }

    fn build_macos_app_submenu(
        &self,
        app: &AppHandle<Wry>,
        items: &mut HashMap<String, MenuItem<Wry>>,
    ) -> tauri::Result<Submenu<Wry>> {
        let about = new_item(app, "help.about", &t("menu.marktext.about"), true, None)?;
        let prefs = new_item(
            app,
            "file.preferences",
            &t("menu.marktext.preferences"),
            true,
            self.keybindings.get_accelerator("file.preferences"),
        )?;
        let services = Submenu::with_id(app, "mt.services", &t("menu.marktext.services"), true)?;
        let hide = new_item(app, "mt.hide", &t("menu.marktext.hide"), true, self.keybindings.get_accelerator("mt.hide"))?;
        let hide_others = new_item(app, "mt.hide-others", &t("menu.marktext.hideOthers"), true, self.keybindings.get_accelerator("mt.hide-others"))?;
        let show_all = new_item(app, "mt.show-all", &t("menu.marktext.showAll"), true, None)?;
        let quit = new_item(app, "file.quit", &t("menu.marktext.quit"), true, self.keybindings.get_accelerator("file.quit"))?;
        items.insert("mt.about".into(), about.clone());
        SubmenuBuilder::new(app, t("menu.marktext.title"))
            .item(&about)
            .item(&prefs)
            .separator()
            .item(&services)
            .separator()
            .item(&hide)
            .item(&hide_others)
            .item(&show_all)
            .separator()
            .item(&quit)
            .build()
    }

    fn build_file_submenu(
        &self,
        app: &AppHandle<Wry>,
        items: &mut HashMap<String, MenuItem<Wry>>,
        checks: &mut HashMap<String, CheckMenuItem<Wry>>,
        submenus: &mut HashMap<String, Submenu<Wry>>,
    ) -> tauri::Result<(Submenu<Wry>, Submenu<Wry>, Vec<MenuItem<Wry>>)> {
        let kb = &self.keybindings;
        let auto_save = self.preferences.get_bool("autoSave", false);
        let reading_close_hint = t("readingMode.closeSave");
        let reading_export_hint = t("readingMode.exportSource");
        let _ = (reading_close_hint, reading_export_hint);

        let new_tab = new_item(app, "file.new-tab", &t("menu.file.newTab"), true, kb.get_accelerator("file.new-tab"))?;
        let new_win = new_item(app, "file.new-window", &t("menu.file.newWindow"), true, kb.get_accelerator("file.new-window"))?;
        let open_file = new_item(app, "file.open-file", &t("menu.file.openFile"), true, kb.get_accelerator("file.open-file"))?;
        let open_folder = new_item(app, "file.open-folder", &t("menu.file.openFolder"), true, kb.get_accelerator("file.open-folder"))?;

        let recent_sub = Submenu::with_id(app, "file.open-recent", &t("menu.file.openRecent"), true)?;
        let mut recent_items = Vec::new();
        let docs = self.recent_docs.read();
        for doc in docs.iter().take(12) {
            let it = new_item(app, &format!("recent.open:{}", doc.pathname), &doc.pathname, true, None)?;
            recent_sub.append(&it)?;
            recent_items.push(it);
        }
        if docs.len() > 12 {
            let more = new_item(app, "file.open-recent-more", &t("menu.file.openRecentMore"), true, None)?;
            recent_sub.append(&more)?;
            recent_items.push(more);
        }
        if !docs.is_empty() {
            recent_sub.append(&PredefinedMenuItem::separator(app)?)?;
        }
        let clr = new_item(app, "file.clear-recent", &t("menu.file.clearRecentlyUsed"), true, None)?;
        recent_sub.append(&clr)?;
        recent_items.push(clr);

        let save = new_item(app, "file.save", &t("menu.file.save"), true, kb.get_accelerator("file.save"))?;
        let save_as = new_item(app, "file.save-as", &t("menu.file.saveAs"), true, kb.get_accelerator("file.save-as"))?;
        let auto_save_chk = new_check(app, "file.auto-save", &t("menu.file.autoSave"), true, auto_save, None)?;
        let move_to = new_item(app, "file.move-file", &t("menu.file.moveTo"), true, kb.get_accelerator("file.move-file"))?;
        let rename = new_item(app, "file.rename-file", &t("menu.file.rename"), true, kb.get_accelerator("file.rename-file"))?;

        let export_html = new_item(app, "file.export-html", &t("menu.file.exportHtml"), true, None)?;
        let export_pdf = new_item(app, "file.export-file.pdf", &t("menu.file.exportPdf"), true, kb.get_accelerator("file.export-file.pdf"))?;
        let show_pandoc_convert = self.preferences.get_bool("showPandocConvert", false);
        let mut export_builder = SubmenuBuilder::new(app, t("menu.file.export"))
            .item(&export_html)
            .item(&export_pdf);
        if show_pandoc_convert {
            let mut pandoc_sub = SubmenuBuilder::new(app, t("menu.file.convertWithPandoc"));
            for fmt in PANDOC_EXPORT_FORMATS {
                let item = new_item(app, &format!("file.export-pandoc.{}", fmt.id), fmt.label, true, None)?;
                pandoc_sub = pandoc_sub.item(&item);
            }
            let pandoc_built = pandoc_sub.build()?;
            submenus.insert("convertToMenuItem".into(), pandoc_built.clone());
            export_builder = export_builder.item(&pandoc_built);
        }
        let export_sub = export_builder.build()?;

        let import_it = new_item(app, "file.import", &t("menu.file.import"), true, None)?;
        let print_it = new_item(app, "file.print", &t("menu.file.print"), true, kb.get_accelerator("file.print"))?;
        let prefs_it = new_item(app, "file.preferences", &t("menu.file.preferences"), true, kb.get_accelerator("file.preferences"))?;
        let close_tab = new_item(app, "file.close-tab", &t("menu.file.closeTab"), true, kb.get_accelerator("file.close-tab"))?;
        let close_win = new_item(app, "file.close-window", &t("menu.file.closeWindow"), true, kb.get_accelerator("file.close-window"))?;
        let quit = new_item(app, "file.quit", &t("menu.file.quit"), true, kb.get_accelerator("file.quit"))?;

        items.insert("saveMenuItem".into(), save.clone());
        items.insert("saveAsMenuItem".into(), save_as.clone());
        items.insert("moveToMenuItem".into(), move_to.clone());
        items.insert("file.rename-file".into(), rename.clone());
        items.insert("importMenuItem".into(), import_it.clone());
        checks.insert("autoSaveMenuItem".into(), auto_save_chk.clone());

        let file_sub = SubmenuBuilder::new(app, t("menu.file.file"))
            .item(&new_tab)
            .item(&new_win)
            .separator()
            .item(&open_file)
            .item(&open_folder)
            .item(&recent_sub)
            .separator()
            .item(&save)
            .item(&save_as)
            .item(&auto_save_chk)
            .separator()
            .item(&move_to)
            .item(&rename)
            .separator()
            .item(&export_sub)
            .item(&import_it)
            .item(&print_it)
            .separator()
            .item(&prefs_it)
            .separator()
            .item(&close_tab)
            .item(&close_win)
            .item(&quit)
            .build()?;

        Ok((file_sub, recent_sub, recent_items))
    }

    fn build_edit_submenu(
        &self,
        app: &AppHandle<Wry>,
        items: &mut HashMap<String, MenuItem<Wry>>,
        checks: &mut HashMap<String, CheckMenuItem<Wry>>,
        submenus: &mut HashMap<String, Submenu<Wry>>,
    ) -> tauri::Result<Submenu<Wry>> {
        let kb = &self.keybindings;
        let undo = new_item(app, "edit.undo", &t("menu.edit.undo"), true, kb.get_accelerator("edit.undo"))?;
        let redo = new_item(app, "edit.redo", &t("menu.edit.redo"), true, kb.get_accelerator("edit.redo"))?;
        let cut = new_item(app, "edit.cut", &t("menu.edit.cut"), true, kb.get_accelerator("edit.cut"))?;
        let copy = new_item(app, "edit.copy", &t("menu.edit.copy"), true, kb.get_accelerator("edit.copy"))?;
        let paste = new_item(app, "edit.paste", &t("menu.edit.paste"), true, kb.get_accelerator("edit.paste"))?;
        let copy_rich = new_item(app, "edit.copy-as-rich", &t("menu.edit.copyAsMarkdown"), true, kb.get_accelerator("edit.copy-as-rich"))?;
        let copy_html = new_item(app, "edit.copy-as-html", &t("menu.edit.copyAsHtml"), true, kb.get_accelerator("edit.copy-as-html"))?;
        let paste_plain = new_item(app, "edit.paste-as-plaintext", &t("menu.edit.pasteAsPlainText"), true, kb.get_accelerator("edit.paste-as-plaintext"))?;
        let select_all = new_item(app, "edit.select-all", &t("menu.edit.selectAll"), true, kb.get_accelerator("edit.select-all"))?;
        let duplicate = new_item(app, "edit.duplicate", &t("menu.edit.duplicate"), true, kb.get_accelerator("edit.duplicate"))?;
        let create_para = new_item(app, "edit.create-paragraph", &t("menu.edit.createParagraph"), true, kb.get_accelerator("edit.create-paragraph"))?;
        let delete_para = new_item(app, "edit.delete-paragraph", &t("menu.edit.deleteParagraph"), true, kb.get_accelerator("edit.delete-paragraph"))?;
        let find = new_item(app, "edit.find", &t("menu.edit.find"), true, kb.get_accelerator("edit.find"))?;
        let find_next = new_item(app, "edit.find-next", &t("menu.edit.findNext"), true, kb.get_accelerator("edit.find-next"))?;
        let find_prev = new_item(app, "edit.find-previous", &t("menu.edit.findPrevious"), true, kb.get_accelerator("edit.find-previous"))?;
        let replace = new_item(app, "edit.replace", &t("menu.edit.replace"), true, kb.get_accelerator("edit.replace"))?;
        let find_folder = new_item(app, "edit.find-in-folder", &t("menu.edit.findInFolder"), true, kb.get_accelerator("edit.find-in-folder"))?;
        let screenshot = new_item(app, "edit.screenshot", &t("menu.edit.screenshot"), true, kb.get_accelerator("edit.screenshot"))?;

        let crlf = new_check(app, "edit.line-ending.crlf", &t("menu.edit.lineEndingCrlf"), true, cfg!(windows), None)?;
        let lf = new_check(app, "edit.line-ending.lf", &t("menu.edit.lineEndingLf"), true, !cfg!(windows), None)?;
        let le_sub = SubmenuBuilder::new(app, t("menu.edit.lineEnding"))
            .item(&crlf)
            .item(&lf)
            .build()?;

        items.insert("undoMenuItem".into(), undo.clone());
        items.insert("redoMenuItem".into(), redo.clone());
        items.insert("cutMenuItem".into(), cut.clone());
        items.insert("pasteMenuItem".into(), paste.clone());
        items.insert("pasteAsPlainTextMenuItem".into(), paste_plain.clone());
        items.insert("duplicateMenuItem".into(), duplicate.clone());
        items.insert("createParagraphMenuItem".into(), create_para.clone());
        items.insert("deleteParagraphMenuItem".into(), delete_para.clone());
        items.insert("replaceMenuItem".into(), replace.clone());
        items.insert("screenshotMenuItem".into(), screenshot.clone());
        checks.insert("crlfLineEndingMenuItem".into(), crlf);
        checks.insert("lfLineEndingMenuItem".into(), lf);
        submenus.insert("lineEndingMenuItem".into(), le_sub.clone());

        SubmenuBuilder::new(app, t("menu.edit.edit"))
            .item(&undo)
            .item(&redo)
            .separator()
            .item(&cut)
            .item(&copy)
            .item(&paste)
            .separator()
            .item(&copy_rich)
            .item(&copy_html)
            .item(&paste_plain)
            .separator()
            .item(&select_all)
            .separator()
            .item(&duplicate)
            .item(&create_para)
            .item(&delete_para)
            .separator()
            .item(&find)
            .item(&find_next)
            .item(&find_prev)
            .item(&replace)
            .separator()
            .item(&find_folder)
            .separator()
            .item(&screenshot)
            .separator()
            .item(&le_sub)
            .build()
    }

    fn build_paragraph_submenu(
        &self,
        app: &AppHandle<Wry>,
        checks: &mut HashMap<String, CheckMenuItem<Wry>>,
    ) -> tauri::Result<Submenu<Wry>> {
        let kb = &self.keybindings;
        let defs = [
            ("paragraphMenuItem", "paragraph.paragraph", t("menu.paragraph.paragraph")),
            ("heading1MenuItem", "paragraph.heading-1", t("menu.paragraph.heading1")),
            ("heading2MenuItem", "paragraph.heading-2", t("menu.paragraph.heading2")),
            ("heading3MenuItem", "paragraph.heading-3", t("menu.paragraph.heading3")),
            ("heading4MenuItem", "paragraph.heading-4", t("menu.paragraph.heading4")),
            ("heading5MenuItem", "paragraph.heading-5", t("menu.paragraph.heading5")),
            ("heading6MenuItem", "paragraph.heading-6", t("menu.paragraph.heading6")),
        ];
        let mut builder = SubmenuBuilder::new(app, t("menu.paragraph.paragraph"));
        for (check_id, cmd_id, label) in defs {
            let chk = new_check(app, cmd_id, &label, true, false, kb.get_accelerator(cmd_id))?;
            checks.insert(check_id.into(), chk.clone());
            builder = builder.item(&chk);
        }
        builder = builder
            .separator()
            .item(&new_item(app, "paragraph.upgrade-heading", &t("menu.paragraph.promoteHeading"), true, kb.get_accelerator("paragraph.upgrade-heading"))?)
            .item(&new_item(app, "paragraph.degrade-heading", &t("menu.paragraph.demoteHeading"), true, kb.get_accelerator("paragraph.degrade-heading"))?)
            .separator();

        let show_github_alerts = self.preferences.get_bool("githubAlerts", false);
        let show_tex_math = self.preferences.get_bool("texMathDollars", true);
        let defs2 = [
            ("tableMenuItem", "paragraph.table", t("menu.paragraph.table"), true),
            ("codeFencesMenuItem", "paragraph.code-fence", t("menu.paragraph.codeFences"), true),
            ("quoteBlockMenuItem", "paragraph.quote-block", t("menu.paragraph.quoteBlock"), true),
            ("githubAlertsMenuItem", "paragraph.github-alerts", t("menu.paragraph.githubAlerts"), show_github_alerts),
            ("mathBlockMenuItem", "paragraph.math-formula", t("menu.paragraph.mathBlock"), show_tex_math),
            ("htmlBlockMenuItem", "paragraph.html-block", t("menu.paragraph.htmlBlock"), true),
        ];
        for (check_id, cmd_id, label, visible) in defs2 {
            if !visible {
                continue;
            }
            let chk = new_check(app, cmd_id, &label, true, false, kb.get_accelerator(cmd_id))?;
            checks.insert(check_id.into(), chk.clone());
            builder = builder.item(&chk);
        }
        builder = builder.separator();

        let defs3 = [
            ("orderListMenuItem", "paragraph.order-list", t("menu.paragraph.orderedList")),
            ("bulletListMenuItem", "paragraph.bullet-list", t("menu.paragraph.bulletList")),
            ("taskListMenuItem", "paragraph.task-list", t("menu.paragraph.taskList")),
        ];
        for (check_id, cmd_id, label) in defs3 {
            let chk = new_check(app, cmd_id, &label, true, false, kb.get_accelerator(cmd_id))?;
            checks.insert(check_id.into(), chk.clone());
            builder = builder.item(&chk);
        }
        builder = builder
            .separator()
            .item(&new_item(app, "paragraph.loose-list-item", &t("menu.paragraph.looseListItem"), true, kb.get_accelerator("paragraph.loose-list-item"))?)
            .separator();

        let hline = new_check(app, "paragraph.horizontal-line", &t("menu.paragraph.horizontalRule"), true, false, kb.get_accelerator("paragraph.horizontal-line"))?;
        let fm = new_check(app, "paragraph.front-matter", &t("menu.paragraph.frontMatter"), true, false, kb.get_accelerator("paragraph.front-matter"))?;
        checks.insert("horizontalLineMenuItem".into(), hline.clone());
        checks.insert("frontMatterMenuItem".into(), fm.clone());
        builder.item(&hline).item(&fm).build()
    }

    fn build_format_submenu(
        &self,
        app: &AppHandle<Wry>,
        items: &mut HashMap<String, MenuItem<Wry>>,
        checks: &mut HashMap<String, CheckMenuItem<Wry>>,
    ) -> tauri::Result<Submenu<Wry>> {
        let kb = &self.keybindings;
        let defs = [
            ("strongMenuItem", "format.strong", t("menu.format.bold")),
            ("emphasisMenuItem", "format.emphasis", t("menu.format.italic")),
            ("underlineMenuItem", "format.underline", t("menu.format.underline")),
            ("superscriptMenuItem", "format.superscript", t("menu.format.superscript")),
            ("subscriptMenuItem", "format.subscript", t("menu.format.subscript")),
            ("highlightMenuItem", "format.highlight", t("menu.format.highlight")),
        ];
        let mut builder = SubmenuBuilder::new(app, t("menu.format.format"));
        for (check_id, cmd_id, label) in defs {
            let chk = new_check(app, cmd_id, &label, true, false, kb.get_accelerator(cmd_id))?;
            checks.insert(check_id.into(), chk.clone());
            builder = builder.item(&chk);
        }
        builder = builder.separator();
        let show_tex_math = self.preferences.get_bool("texMathDollars", true);
        let defs2 = [
            ("inlineCodeMenuItem", "format.inline-code", t("menu.format.inlineCode"), true),
            ("inlineMathMenuItem", "format.inline-math", t("menu.format.inlineMath"), show_tex_math),
        ];
        for (check_id, cmd_id, label, visible) in defs2 {
            if !visible {
                continue;
            }
            let chk = new_check(app, cmd_id, &label, true, false, kb.get_accelerator(cmd_id))?;
            checks.insert(check_id.into(), chk.clone());
            builder = builder.item(&chk);
        }
        builder = builder.separator();
        let strike = new_check(app, "format.strike", &t("menu.format.strikethrough"), true, false, kb.get_accelerator("format.strike"))?;
        let hyperlink = new_check(app, "format.hyperlink", &t("menu.format.hyperlink"), true, false, kb.get_accelerator("format.hyperlink"))?;
        let image = new_check(app, "format.image", &t("menu.format.image"), true, false, kb.get_accelerator("format.image"))?;
        let clear_fmt = new_item(app, "format.clear-format", &t("menu.format.clearFormat"), true, kb.get_accelerator("format.clear-format"))?;
        checks.insert("strikeMenuItem".into(), strike.clone());
        checks.insert("hyperlinkMenuItem".into(), hyperlink.clone());
        checks.insert("imageMenuItem".into(), image.clone());
        items.insert("clearFormatMenuItem".into(), clear_fmt.clone());

        builder
            .item(&strike)
            .separator()
            .item(&hyperlink)
            .item(&image)
            .separator()
            .item(&clear_fmt)
            .build()
    }

    fn build_window_submenu(
        &self,
        app: &AppHandle<Wry>,
        items: &mut HashMap<String, MenuItem<Wry>>,
        checks: &mut HashMap<String, CheckMenuItem<Wry>>,
    ) -> tauri::Result<Submenu<Wry>> {
        let kb = &self.keybindings;
        let min = new_item(app, "window.minimize", &t("menu.window.minimize"), true, kb.get_accelerator("window.minimize"))?;
        let aot = new_check(app, "window.toggle-always-on-top", &t("menu.window.alwaysOnTop"), true, false, kb.get_accelerator("window.toggle-always-on-top"))?;
        let zoom_in = new_item(app, "window.zoomIn", &t("menu.window.zoomIn"), true, kb.get_accelerator("window.zoomIn"))?;
        let zoom_out = new_item(app, "window.zoomOut", &t("menu.window.zoomOut"), true, kb.get_accelerator("window.zoomOut"))?;
        let full = new_item(app, "window.toggle-full-screen", &t("menu.window.fullScreen"), true, kb.get_accelerator("window.toggle-full-screen"))?;
        let bring = new_item(app, "window.bring-all-to-front", &t("menu.window.bringAllToFront"), true, None)?;
        items.insert("minimizeMenuItem".into(), min.clone());
        checks.insert("alwaysOnTopMenuItem".into(), aot.clone());

        SubmenuBuilder::new(app, t("menu.window.title"))
            .item(&min)
            .item(&aot)
            .separator()
            .item(&zoom_in)
            .item(&zoom_out)
            .separator()
            .item(&full)
            .item(&bring)
            .build()
    }

    fn build_theme_submenu(
        &self,
        app: &AppHandle<Wry>,
        checks: &mut HashMap<String, CheckMenuItem<Wry>>,
    ) -> tauri::Result<Submenu<Wry>> {
        let current = self.preferences.get_string("theme", "light");
        let follow = self.preferences.get_bool("followSystemTheme", false);
        let mut builder = SubmenuBuilder::new(app, t("menu.theme.theme"));

        if follow {
            let notice = new_item(app, "theme.follow-disabled", &t("menu.theme.followThemDisabled"), false, None)?;
            builder = builder.item(&notice).separator();
        }

        let light_header = new_item(app, "theme.header.light", &t("menu.theme.lightThemes"), false, None)?;
        builder = builder.item(&light_header);
        let light_themes = [
            ("light", "menu.theme.cadmiumLight"),
            ("ayu-light", "menu.theme.ayuLight"),
            ("catppuccin-latte", "menu.theme.catppuccinLatte"),
            ("everforest-light", "menu.theme.everforestLight"),
            ("graphite", "menu.theme.graphiteLight"),
            ("gruvbox-light", "menu.theme.gruvboxLight"),
            ("rose-pine-dawn", "menu.theme.rosePineDawn"),
            ("solarized-light", "menu.theme.solarizedLight"),
            ("tokyo-night-light", "menu.theme.tokyoNightLight"),
            ("ulysses", "menu.theme.ulyssesLight"),
        ];
        for (id, key) in light_themes {
            let chk = new_check(app, &format!("theme.{}", id), &t(key), !follow, !follow && current == id, None)?;
            checks.insert(format!("theme.{}", id), chk.clone());
            builder = builder.item(&chk);
        }

        builder = builder.separator();
        let dark_header = new_item(app, "theme.header.dark", &t("menu.theme.darkThemes"), false, None)?;
        builder = builder.item(&dark_header);
        let dark_themes = [
            ("dark", "menu.theme.cadmiumDark"),
            ("ayu-dark", "menu.theme.ayuDark"),
            ("ayu-mirage", "menu.theme.ayuMirage"),
            ("catppuccin-mocha", "menu.theme.catppuccinMocha"),
            ("cyberdream", "menu.theme.cyberdream"),
            ("dracula", "menu.theme.dracula"),
            ("everforest-dark", "menu.theme.everforestDark"),
            ("gruvbox-dark", "menu.theme.gruvboxDark"),
            ("horizon-dark", "menu.theme.horizonDark"),
            ("kanagawa", "menu.theme.kanagawa"),
            ("material-dark", "menu.theme.materialDark"),
            ("monokai-pro", "menu.theme.monokaiPro"),
            ("nightfox", "menu.theme.nightfox"),
            ("nord", "menu.theme.nord"),
            ("one-dark", "menu.theme.oneDark"),
            ("oxocarbon-dark", "menu.theme.oxocarbonDark"),
            ("palenight", "menu.theme.palenight"),
            ("rose-pine", "menu.theme.rosePine"),
            ("rose-pine-moon", "menu.theme.rosePineMoon"),
            ("solarized-dark", "menu.theme.solarizedDark"),
            ("synthwave-84", "menu.theme.synthwave84"),
            ("tokyo-night", "menu.theme.tokyoNight"),
            ("tokyo-night-storm", "menu.theme.tokyoNightStorm"),
        ];
        for (id, key) in dark_themes {
            let chk = new_check(app, &format!("theme.{}", id), &t(key), !follow, !follow && current == id, None)?;
            checks.insert(format!("theme.{}", id), chk.clone());
            builder = builder.item(&chk);
        }
        builder.build()
    }

    fn build_view_submenu(
        &self,
        app: &AppHandle<Wry>,
        items: &mut HashMap<String, MenuItem<Wry>>,
        checks: &mut HashMap<String, CheckMenuItem<Wry>>,
    ) -> tauri::Result<Submenu<Wry>> {
        let kb = &self.keybindings;
        let cmd_pal = new_item(app, "view.command-palette", &t("menu.view.commandPalette"), true, kb.get_accelerator("view.command-palette"))?;
        let read_only = new_check(app, "view.read-only-mode", &t("menu.view.readOnlyMode"), true, false, kb.get_accelerator("view.read-only-mode"))?;
        let src_mode = new_check(app, "view.source-code-mode", &t("menu.view.sourceCodeMode"), true, false, kb.get_accelerator("view.source-code-mode"))?;
        let type_mode = new_check(app, "view.typewriter-mode", &t("menu.view.typewriterMode"), true, false, kb.get_accelerator("view.typewriter-mode"))?;
        let focus_mode = new_check(app, "view.focus-mode", &t("menu.view.focusMode"), true, false, kb.get_accelerator("view.focus-mode"))?;
        let sidebar = new_check(app, "view.toggle-sidebar", &t("menu.view.toggleSidebar"), true, false, kb.get_accelerator("view.toggle-sidebar"))?;
        let toc = new_check(app, "view.toggle-toc", &t("menu.view.toggleTableOfContents"), true, false, kb.get_accelerator("view.toggle-toc"))?;
        let tabbar = new_check(app, "view.toggle-tabbar", &t("menu.view.toggleTabbar"), true, false, kb.get_accelerator("view.toggle-tabbar"))?;
        let reload_img = new_item(app, "view.reload-images", &t("menu.view.reloadImages"), true, kb.get_accelerator("view.reload-images"))?;
        let devtools = new_item(app, "view.toggle-dev-tools", &t("menu.view.showDeveloperTools"), true, kb.get_accelerator("view.toggle-dev-tools"))?;
        let reload_win = new_item(app, "view.dev-reload", &t("menu.view.reloadWindow"), true, kb.get_accelerator("view.dev-reload"))?;

        checks.insert("readOnlyModeMenuItem".into(), read_only.clone());
        checks.insert("sourceCodeModeMenuItem".into(), src_mode.clone());
        checks.insert("typewriterModeMenuItem".into(), type_mode.clone());
        checks.insert("focusModeMenuItem".into(), focus_mode.clone());
        checks.insert("sideBarMenuItem".into(), sidebar.clone());
        checks.insert("tableOfContentsMenuItem".into(), toc.clone());
        checks.insert("tabBarMenuItem".into(), tabbar.clone());
        items.insert("commandPaletteMenuItem".into(), cmd_pal.clone());

        SubmenuBuilder::new(app, t("menu.view.view"))
            .item(&cmd_pal)
            .separator()
            .item(&read_only)
            .item(&src_mode)
            .item(&type_mode)
            .item(&focus_mode)
            .separator()
            .item(&sidebar)
            .item(&toc)
            .item(&tabbar)
            .separator()
            .item(&reload_img)
            .separator()
            .item(&devtools)
            .item(&reload_win)
            .build()
    }

    fn build_help_submenu(
        &self,
        app: &AppHandle<Wry>,
        items: &mut HashMap<String, MenuItem<Wry>>,
    ) -> tauri::Result<Submenu<Wry>> {
        let md_ref = new_item(app, "help.markdown-reference", &t("menu.help.markdownReference"), true, None)?;
        let changelog = new_item(app, "help.changelog", &t("menu.help.changelog"), true, None)?;
        let ask = new_item(app, "help.ask-question", &t("menu.help.askQuestion"), true, None)?;
        let bug = new_item(app, "help.report-bug", &t("menu.help.reportBug"), true, None)?;
        let source = new_item(app, "help.view-source", &t("menu.help.viewSource"), true, None)?;
        let follow = new_item(app, "help.follow-us", &t("menu.help.followUs"), true, None)?;
        let support = new_item(app, "help.support", &t("menu.help.support"), true, None)?;
        let license = new_item(app, "help.license", &t("menu.help.license"), true, None)?;
        let about = new_item(app, "help.about", &t("menu.help.about"), true, None)?;
        items.insert("aboutMenuItem".into(), about.clone());

        SubmenuBuilder::new(app, t("menu.help.help"))
            .item(&md_ref)
            .item(&changelog)
            .separator()
            .item(&ask)
            .item(&bug)
            .item(&source)
            .item(&follow)
            .separator()
            .item(&support)
            .item(&license)
            .separator()
            .item(&about)
            .build()
    }
}

pub fn build_dynamic_popup_menu(
    app: &AppHandle<Wry>,
    template: &[MenuTemplateItem],
) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    append_dynamic_items(app, &menu, template)?;
    Ok(menu)
}

fn predefined_item_for_role(
    app: &AppHandle<Wry>,
    role: &str,
    label: Option<&str>,
) -> tauri::Result<Option<PredefinedMenuItem<Wry>>> {
    let text = label.filter(|s| !s.is_empty());
    let item = match role.to_ascii_lowercase().as_str() {
        "separator" => Some(PredefinedMenuItem::separator(app)?),
        "copy" => Some(PredefinedMenuItem::copy(app, text)?),
        "cut" => Some(PredefinedMenuItem::cut(app, text)?),
        "paste" => Some(PredefinedMenuItem::paste(app, text)?),
        "selectall" => Some(PredefinedMenuItem::select_all(app, text)?),
        "undo" => Some(PredefinedMenuItem::undo(app, text)?),
        "redo" => Some(PredefinedMenuItem::redo(app, text)?),
        "minimize" => Some(PredefinedMenuItem::minimize(app, text)?),
        "close" => Some(PredefinedMenuItem::close_window(app, text)?),
        "quit" => Some(PredefinedMenuItem::quit(app, text)?),
        "hide" => Some(PredefinedMenuItem::hide(app, text)?),
        "hideothers" => Some(PredefinedMenuItem::hide_others(app, text)?),
        "showall" => Some(PredefinedMenuItem::show_all(app, text)?),
        _ => None,
    };
    Ok(item)
}

fn append_dynamic_items(
    app: &AppHandle<Wry>,
    target: &Menu<Wry>,
    items: &[MenuTemplateItem],
) -> tauri::Result<()> {
    for item in items {
        if item.visible == Some(false) {
            continue;
        }
        let kind = item.item_type.as_deref().unwrap_or("normal");
        if kind == "separator" {
            target.append(&PredefinedMenuItem::separator(app)?)?;
            continue;
        }
        if item.id.is_none() {
            if let Some(role) = item.role.as_deref() {
                if let Some(predef) = predefined_item_for_role(app, role, item.label.as_deref())? {
                    target.append(&predef)?;
                    continue;
                }
            }
        }
        let label = item
            .label
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(item.role.as_deref())
            .unwrap_or("");
        let enabled = item.enabled.unwrap_or(true);
        let id = item
            .id
            .as_deref()
            .map(|i| format!("popup.{}", i))
            .unwrap_or_else(|| format!("popup.label:{}", label));

        if let Some(sub_items) = &item.submenu {
            let sub = build_dynamic_submenu(app, label, enabled, sub_items)?;
            target.append(&sub)?;
        } else if kind == "checkbox" || kind == "radio" {
            let chk = new_check(
                app,
                &id,
                label,
                enabled,
                item.checked.unwrap_or(false),
                item.accelerator.clone(),
            )?;
            target.append(&chk)?;
        } else {
            let mi = new_item(app, &id, label, enabled, item.accelerator.clone())?;
            target.append(&mi)?;
        }
    }
    Ok(())
}

fn build_dynamic_submenu(
    app: &AppHandle<Wry>,
    title: &str,
    enabled: bool,
    items: &[MenuTemplateItem],
) -> tauri::Result<Submenu<Wry>> {
    let sub = Submenu::new(app, title, enabled)?;
    for item in items {
        if item.visible == Some(false) {
            continue;
        }
        let kind = item.item_type.as_deref().unwrap_or("normal");
        if kind == "separator" {
            sub.append(&PredefinedMenuItem::separator(app)?)?;
            continue;
        }
        if item.id.is_none() {
            if let Some(role) = item.role.as_deref() {
                if let Some(predef) = predefined_item_for_role(app, role, item.label.as_deref())? {
                    sub.append(&predef)?;
                    continue;
                }
            }
        }
        let label = item
            .label
            .as_deref()
            .filter(|s| !s.is_empty())
            .or(item.role.as_deref())
            .unwrap_or("");
        let item_enabled = item.enabled.unwrap_or(true);
        let id = item
            .id
            .as_deref()
            .map(|i| format!("popup.{}", i))
            .unwrap_or_else(|| format!("popup.label:{}", label));

        if let Some(nested) = &item.submenu {
            sub.append(&build_dynamic_submenu(app, label, item_enabled, nested)?)?;
        } else if kind == "checkbox" || kind == "radio" {
            sub.append(&new_check(
                app,
                &id,
                label,
                item_enabled,
                item.checked.unwrap_or(false),
                item.accelerator.clone(),
            )?)?;
        } else {
            sub.append(&new_item(
                app,
                &id,
                label,
                item_enabled,
                item.accelerator.clone(),
            )?)?;
        }
    }
    Ok(sub)
}
