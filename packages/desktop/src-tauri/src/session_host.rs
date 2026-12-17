use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tauri::menu::Menu;
use tauri::{
    AppHandle, DragDropEvent, Emitter, LogicalPosition, LogicalSize, Manager, Monitor, Position,
    Size, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent, Wry,
};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult};
use tokio::sync::{mpsc, oneshot};

use crate::app_state_types::*;
use crate::application_state::*;
use crate::cli::{parse_args, resolve_arg_path, CliArgs};
use crate::clipboard::{self, ClipboardImageWriteOptions, ClipboardManager};
use crate::config::{
    self, export_extension, get_theme_background_color, is_dark_theme_id, GITHUB_REPO_URL,
    IMAGE_EXTENSIONS, MARKDOWN_EXTENSIONS, PANDOC_EXTENSIONS, URL_REG,
};
use crate::data_center::DataCenterStore;
use crate::encoding::FileEncoding;
use crate::filesystem::{
    atomic_write_bytes, clean_path_string, confirm_and_trash_item, contains_path,
    content_sha256_bytes, copy_recursive, copy_with_content_hash, is_directory,
    is_executable_file, is_file, is_image_file, is_markdown_file, is_same_path,
    move_path_no_overwrite, normalize_and_resolve_path, relocate_path, resolve_absolute_path,
    resolve_local_link_target, search_files_and_dir, stat_path, system_time_ms, DirOrImageEntry,
    DocumentWriteCoordinator,
};
use crate::fonts;
use crate::i18n::{
    get_current_language, get_supported_languages, get_system_locale, is_language_supported,
    load_translations, match_supported_language, set_language, t, t_with,
};
use crate::keyboard::{get_keyboard_info, KeybindingsManager};
use crate::lock_unpoisoned;
use crate::markdown::{
    load_cli_markdown_file, load_markdown_file, normalize_cli_markdown_path,
    normalize_markdown_path, write_markdown_file_returning_baseline, DiskBaseline,
    MarkdownDocumentRaw, SaveFormatState,
};
use crate::menu::{
    build_dynamic_popup_menu, AppMenuManager, MenuPopupPosition, MenuTemplateItem,
    SelectionFormatState,
};
use crate::net_fetch::{build_plantuml_url, fetch_image, fetch_link_html};
use crate::pandoc::{
    format_export_warning_message, import_warning_title, pandoc_convert, pandoc_exists,
    pandoc_export_file, resolve_pandoc_command, PandocExportPayload, PandocReaderOptions,
    PANDOC_EXPORT_FORMATS,
};
use crate::paths::{build_boot_info, AppEnvironment};
use crate::pdf_export::{export_window_to_pdf, show_print_ui, PdfExportOptions};
use crate::preferences::{should_use_dark_colors, PreferenceUpdateResult, PreferencesStore};
use crate::project_roots::{file_location_key, resolve_existing_path, ProjectRoots};
use crate::recent_documents::{RecentDocument, RecentDocumentsStore};
use crate::ripgrep::{RipgrepManager, RipgrepRequest};
use crate::screenshot;
use crate::shell_ops::{
    command_exists, needs_unsafe_executable_confirm, open_external, open_path,
    show_item_in_folder, unsafe_executable_prompt,
};
use crate::sidebar_move::{rename_file_or_dir, sidebar_move_reason_message};
use crate::spellchecker::SpellcheckerManager;
use crate::uploader::{handle_upload, UploadRequest};
use crate::watcher::{FileWatcherManager, MarkdownFileDataPayload, WatchKind, WatchSinkEvent};

pub fn emit_to_window<S: serde::Serialize + Clone>(
    win: &WebviewWindow<Wry>,
    channel: &str,
    payload: S,
) {
    let _ = win.emit_to(win.label(), channel, payload);
}

pub fn emit_to_all_windows<S: serde::Serialize + Clone>(
    app: &AppHandle<Wry>,
    channel: &str,
    payload: S,
) {
    for win in app.webview_windows().values() {
        emit_to_window(win, channel, payload.clone());
    }
}

fn build_boot_init_script(
    host: &SessionHost,
    numeric_id: u64,
    label: &str,
    window_type: &str,
    url_query: &str,
    is_maximized: bool,
    is_fullscreen: bool,
) -> String {
    let boot_info = build_boot_info(&host.env);
    let mut payload = serde_json::to_value(&boot_info).unwrap_or_else(|_| json!({}));
    let lang = get_current_language();
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("windowId".into(), json!(numeric_id));
        obj.insert("windowLabel".into(), json!(label));
        obj.insert("windowType".into(), json!(window_type));
        obj.insert("urlQuery".into(), json!(url_query));
        obj.insert("keybindings".into(), json!(host.keybindings.get_all_keys()));
        if let Ok(kb_info) = serde_json::to_value(get_keyboard_info()) {
            obj.insert("keyboardInfo".into(), kb_info);
        }
        obj.insert("preferences".into(), Value::Object(host.preferences.get_all()));
        obj.insert("userData".into(), Value::Object(host.data_center.get_all()));
        obj.insert("language".into(), Value::String(lang.clone()));
        if lang != "en" {
            obj.insert("translations".into(), load_translations(&lang));
        }
        obj.insert("isMaximized".into(), Value::Bool(is_maximized));
        obj.insert("isFullScreen".into(), Value::Bool(is_fullscreen));
    }
    let payload_json = serde_json::to_string(&payload).unwrap_or_else(|_| "null".to_string());
    let query_json = serde_json::to_string(url_query).unwrap_or_else(|_| "\"\"".to_string());
    format!(
        "window.__MARKTEXT_TAURI_BOOT__ = {payload_json};\
try {{ if (!window.location.search && window.history && window.history.replaceState) {{ \
window.history.replaceState(null, '', window.location.pathname + '?' + {query_json} + (window.location.hash || '')); \
}} }} catch (_err) {{}}\
window.addEventListener('error', function (ev) {{ \
try {{ if (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke) {{ \
window.__TAURI_INTERNALS__.invoke('mt_send', {{ channel: 'mt::log', args: ['error', '[early-error]', String(ev.message || ''), String(ev.filename || ''), String(ev.lineno), String(ev.colno), String(ev.error && ev.error.stack || '')] }}); \
}} }} catch (_) {{}} \
}}); \
window.addEventListener('unhandledrejection', function (ev) {{ \
try {{ if (window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke) {{ \
window.__TAURI_INTERNALS__.invoke('mt_send', {{ channel: 'mt::log', args: ['error', '[early-rejection]', String(ev.reason && ev.reason.stack || ev.reason || '')] }}); \
}} }} catch (_) {{}} \
}});"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    Editor,
    Settings,
}

impl WindowKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            WindowKind::Editor => "editor",
            WindowKind::Settings => "settings",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct FileOpenOptions {
    pub read_only: Option<bool>,
    pub selected: Option<bool>,
    pub anchor: Option<String>,
    pub cursor: Option<Value>,
    pub preview: Option<bool>,
    pub request_id: Option<u64>,
    pub allow_missing: bool,
}

#[derive(Debug, Clone)]
pub struct StartupPath {
    pub path: String,
    pub is_dir: bool,
    pub read_only: bool,
    pub allow_missing: bool,
}

#[derive(Debug, Clone)]
pub struct PreparedSessionWindow {
    pub snapshot: WindowSnapshot,
    pub contents: Vec<RegisteredDocumentContent>,
    pub restore_geometry: bool,
    pub statuses: Vec<DocumentStatusEntry>,
    pub openable: bool,
    pub remember_paths: Vec<String>,
}

pub struct PendingCheckpoint {
    pub transaction_id: String,
    pub sender: oneshot::Sender<Result<WindowSnapshot, String>>,
}

pub struct WindowMeta {
    pub numeric_id: u64,
    pub label: String,
    pub kind: WindowKind,
    pub session_id: Option<String>,
    pub project_roots: ProjectRoots,
    pub opened_files: Vec<String>,
    pub ready_renderer: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    pub always_on_top: bool,
    pub geometry: Option<WindowGeometryState>,
    pub geometry_seq: u64,
    pub preview_document_id: Option<String>,
    pub latest_preview_req_id: Option<u64>,
    pub active_popup_id: Option<String>,
    pub untitled_counter: u64,
    pub statuses: Vec<DocumentStatusEntry>,
    pub persistence_available: bool,
}

#[derive(Default)]
pub struct WindowRegistry {
    pub by_label: HashMap<String, WindowMeta>,
    pub numeric_to_label: HashMap<u64, String>,
    pub session_to_label: HashMap<String, String>,
    pub activity: Vec<String>,
    pub active_label: Option<String>,
    pub last_popup_label: Option<String>,
    pub force_closing: HashSet<String>,
    pub startup_window_ids: HashSet<String>,
    pub startup_active_id: Option<String>,
    pub startup_warning: Option<String>,
    pub quitting: bool,
}

impl WindowRegistry {
    fn touch_activity(&mut self, label: &str) {
        self.activity.retain(|l| l != label);
        self.activity.push(label.to_string());
        self.active_label = Some(label.to_string());
    }

    fn remove_activity(&mut self, label: &str) {
        self.activity.retain(|l| l != label);
        if self.active_label.as_deref() == Some(label) {
            self.active_label = self.activity.last().cloned();
        }
        if self.last_popup_label.as_deref() == Some(label) {
            self.last_popup_label = None;
        }
    }

    pub fn active_editor_label(&self) -> Option<String> {
        if let Some(active) = &self.active_label {
            if self
                .by_label
                .get(active)
                .is_some_and(|m| m.kind == WindowKind::Editor)
            {
                return Some(active.clone());
            }
        }
        self.activity
            .iter()
            .rev()
            .find(|l| {
                self.by_label
                    .get(*l)
                    .is_some_and(|m| m.kind == WindowKind::Editor)
            })
            .cloned()
    }
}

pub struct SessionHost {
    pub env: AppEnvironment,
    pub preferences: Arc<PreferencesStore>,
    pub data_center: Arc<DataCenterStore>,
    pub keybindings: Arc<KeybindingsManager>,
    pub spellchecker: Arc<SpellcheckerManager>,
    pub clipboard: Arc<ClipboardManager>,
    pub app_menu: Arc<AppMenuManager>,
    pub ripgrep: Arc<RipgrepManager>,
    pub watcher: Arc<FileWatcherManager>,
    pub doc_writes: Arc<DocumentWriteCoordinator>,
    pub recent_docs: Arc<RecentDocumentsStore>,

    pub service: Mutex<CheckpointService>,
    pub windows: Mutex<WindowRegistry>,
    pub pending_checkpoints: Mutex<HashMap<String, PendingCheckpoint>>,
    pub next_numeric_id: AtomicU64,
    pub focus_flush_seq: AtomicU64,
    pub close_lock: tokio::sync::Mutex<()>,
    pub tab_close_lock: tokio::sync::Mutex<()>,
    pub open_queue_lock: tokio::sync::Mutex<()>,
    pub window_op_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub checkpoint_op_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub initial_state: ApplicationState,
    pub state_load_ok: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveDialogRequest {
    title: Option<String>,
    default_path: Option<String>,
    filters: Option<Vec<DialogFilterInput>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DialogFilterInput {
    name: String,
    extensions: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FrontendPandocExportPayload {
    github_alerts: Option<bool>,
    target: String,
    markdown: String,
    title: String,
    pathname: String,
    super_sub_script: bool,
    footnote: bool,
    tex_math_dollars: bool,
    tex_math_gfm: bool,
    tex_math_single_backslash: bool,
    tex_math_double_backslash: bool,
    fancy_lists: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FrontendExportPayload {
    #[serde(rename = "type")]
    kind: String,
    title: Option<String>,
    content: Option<String>,
    pathname: Option<String>,
    page_options: Option<Value>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SidebarMoveReqInput {
    root_key: String,
    #[serde(alias = "sourcePath")]
    source: String,
    target_directory: String,
}

impl SessionHost {
    pub fn new(
        env: AppEnvironment,
    ) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<WatchSinkEvent>), String> {
        let preferences = Arc::new(PreferencesStore::new(&env.paths.preferences_path));
        if preferences.read_only {
            let hint = t("error.configSchemaViolation");
            log::warn!(
                "{}",
                t_with("error.initializationFailed", &[("hint", hint.as_str())])
            );
        }

        let data_center = Arc::new(DataCenterStore::new(
            &env.paths.data_center_path,
            &env.paths.user_data_path,
        ));
        let keybindings = Arc::new(KeybindingsManager::new(
            &env.paths.user_data_path,
            env.safe_mode,
        ));

        let spell_enabled =
            !env.disable_spellcheck && preferences.get_bool("spellcheckerEnabled", false);
        let spell_lang = preferences.get_string("spellcheckerLanguage", "en-US");
        let spellchecker = Arc::new(SpellcheckerManager::new(
            &env.paths.user_data_path,
            spell_enabled,
            spell_lang,
        ));

        let clipboard = Arc::new(ClipboardManager::new());
        let recent_docs = Arc::new(RecentDocumentsStore::new(&env.paths.user_data_path));
        let app_menu = Arc::new(AppMenuManager::new(
            preferences.clone(),
            keybindings.clone(),
            recent_docs.clone(),
        ));
        let ripgrep = Arc::new(RipgrepManager::new(env.paths.ripgrep_binary.clone()));
        let (watch_tx, watch_rx) = mpsc::unbounded_channel();
        let watcher = FileWatcherManager::new(preferences.clone(), watch_tx);
        let doc_writes = Arc::new(DocumentWriteCoordinator::default());

        let metadata_store = ApplicationStateStore::new(&env.paths.user_data_path);
        let recovery_store = RecoveryStore::new(&env.paths.user_data_path);
        let (initial_state, state_load_ok) = metadata_store.load();

        let runtime_state = ApplicationState {
            schema_version: 1,
            revision: initial_state.revision,
            updated_at_ms: initial_state.updated_at_ms,
            session: SessionState {
                id: create_state_id(),
                lifecycle: "running".to_string(),
                windows: Vec::new(),
                active_window_id: None,
                last_window: None,
            },
            last_active_workspace_id: initial_state.last_active_workspace_id.clone(),
            recent_workspaces: initial_state.recent_workspaces.clone(),
            recent_empty_window_layout: initial_state.recent_empty_window_layout.clone(),
        };

        let service = CheckpointService::new(runtime_state, metadata_store, recovery_store);

        let host = Arc::new(Self {
            env,
            preferences,
            data_center,
            keybindings,
            spellchecker,
            clipboard,
            app_menu,
            ripgrep,
            watcher,
            doc_writes,
            recent_docs,
            service: Mutex::new(service),
            windows: Mutex::new(WindowRegistry::default()),
            pending_checkpoints: Mutex::new(HashMap::new()),
            next_numeric_id: AtomicU64::new(1),
            focus_flush_seq: AtomicU64::new(0),
            close_lock: tokio::sync::Mutex::new(()),
            tab_close_lock: tokio::sync::Mutex::new(()),
            open_queue_lock: tokio::sync::Mutex::new(()),
            window_op_locks: Mutex::new(HashMap::new()),
            checkpoint_op_locks: Mutex::new(HashMap::new()),
            initial_state,
            state_load_ok,
        });

        host.initialize_language();
        host.initialize_theme();

        Ok((host, watch_rx))
    }

    fn initialize_language(&self) {
        let stored = self.preferences.get_string("language", "");
        let lang = if !stored.is_empty() && is_language_supported(&stored) {
            stored
        } else {
            let resolved = if !stored.is_empty() {
                match_supported_language(&stored)
            } else {
                None
            }
            .or_else(|| match_supported_language(&get_system_locale()))
            .unwrap_or_else(|| "en".to_string());
            let _ = self
                .preferences
                .update_patch(&json!({ "language": resolved }));
            resolved
        };
        set_language(&lang);
    }

    fn initialize_theme(&self) {
        let follow = self.preferences.get_bool("followSystemTheme", false);
        if !follow {
            return;
        }
        let current = self.preferences.get_string("theme", "light");
        let light = self.preferences.get_string("lightModeTheme", "light");
        let dark = self.preferences.get_string("darkModeTheme", "dark");
        let sys_dark = should_use_dark_colors();
        if is_dark_theme_id(Some(&current)) != sys_dark {
            let next = if sys_dark { dark } else { light };
            let _ = self.preferences.update_patch(&json!({ "theme": next }));
        }
    }

    fn window_op_lock(&self, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = lock_unpoisoned(&self.window_op_locks);
        guard
            .entry(session_id.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    fn checkpoint_op_lock(&self, session_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = lock_unpoisoned(&self.checkpoint_op_locks);
        guard
            .entry(session_id.to_string())
            .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    fn default_save_format(&self) -> SaveFormatState {
        let eol = self.preferences.get_preferred_eol().to_string();
        SaveFormatState {
            encoding: FileEncoding {
                encoding: self.preferences.get_string("defaultEncoding", "utf8"),
                is_bom: false,
            },
            adjust_line_ending_on_save: eol == "crlf",
            line_ending: eol,
            trim_trailing_newline: self.preferences.get_i64("trimTrailingNewline", 2),
        }
    }

    fn blank_document(&self, markdown: &str, title: &str) -> DocumentSnapshot {
        DocumentSnapshot {
            id: create_state_id(),
            title: title.to_string(),
            resource: DocumentResource::Untitled,
            content: if markdown.is_empty() {
                DocumentContentState::Empty
            } else {
                DocumentContentState::Recovery {
                    content_revision: 1,
                }
            },
            read_only: false,
            save_format: self.default_save_format(),
            view: None,
        }
    }

    fn blank_window(&self) -> WindowSnapshot {
        let now = now_ms();
        let prefs_map = self.preferences.get_all();
        WindowSnapshot {
            id: create_state_id(),
            updated_at_ms: now,
            last_activated_at_ms: now,
            workspace: None,
            geometry: WindowGeometryState {
                normal_bounds: Bounds {
                    x: 0,
                    y: 0,
                    width: 1200,
                    height: 800,
                },
                maximized: false,
                display_id: None,
            },
            layout: create_default_layout(&prefs_map),
            project_view: ProjectViewState::default(),
            documents: Vec::new(),
            active_document_id: None,
        }
    }

    fn read_document(
        &self,
        pathname: &str,
        options: &FileOpenOptions,
        id: Option<String>,
    ) -> Result<(DocumentSnapshot, RegisteredDocumentContent), String> {
        let doc_id = id.unwrap_or_else(create_state_id);
        let default_enc = self.preferences.get_string("defaultEncoding", "utf8");
        let preferred_eol = self.preferences.get_preferred_eol();
        let auto_guess = self.preferences.get_bool("autoGuessEncoding", true);
        let trim_tnl = self.preferences.get_i64("trimTrailingNewline", 2);
        let auto_norm = self.preferences.get_bool("autoNormalizeLineEndings", false);
        let default_open_read = self.preferences.get_string("defaultOpenMode", "edit") == "read";

        let raw = if options.allow_missing && !options.read_only.unwrap_or(false) {
            load_cli_markdown_file(
                pathname,
                &default_enc,
                preferred_eol,
                auto_guess,
                trim_tnl,
                auto_norm,
            )?
        } else {
            load_markdown_file(pathname, preferred_eol, auto_guess, trim_tnl, auto_norm)?
        };

        let location = create_file_location(&raw.pathname)?;
        let read_only = options
            .read_only
            .unwrap_or(!raw.is_pending_creation && default_open_read);
        let doc = DocumentSnapshot {
            id: doc_id.clone(),
            title: raw.filename,
            resource: DocumentResource::File {
                location,
                pending_creation: raw.is_pending_creation,
            },
            content: if raw.is_pending_creation {
                DocumentContentState::Empty
            } else {
                DocumentContentState::Disk {
                    baseline: raw.raw_baseline,
                }
            },
            read_only,
            save_format: SaveFormatState {
                encoding: raw.encoding,
                line_ending: raw.line_ending,
                adjust_line_ending_on_save: raw.adjust_line_ending_on_save,
                trim_trailing_newline: raw.trim_trailing_newline,
            },
            view: None,
        };
        Ok((
            doc,
            RegisteredDocumentContent {
                document_id: doc_id,
                markdown: raw.markdown,
                content_revision: None,
                baseline: None,
                saved: None,
            },
        ))
    }

    pub fn startup_cli_paths(args: &CliArgs, cwd: &str) -> Vec<StartupPath> {
        let mut out = Vec::new();
        for raw in &args.positional {
            let resolved = resolve_arg_path(cwd, raw);
            let resolved_str = resolved.to_string_lossy().into_owned();
            if let Some(info) = normalize_cli_markdown_path(&resolved_str) {
                out.push(StartupPath {
                    path: info.path,
                    is_dir: info.is_dir,
                    read_only: args.read_only,
                    allow_missing: info.allow_missing,
                });
            }
        }
        out
    }

    pub fn start_initial_windows(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        cli_args: &CliArgs,
    ) -> Result<(), String> {
        let paths = Self::startup_cli_paths(cli_args, &self.env.paths.cwd);
        let prefs_map = self.preferences.get_all();
        let startup_action = self.preferences.get_string("startUpAction", "restoreAll");
        let default_dir = self.preferences.get_string("defaultDirectoryToOpen", "");

        let mut configured_workspace: Option<WorkspaceDescriptor> = None;
        if startup_action == "folder" && !default_dir.is_empty() && is_directory(&default_dir) {
            if fs::read_dir(&default_dir).is_ok() {
                configured_workspace = create_workspace_descriptor(&[default_dir.clone()]);
            }
        }
        if paths.is_empty() && startup_action == "folder" && configured_workspace.is_none() {
            let warn = format!("{}: {}", t("sideBar.tree.unavailableFolder"), default_dir);
            lock_unpoisoned(&self.windows).startup_warning = Some(warn);
        }

        let explicit_targets: Vec<ExplicitTarget> = paths
            .iter()
            .filter_map(|item| {
                if item.is_dir {
                    create_workspace_descriptor(&[item.path.clone()])
                        .map(|workspace| ExplicitTarget::Folder { workspace })
                } else {
                    Some(ExplicitTarget::File {
                        pathname: item.path.clone(),
                        read_only: item.read_only,
                    })
                }
            })
            .collect();

        let explicit_arg = if explicit_targets.is_empty() {
            None
        } else {
            Some((explicit_targets.as_slice(), cli_args.new_window))
        };

        let selected = build_startup_plan(
            &self.initial_state,
            &prefs_map,
            explicit_arg,
            configured_workspace.as_ref(),
            &HashMap::new(),
        );

        let recovery_store = RecoveryStore::new(&self.env.paths.user_data_path);
        let mut recovery_records: HashMap<String, Vec<RecoveryRecord>> = HashMap::new();
        for plan in &selected {
            if let StartupWindowPlan::Restore { snapshot, .. } = plan {
                let recs = recovery_store.read_window(&snapshot.id);
                recovery_records.insert(snapshot.id.clone(), recs);
            }
        }

        let plans = build_startup_plan(
            &self.initial_state,
            &prefs_map,
            explicit_arg,
            configured_workspace.as_ref(),
            &recovery_records,
        );

        let mut prepared_windows = Vec::new();
        for plan in plans {
            let recs = match &plan {
                StartupWindowPlan::Restore { snapshot, .. } => recovery_records
                    .get(&snapshot.id)
                    .map(|v| v.as_slice())
                    .unwrap_or(&[]),
                _ => &[],
            };
            let prep = self.prepare_plan(plan, &paths, recs);
            if prep.openable {
                prepared_windows.push(prep);
            }
        }

        if prepared_windows.is_empty() {
            prepared_windows.push(self.prepare_new_window(None, &[], &[], &HashMap::new()));
        }

        let startup_active = self
            .initial_state
            .session
            .active_window_id
            .clone()
            .filter(|id| prepared_windows.iter().any(|w| w.snapshot.id == *id));

        {
            let mut reg = lock_unpoisoned(&self.windows);
            for w in &prepared_windows {
                reg.startup_window_ids.insert(w.snapshot.id.clone());
            }
            reg.startup_active_id = startup_active;
        }

        for prep in prepared_windows {
            self.create_editor_window_from_prepared(app, prep)?;
        }

        Ok(())
    }

    fn prepare_plan(
        &self,
        plan: StartupWindowPlan,
        paths: &[StartupPath],
        records: &[RecoveryRecord],
    ) -> PreparedSessionWindow {
        match plan {
            StartupWindowPlan::Explicit { targets } => {
                let mut folders = Vec::new();
                let mut files = Vec::new();
                for target in targets {
                    match target {
                        ExplicitTarget::Folder { workspace } => {
                            for root in workspace.roots {
                                folders.push(root.location.path);
                            }
                        }
                        ExplicitTarget::File { pathname, .. } => files.push(pathname),
                    }
                }
                let mut options = HashMap::new();
                for item in paths {
                    options.insert(
                        item.path.clone(),
                        FileOpenOptions {
                            read_only: Some(item.read_only),
                            allow_missing: item.allow_missing,
                            ..Default::default()
                        },
                    );
                }
                let workspace = create_workspace_descriptor(&folders);
                let mut prep = if let Some(ws) = workspace {
                    self.prepare_explicit_workspace(ws, &files, &options)
                } else {
                    self.prepare_new_window(None, &files, &[], &options)
                };
                prep.remember_paths = folders.into_iter().chain(files).collect();
                prep
            }
            StartupWindowPlan::Empty { layout } => {
                let mut prep = self.prepare_new_window(None, &[], &[], &HashMap::new());
                prep.snapshot.layout = layout;
                prep
            }
            StartupWindowPlan::Workspace {
                workspace,
                files,
                active_file_key,
                project_view,
                layout,
            } => {
                let mut file_paths = Vec::new();
                let mut options = HashMap::new();
                for f in &files {
                    file_paths.push(f.location.path.clone());
                    options.insert(
                        f.location.path.clone(),
                        FileOpenOptions {
                            read_only: Some(f.read_only),
                            ..Default::default()
                        },
                    );
                }
                let mut prep = self.prepare_new_window(None, &file_paths, &[], &options);
                prep.remember_paths.clear();
                prep.snapshot.workspace = Some(workspace);
                prep.snapshot.layout = layout;
                prep.snapshot.project_view = project_view;
                for doc in &mut prep.snapshot.documents {
                    if let DocumentResource::File { location, .. } = &doc.resource {
                        if let Some(f) = files.iter().find(|f| f.location.key == location.key) {
                            doc.view = f.view.clone();
                        }
                        if active_file_key.as_deref() == Some(location.key.as_str()) {
                            prep.snapshot.active_document_id = Some(doc.id.clone());
                        }
                    }
                }
                prep
            }
            StartupWindowPlan::Restore {
                mut snapshot,
                restore_geometry,
            } => {
                let mut contents = Vec::new();
                let mut documents = Vec::new();
                let mut statuses = Vec::new();

                for mut document in snapshot.documents {
                    match &document.content {
                        DocumentContentState::Recovery { content_revision } => {
                            let rec = records.iter().find_map(|r| match r {
                                RecoveryRecord::Dirty {
                                    document_id,
                                    content_revision: rev,
                                    markdown,
                                    baseline,
                                    ..
                                } if *document_id == document.id && *rev == *content_revision => {
                                    Some((markdown.clone(), baseline.clone()))
                                }
                                _ => None,
                            });
                            let Some((markdown, rec_baseline)) = rec else {
                                log::warn!("Recovery content unavailable: {}", document.id);
                                continue;
                            };
                            let mut content = RegisteredDocumentContent {
                                document_id: document.id.clone(),
                                markdown,
                                content_revision: Some(*content_revision),
                                baseline: rec_baseline.clone(),
                                saved: None,
                            };
                            let mut disk_missing = false;
                            let mut disk_conflict = false;
                            if let DocumentResource::File {
                                location,
                                pending_creation,
                            } = &document.resource
                            {
                                let opts = FileOpenOptions {
                                    read_only: Some(document.read_only),
                                    ..Default::default()
                                };
                                match self.read_document(
                                    &location.path,
                                    &opts,
                                    Some(document.id.clone()),
                                ) {
                                    Ok((disk_doc, disk_content)) => {
                                        let disk_base = match &disk_doc.content {
                                            DocumentContentState::Disk { baseline } => {
                                                Some(baseline)
                                            }
                                            _ => None,
                                        };
                                        disk_conflict = match &rec_baseline {
                                            Some(rb) if rb.exists() => match disk_base {
                                                Some(db) if db.exists() => {
                                                    rb.raw_sha256() != db.raw_sha256()
                                                }
                                                _ => true,
                                            },
                                            _ => disk_base.is_some_and(|db| db.exists()),
                                        };
                                        if !*pending_creation {
                                            content.saved =
                                                Some((disk_doc, disk_content.markdown));
                                        }
                                    }
                                    Err(_) => {
                                        disk_missing = true;
                                    }
                                }
                            }
                            documents.push(document);
                            contents.push(content);
                            statuses.push(DocumentStatusEntry {
                                document_id: documents.last().unwrap().id.clone(),
                                disk_missing,
                                disk_conflict,
                            });
                        }
                        DocumentContentState::Empty => {
                            let id = document.id.clone();
                            documents.push(document);
                            contents.push(RegisteredDocumentContent {
                                document_id: id,
                                markdown: String::new(),
                                content_revision: None,
                                baseline: None,
                                saved: None,
                            });
                        }
                        DocumentContentState::Disk { .. } => {
                            if let DocumentResource::File { location, .. } = &document.resource {
                                let opts = FileOpenOptions {
                                    read_only: Some(document.read_only),
                                    ..Default::default()
                                };
                                match self.read_document(
                                    &location.path,
                                    &opts,
                                    Some(document.id.clone()),
                                ) {
                                    Ok((mut loaded_doc, loaded_content)) => {
                                        loaded_doc.view = document.view.take();
                                        documents.push(loaded_doc);
                                        contents.push(loaded_content);
                                    }
                                    Err(err) => {
                                        log::warn!(
                                            "Ordinary file unavailable during restoration: {}",
                                            err
                                        );
                                    }
                                }
                            }
                        }
                    }
                }

                let openable = !documents.is_empty() || snapshot.workspace.is_some();
                if documents.is_empty() {
                    let blank = self.blank_document("", "Untitled-1");
                    let id = blank.id.clone();
                    documents.push(blank);
                    contents.push(RegisteredDocumentContent {
                        document_id: id,
                        markdown: String::new(),
                        content_revision: None,
                        baseline: None,
                        saved: None,
                    });
                }
                if !documents
                    .iter()
                    .any(|d| Some(d.id.as_str()) == snapshot.active_document_id.as_deref())
                {
                    snapshot.active_document_id = Some(documents[0].id.clone());
                }
                snapshot.documents = documents;
                PreparedSessionWindow {
                    snapshot,
                    contents,
                    restore_geometry,
                    statuses,
                    openable,
                    remember_paths: Vec::new(),
                }
            }
        }
    }

    pub fn prepare_new_window(
        &self,
        root: Option<&str>,
        files: &[String],
        markdowns: &[String],
        options: &HashMap<String, FileOpenOptions>,
    ) -> PreparedSessionWindow {
        if let Some(root_dir) = root {
            if let Some(ws) = create_workspace_descriptor(&[root_dir.to_string()]) {
                return self.prepare_explicit_workspace(ws, files, options);
            }
        }

        let mut snapshot = self.blank_window();
        let mut contents = Vec::new();
        for pathname in files {
            let opts = options.get(pathname).cloned().unwrap_or_default();
            match self.read_document(pathname, &opts, None) {
                Ok((doc, content)) => {
                    let dup = snapshot.documents.iter().any(|existing| {
                        matches!(
                            (&existing.resource, &doc.resource),
                            (
                                DocumentResource::File { location: a, .. },
                                DocumentResource::File { location: b, .. }
                            ) if a.key == b.key
                        )
                    });
                    if dup {
                        continue;
                    }
                    snapshot.documents.push(doc);
                    contents.push(content);
                }
                Err(err) => {
                    log::warn!("Failed to read {}: {}", pathname, err);
                }
            }
        }

        for text in markdowns {
            let title = format!("Untitled-{}", snapshot.documents.len() + 1);
            let doc = self.blank_document(text, &title);
            let id = doc.id.clone();
            snapshot.documents.push(doc);
            contents.push(RegisteredDocumentContent {
                document_id: id,
                markdown: text.clone(),
                content_revision: None,
                baseline: None,
                saved: None,
            });
        }

        if snapshot.documents.is_empty() {
            let doc = self.blank_document("", "Untitled-1");
            let id = doc.id.clone();
            snapshot.documents.push(doc);
            contents.push(RegisteredDocumentContent {
                document_id: id,
                markdown: String::new(),
                content_revision: None,
                baseline: None,
                saved: None,
            });
        }

        snapshot.active_document_id = Some(snapshot.documents[0].id.clone());
        PreparedSessionWindow {
            snapshot,
            contents,
            restore_geometry: false,
            statuses: Vec::new(),
            openable: true,
            remember_paths: files.to_vec(),
        }
    }

    fn prepare_explicit_workspace(
        &self,
        workspace: WorkspaceDescriptor,
        files: &[String],
        options: &HashMap<String, FileOpenOptions>,
    ) -> PreparedSessionWindow {
        let state = lock_unpoisoned(&self.service).get_state();
        let prefs = self.preferences.get_all();
        let plan = build_workspace_plan(&workspace, &state, &prefs);
        let mut prepared = self.prepare_plan(plan, &[], &[]);
        prepared.snapshot.layout.sidebar.visible = true;
        prepared.snapshot.layout.sidebar.active_view = "files".to_string();

        let mut ro_overrides = HashMap::new();
        for (pathname, opts) in options {
            if let Some(ro) = opts.read_only {
                if let Ok(loc) = create_file_location(pathname) {
                    ro_overrides.insert(loc.key, ro);
                }
            }
        }
        for doc in &mut prepared.snapshot.documents {
            if let DocumentResource::File { location, .. } = &doc.resource {
                if let Some(&ro) = ro_overrides.get(&location.key) {
                    doc.read_only = ro;
                }
            }
        }

        for pathname in files {
            let opts = options.get(pathname).cloned().unwrap_or_default();
            match self.read_document(pathname, &opts, None) {
                Ok((loaded_doc, loaded_content)) => {
                    let existing_id = prepared.snapshot.documents.iter().find_map(|d| {
                        match (&d.resource, &loaded_doc.resource) {
                            (
                                DocumentResource::File { location: a, .. },
                                DocumentResource::File { location: b, .. },
                            ) if a.key == b.key => Some(d.id.clone()),
                            _ => None,
                        }
                    });
                    if let Some(ex_id) = existing_id {
                        prepared.snapshot.active_document_id = Some(ex_id);
                        continue;
                    }
                    prepared.snapshot.documents.retain(|d| {
                        !matches!(
                            (&d.resource, &d.content),
                            (DocumentResource::Untitled, DocumentContentState::Empty)
                        )
                    });
                    let live_ids: HashSet<String> = prepared
                        .snapshot
                        .documents
                        .iter()
                        .map(|d| d.id.clone())
                        .collect();
                    prepared
                        .contents
                        .retain(|c| live_ids.contains(&c.document_id));
                    prepared.snapshot.active_document_id = Some(loaded_doc.id.clone());
                    prepared.snapshot.documents.push(loaded_doc);
                    prepared.contents.push(loaded_content);
                }
                Err(err) => {
                    log::warn!("Failed to open {}: {}", pathname, err);
                }
            }
        }

        let mut remember: Vec<String> = workspace
            .roots
            .iter()
            .map(|r| r.location.path.clone())
            .collect();
        remember.extend(files.iter().cloned());
        prepared.remember_paths = remember;
        prepared
    }

    pub fn create_editor_window(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        root_dir: Option<&str>,
        files: &[String],
        markdowns: &[String],
        options: &HashMap<String, FileOpenOptions>,
    ) -> Result<String, String> {
        let prepared = self.prepare_new_window(root_dir, files, markdowns, options);
        self.create_editor_window_from_prepared(app, prepared)
    }

    pub fn create_editor_window_from_prepared(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        mut prepared: PreparedSessionWindow,
    ) -> Result<String, String> {
        let numeric_id = self.next_numeric_id.fetch_add(1, Ordering::SeqCst);
        let label = format!("editor-{}", numeric_id);
        let session_id = prepared.snapshot.id.clone();

        let code_font_family = self.preferences.get_string("codeFontFamily", "");
        let code_font_size = self.preferences.get_i64("codeFontSize", 14);
        let hide_scrollbar = self.preferences.get_bool("hideScrollbar", false);
        let theme = self.preferences.get_string("theme", "light");
        let title_bar_style = self.preferences.get_string("titleBarStyle", "custom");
        let source_code_mode = self.preferences.get_bool("sourceCodeModeEnabled", false);
        let initial_maximized = prepared.restore_geometry && prepared.snapshot.geometry.maximized;

        let url_query = build_window_query(
            numeric_id,
            WindowKind::Editor.as_str(),
            &self.env,
            &code_font_family,
            code_font_size,
            hide_scrollbar,
            &theme,
            &title_bar_style,
        );

        let init_script = build_boot_init_script(
            self,
            numeric_id,
            &label,
            WindowKind::Editor.as_str(),
            &url_query,
            initial_maximized,
            false,
        );

        let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html".into()))
            .title("MyMark")
            .inner_size(1200.0, 800.0)
            .min_inner_size(550.0, 350.0)
            .visible(false)
            .initialization_script(&init_script);

        if let Some(bg) = parse_hex_color(get_theme_background_color(Some(&theme))) {
            builder = builder.background_color(bg);
        }

        let use_native_decorations = if cfg!(target_os = "macos") {
            true
        } else {
            title_bar_style == "native"
        };
        builder = builder.decorations(use_native_decorations);

        #[cfg(target_os = "macos")]
        {
            use tauri::TitleBarStyle;
            if title_bar_style != "native" {
                builder = builder
                    .title_bar_style(TitleBarStyle::Overlay)
                    .hidden_title(true);
            }
        }

        let win = builder.build().map_err(|e| e.to_string())?;
        configure_webview_platform(&win);

        // Attach menu immediately only for native-decorated windows; custom titlebar builds lazily on popup.
        match self.app_menu.register_editor_window(
            app,
            &label,
            source_code_mode,
            use_native_decorations,
        ) {
            Ok(Some(menu)) => {
                let _ = win.set_menu(menu);
            }
            Ok(None) => {}
            Err(err) => {
                log::warn!("Failed to register editor menu: {}", err);
            }
        }

        // Restore window geometry before attaching session so initial state + geometry flush in one write.
        let mut restored_geom = None;
        if prepared.restore_geometry {
            let (displays, primary) = monitor_areas_for_window(&win);
            let fitted = fit_window_geometry(&prepared.snapshot.geometry, &displays, &primary);
            let _ = win.set_size(Size::Logical(LogicalSize::new(
                fitted.normal_bounds.width as f64,
                fitted.normal_bounds.height as f64,
            )));
            let _ = win.set_position(Position::Logical(LogicalPosition::new(
                fitted.normal_bounds.x as f64,
                fitted.normal_bounds.y as f64,
            )));
            if fitted.maximized {
                let _ = win.maximize();
            }
            restored_geom = Some(fitted);
        }
        let initial_geom = restored_geom.unwrap_or_else(|| capture_geometry(&win, None));
        prepared.snapshot.geometry = initial_geom.clone();

        // Attach prepared session + initial geometry in a single CheckpointService flush.
        let mut persistence_available = true;
        {
            let mut svc = lock_unpoisoned(&self.service);
            let ctx = svc.attach_window(prepared.snapshot.clone(), &prepared.contents)?;
            let flush_res = svc.flush(&session_id, &ctx.context_token);
            if !matches!(flush_res, PersistResult::Persisted { .. }) {
                persistence_available = false;
                log::warn!(
                    "Window initialized with unavailable recovery storage: {}",
                    session_id
                );
            }
        }

        // Restore ProjectRoots and watch opened files
        let mut project_roots = ProjectRoots::default();
        let root_paths: Vec<String> = prepared
            .snapshot
            .workspace
            .as_ref()
            .map(|w| w.roots.iter().map(|r| r.location.path.clone()).collect())
            .unwrap_or_default();
        if !root_paths.is_empty() {
            project_roots.restore(&root_paths);
        }

        let mut opened_files = Vec::new();
        for doc in &prepared.snapshot.documents {
            if let DocumentResource::File {
                location,
                pending_creation: false,
            } = &doc.resource
            {
                opened_files.push(location.canonical_path.clone());
                self.watcher
                    .watch(numeric_id, &location.canonical_path, WatchKind::File, None);
            }
        }

        for p in &prepared.remember_paths {
            self.app_menu.add_recently_used_document(app, p);
        }

        let is_max = win.is_maximized().unwrap_or(false);
        let is_full = win.is_fullscreen().unwrap_or(false);
        {
            let mut reg = lock_unpoisoned(&self.windows);
            reg.numeric_to_label.insert(numeric_id, label.clone());
            reg.session_to_label
                .insert(session_id.clone(), label.clone());
            reg.by_label.insert(
                label.clone(),
                WindowMeta {
                    numeric_id,
                    label: label.clone(),
                    kind: WindowKind::Editor,
                    session_id: Some(session_id),
                    project_roots,
                    opened_files,
                    ready_renderer: false,
                    maximized: is_max,
                    fullscreen: is_full,
                    always_on_top: false,
                    geometry: Some(initial_geom),
                    geometry_seq: 0,
                    preview_document_id: None,
                    latest_preview_req_id: None,
                    active_popup_id: None,
                    untitled_counter: 0,
                    statuses: prepared.statuses,
                    persistence_available,
                },
            );
            reg.touch_activity(&label);
        }

        self.install_window_event_handlers(app, &win, &label);
        Ok(label)
    }

    pub fn open_settings_window(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        category: Option<&str>,
    ) -> Result<String, String> {
        let existing_label = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label
                .values()
                .find(|m| m.kind == WindowKind::Settings)
                .map(|m| m.label.clone())
        };
        if let Some(label) = existing_label {
            if let Some(win) = app.get_webview_window(&label) {
                if let Some(cat) = category {
                    emit_to_window(&win, "settings::change-tab", cat);
                }
                bring_window_to_front(&win);
                return Ok(label);
            }
        }

        let numeric_id = self.next_numeric_id.fetch_add(1, Ordering::SeqCst);
        let label = format!("settings-{}", numeric_id);
        let code_font_family = self.preferences.get_string("codeFontFamily", "");
        let code_font_size = self.preferences.get_i64("codeFontSize", 14);
        let hide_scrollbar = self.preferences.get_bool("hideScrollbar", false);
        let theme = self.preferences.get_string("theme", "light");
        let title_bar_style = self.preferences.get_string("titleBarStyle", "custom");

        let type_str = match category.filter(|c| !c.is_empty()) {
            Some(cat) => format!("settings/{cat}"),
            None => "settings".to_string(),
        };
        let url_query = build_window_query(
            numeric_id,
            &type_str,
            &self.env,
            &code_font_family,
            code_font_size,
            hide_scrollbar,
            &theme,
            &title_bar_style,
        );

        let init_script = build_boot_init_script(
            self,
            numeric_id,
            &label,
            WindowKind::Settings.as_str(),
            &url_query,
            false,
            false,
        );

        let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::App("index.html".into()))
            .title(t("preferences.title"))
            .inner_size(950.0, 650.0)
            .min_inner_size(450.0, 350.0)
            .resizable(true)
            .minimizable(false)
            .center()
            .visible(true)
            .initialization_script(&init_script);

        if let Some(bg) = parse_hex_color(get_theme_background_color(Some(&theme))) {
            builder = builder.background_color(bg);
        }

        let use_native_decorations = if cfg!(target_os = "macos") {
            true
        } else {
            title_bar_style == "native"
        };
        builder = builder.decorations(use_native_decorations);

        #[cfg(target_os = "macos")]
        {
            use tauri::TitleBarStyle;
            if title_bar_style != "native" {
                builder = builder
                    .title_bar_style(TitleBarStyle::Overlay)
                    .hidden_title(true);
            }
        }

        let win = builder.build().map_err(|e| e.to_string())?;
        configure_webview_platform(&win);

        match self
            .app_menu
            .register_settings_window(app, &label, use_native_decorations)
        {
            Ok(Some(menu)) => {
                let _ = win.set_menu(menu);
            }
            Ok(None) => {}
            Err(err) => {
                log::warn!("Failed to register settings menu: {}", err);
            }
        }

        {
            let mut reg = lock_unpoisoned(&self.windows);
            reg.numeric_to_label.insert(numeric_id, label.clone());
            reg.by_label.insert(
                label.clone(),
                WindowMeta {
                    numeric_id,
                    label: label.clone(),
                    kind: WindowKind::Settings,
                    session_id: None,
                    project_roots: ProjectRoots::default(),
                    opened_files: Vec::new(),
                    ready_renderer: true,
                    maximized: false,
                    fullscreen: false,
                    always_on_top: false,
                    geometry: None,
                    geometry_seq: 0,
                    preview_document_id: None,
                    latest_preview_req_id: None,
                    active_popup_id: None,
                    untitled_counter: 0,
                    statuses: Vec::new(),
                    persistence_available: true,
                },
            );
            reg.touch_activity(&label);
        }

        self.install_window_event_handlers(app, &win, &label);
        Ok(label)
    }

    fn install_window_event_handlers(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        win: &WebviewWindow<Wry>,
        label: &str,
    ) {
        let host = self.clone();
        let app_handle = app.clone();
        let win_handle = win.clone();
        let win_label = label.to_string();

        win.on_window_event(move |event| match event {
            WindowEvent::Focused(focused) => {
                emit_to_window(
                    &win_handle,
                    "mt::window-active-status",
                    json!({ "status": *focused }),
                );
                if *focused {
                    let (session_id, quitting) = {
                        let mut reg = lock_unpoisoned(&host.windows);
                        reg.touch_activity(&win_label);
                        let sid = reg
                            .by_label
                            .get(&win_label)
                            .and_then(|m| m.session_id.clone());
                        (sid, reg.quitting)
                    };
                    if let (Some(sid), false) = (session_id, quitting) {
                        let seq = host.focus_flush_seq.fetch_add(1, Ordering::SeqCst) + 1;
                        let h = host.clone();
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(250)).await;
                            if h.focus_flush_seq.load(Ordering::SeqCst) != seq
                                || lock_unpoisoned(&h.windows).quitting
                            {
                                return;
                            }
                            let _ = tokio::task::spawn_blocking(move || {
                                let mut svc = lock_unpoisoned(&h.service);
                                if svc.get_window(&sid).is_some() {
                                    let _ = svc.commit_state(|mut state| {
                                        state.session = activate_session_window(
                                            state.session,
                                            &sid,
                                            now_ms(),
                                        );
                                        state
                                    });
                                }
                            })
                            .await;
                        });
                    }
                }
            }
            WindowEvent::Resized(_) | WindowEvent::Moved(_) => {
                let is_max = win_handle.is_maximized().unwrap_or(false);
                let is_full = win_handle.is_fullscreen().unwrap_or(false);
                let (prev_max, prev_full, is_editor, session_id, prev_geom, next_seq, quitting) = {
                    let mut reg = lock_unpoisoned(&host.windows);
                    let quitting = reg.quitting;
                    let Some(meta) = reg.by_label.get_mut(&win_label) else {
                        return;
                    };
                    let prev_max = meta.maximized;
                    let prev_full = meta.fullscreen;
                    meta.maximized = is_max;
                    meta.fullscreen = is_full;
                    meta.geometry_seq = meta.geometry_seq.wrapping_add(1);
                    (
                        prev_max,
                        prev_full,
                        meta.kind == WindowKind::Editor,
                        meta.session_id.clone(),
                        meta.geometry.clone(),
                        meta.geometry_seq,
                        quitting,
                    )
                };
                if is_max != prev_max {
                    let chan = if is_max {
                        "mt::window-maximize"
                    } else {
                        "mt::window-unmaximize"
                    };
                    emit_to_window(&win_handle, chan, ());
                }
                if is_full != prev_full {
                    let chan = if is_full {
                        "mt::window-enter-full-screen"
                    } else {
                        "mt::window-leave-full-screen"
                    };
                    emit_to_window(&win_handle, chan, ());
                }
                if is_editor && !quitting {
                    if let Some(sid) = session_id {
                        let captured = capture_geometry(&win_handle, prev_geom.as_ref());
                        {
                            let mut reg = lock_unpoisoned(&host.windows);
                            if let Some(meta) = reg.by_label.get_mut(&win_label) {
                                meta.geometry = Some(captured.clone());
                            }
                        }
                        let h = host.clone();
                        let lbl = win_label.clone();
                        tauri::async_runtime::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(220)).await;
                            let still_latest = {
                                let reg = lock_unpoisoned(&h.windows);
                                !reg.quitting
                                    && reg
                                        .by_label
                                        .get(&lbl)
                                        .is_some_and(|m| m.geometry_seq == next_seq)
                            };
                            if still_latest {
                                let _ = tokio::task::spawn_blocking(move || {
                                    let mut svc = lock_unpoisoned(&h.service);
                                    if svc.get_window(&sid).is_some() {
                                        let _ = svc.commit_state(|mut state| {
                                            for w in &mut state.session.windows {
                                                if w.id == sid {
                                                    w.geometry = captured.clone();
                                                }
                                            }
                                            state
                                        });
                                    }
                                })
                                .await;
                            }
                        });
                    }
                }
            }
            WindowEvent::ThemeChanged(theme) => {
                if host.preferences.get_bool("followSystemTheme", false) {
                    let sys_dark = matches!(theme, tauri::Theme::Dark);
                    let current = host.preferences.get_string("theme", "light");
                    let next = if sys_dark {
                        host.preferences.get_string("darkModeTheme", "dark")
                    } else {
                        host.preferences.get_string("lightModeTheme", "light")
                    };
                    if current != next {
                        let h = host.clone();
                        let app_c = app_handle.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = h.apply_preferences_patch(&app_c, &json!({ "theme": next }));
                        });
                    }
                }
            }
            WindowEvent::DragDrop(DragDropEvent::Enter { paths, .. }) => {
                let path_strings: Vec<String> =
                    paths.iter().map(|p| clean_path_string(p)).collect();
                emit_to_window(
                    &win_handle,
                    "mt::tauri-file-drag-enter",
                    json!({ "paths": path_strings }),
                );
            }
            WindowEvent::DragDrop(DragDropEvent::Leave) => {
                emit_to_window(&win_handle, "mt::tauri-file-drag-leave", json!({}));
            }
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, position }) => {
                let scale = win_handle.scale_factor().unwrap_or(1.0).max(0.5);
                let path_strings: Vec<String> =
                    paths.iter().map(|p| clean_path_string(p)).collect();
                emit_to_window(
                    &win_handle,
                    "mt::tauri-file-drop",
                    json!({
                        "paths": path_strings,
                        "x": position.x / scale,
                        "y": position.y / scale,
                    }),
                );
            }
            WindowEvent::CloseRequested { api, .. } => {
                let (force, kind) = {
                    let mut reg = lock_unpoisoned(&host.windows);
                    let force = reg.force_closing.remove(&win_label);
                    let kind = reg.by_label.get(&win_label).map(|m| m.kind);
                    (force, kind)
                };
                if force || kind == Some(WindowKind::Settings) {
                    host.cleanup_closed_window(&win_label);
                    return;
                }
                api.prevent_close();
                let h = host.clone();
                let app_c = app_handle.clone();
                let lbl = win_label.clone();
                tauri::async_runtime::spawn(async move {
                    h.close_editor_window(&app_c, &lbl).await;
                });
            }
            WindowEvent::Destroyed => {
                host.cleanup_closed_window(&win_label);
            }
            _ => {}
        });
    }

    fn cleanup_closed_window(&self, label: &str) {
        let removed = {
            let mut reg = lock_unpoisoned(&self.windows);
            reg.remove_activity(label);
            reg.force_closing.remove(label);
            if let Some(meta) = reg.by_label.remove(label) {
                reg.numeric_to_label.remove(&meta.numeric_id);
                if let Some(sid) = &meta.session_id {
                    reg.session_to_label.remove(sid);
                }
                Some(meta)
            } else {
                None
            }
        };
        if let Some(meta) = removed {
            self.watcher.unwatch_by_window_id(meta.numeric_id);
            self.doc_writes.clear_owner(meta.numeric_id);
            self.app_menu.remove_window(label);
            if let Some(sid) = meta.session_id {
                if let Some(pending) = lock_unpoisoned(&self.pending_checkpoints).remove(&sid) {
                    let _ = pending.sender.send(Err("Window destroyed".into()));
                }
                lock_unpoisoned(&self.window_op_locks).remove(&sid);
                lock_unpoisoned(&self.checkpoint_op_locks).remove(&sid);
            }
        }
    }

    pub fn force_close_by_label(&self, app: &AppHandle<Wry>, label: &str) {
        lock_unpoisoned(&self.windows)
            .force_closing
            .insert(label.to_string());
        if let Some(win) = app.get_webview_window(label) {
            let _ = win.close();
        } else {
            self.cleanup_closed_window(label);
        }
    }

    pub async fn close_editor_window(self: &Arc<Self>, app: &AppHandle<Wry>, label: &str) {
        let _guard = self.close_lock.lock().await;
        let session_id = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label.get(label).and_then(|m| m.session_id.clone())
        };
        let Some(sid) = session_id else {
            self.force_close_by_label(app, label);
            return;
        };

        let tx_id = create_state_id();
        let mut snapshot = match self.request_checkpoint(app, &sid, Some(tx_id.clone())).await {
            Ok(s) => s,
            Err(err) => {
                log::error!("Close checkpoint failed: {}", err);
                return;
            }
        };

        let dirty = unsaved_documents(&snapshot);
        let mut discarded: HashMap<String, i64> = HashMap::new();

        if !dirty.is_empty() {
            let choice = self.prompt_save_changes(app, label, &snapshot).await;
            match choice.as_str() {
                "cancel" => return,
                "save" => {
                    for doc in dirty {
                        let res = self.save_document(app, &sid, &doc.id, false, true).await;
                        if !matches!(res, ManagedSaveResult::Saved { .. }) {
                            return;
                        }
                    }
                    snapshot = match self.request_checkpoint(app, &sid, Some(tx_id.clone())).await
                    {
                        Ok(s) => s,
                        Err(_) => return,
                    };
                    if !unsaved_documents(&snapshot).is_empty() {
                        return;
                    }
                }
                _ => {
                    for doc in dirty {
                        if let DocumentContentState::Recovery { content_revision } = doc.content {
                            discarded.insert(doc.id, content_revision);
                        }
                    }
                }
            }
        }

        // Re-verify before final commit
        let latest = match self.request_checkpoint(app, &sid, Some(tx_id)).await {
            Ok(s) => s,
            Err(_) => return,
        };
        let changed = unsaved_documents(&latest).into_iter().any(|d| {
            matches!(d.content, DocumentContentState::Recovery { content_revision }
                if discarded.get(&d.id).copied() != Some(content_revision))
        });
        if changed {
            return;
        }

        let committed = {
            let mut svc = lock_unpoisoned(&self.service);
            svc.close_windows(&[latest], Some(&sid)).unwrap_or(false)
        };
        if !committed {
            return;
        }

        self.force_close_by_label(app, label);
        let no_editors_left = {
            let reg = lock_unpoisoned(&self.windows);
            !reg.by_label
                .values()
                .any(|m| m.kind == WindowKind::Editor && m.label != label)
        };
        if no_editors_left && !cfg!(target_os = "macos") {
            let settings_labels: Vec<String> = {
                let reg = lock_unpoisoned(&self.windows);
                reg.by_label
                    .values()
                    .filter(|m| m.kind == WindowKind::Settings)
                    .map(|m| m.label.clone())
                    .collect()
            };
            for s_lbl in settings_labels {
                self.force_close_by_label(app, &s_lbl);
            }
            self.watcher.close_all();
            app.exit(0);
        }
    }

    pub async fn quit_all(self: &Arc<Self>, app: &AppHandle<Wry>) {
        let _guard = self.close_lock.lock().await;
        {
            lock_unpoisoned(&self.windows).quitting = true;
        }
        let result: Result<bool, ()> = (async {
            let windows = {
                let svc = lock_unpoisoned(&self.service);
                svc.get_state().session.windows
            };
            let tx_id = create_state_id();
            let mut prepared: Vec<(WindowSnapshot, HashMap<String, i64>)> = Vec::new();

            for win in windows {
                let label = {
                    let reg = lock_unpoisoned(&self.windows);
                    reg.session_to_label.get(&win.id).cloned()
                };
                let Some(lbl) = label else {
                    continue;
                };
                let mut snapshot = self
                    .request_checkpoint(app, &win.id, Some(tx_id.clone()))
                    .await
                    .map_err(|_| ())?;
                let dirty = unsaved_documents(&snapshot);
                let mut discarded = HashMap::new();

                if !dirty.is_empty() {
                    let choice = self.prompt_save_changes(app, &lbl, &snapshot).await;
                    match choice.as_str() {
                        "cancel" => return Ok(false),
                        "save" => {
                            for doc in dirty {
                                let res =
                                    self.save_document(app, &win.id, &doc.id, false, true).await;
                                if !matches!(res, ManagedSaveResult::Saved { .. }) {
                                    return Ok(false);
                                }
                            }
                            snapshot = self
                                .request_checkpoint(app, &win.id, Some(tx_id.clone()))
                                .await
                                .map_err(|_| ())?;
                            if !unsaved_documents(&snapshot).is_empty() {
                                return Ok(false);
                            }
                        }
                        _ => {
                            for doc in dirty {
                                if let DocumentContentState::Recovery { content_revision } =
                                    doc.content
                                {
                                    discarded.insert(doc.id, content_revision);
                                }
                            }
                        }
                    }
                }
                prepared.push((snapshot, discarded));
            }

            let mut final_snaps = Vec::with_capacity(prepared.len());
            for (snap, discarded) in prepared {
                let latest = self
                    .request_checkpoint(app, &snap.id, Some(tx_id.clone()))
                    .await
                    .map_err(|_| ())?;
                let changed = unsaved_documents(&latest).into_iter().any(|d| {
                    matches!(d.content, DocumentContentState::Recovery { content_revision }
                        if discarded.get(&d.id).copied() != Some(content_revision))
                });
                if changed {
                    return Ok(false);
                }
                final_snaps.push(latest);
            }

            let committed = {
                let mut svc = lock_unpoisoned(&self.service);
                svc.close_windows(&final_snaps, None).unwrap_or(false)
            };
            Ok(committed)
        })
        .await;

        if matches!(result, Ok(true)) {
            let all_labels: Vec<String> = {
                let reg = lock_unpoisoned(&self.windows);
                reg.by_label.keys().cloned().collect()
            };
            for lbl in all_labels {
                self.force_close_by_label(app, &lbl);
            }
            self.watcher.close_all();
            app.exit(0);
        } else {
            lock_unpoisoned(&self.windows).quitting = false;
        }
    }

    async fn prompt_save_changes(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        snapshot: &WindowSnapshot,
    ) -> String {
        let dirty = unsaved_documents(snapshot);
        let doc_labels: Vec<String> = dirty
            .iter()
            .map(|d| match &d.resource {
                DocumentResource::File { location, .. } => location.path.clone(),
                DocumentResource::Untitled => d.title.clone(),
            })
            .collect();
        let any_read_only = dirty.iter().any(|d| d.read_only);
        let save_btn = t(if any_read_only {
            "readingMode.closeSave"
        } else {
            "dialog.save"
        });
        let dont_save_btn = t("dialog.dontSave");
        let cancel_btn = t("dialog.cancel");
        let title = t("dialog.saveChanges");
        let detail = format!("{}\n\n{}", doc_labels.join("\n"), t("dialog.changesWillBeLost"));

        let (tx, rx) = oneshot::channel();
        let mut builder = app
            .dialog()
            .message(format!("{}\n\n{}", title, detail))
            .title(title)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::YesNoCancelCustom(
                save_btn.clone(),
                dont_save_btn.clone(),
                cancel_btn.clone(),
            ));
        if let Some(win) = app.get_webview_window(label) {
            builder = builder.parent(&win);
        }
        builder.show_with_result(move |res| {
            let _ = tx.send(res);
        });
        let res = rx.await.unwrap_or(MessageDialogResult::Cancel);
        match res {
            MessageDialogResult::Yes => "save".to_string(),
            MessageDialogResult::No => "discard".to_string(),
            MessageDialogResult::Custom(s) if s == save_btn => "save".to_string(),
            MessageDialogResult::Custom(s) if s == dont_save_btn => "discard".to_string(),
            _ => "cancel".to_string(),
        }
    }

    async fn request_checkpoint(
        &self,
        app: &AppHandle<Wry>,
        session_id: &str,
        tx_id_opt: Option<String>,
    ) -> Result<WindowSnapshot, String> {
        let lock = self.checkpoint_op_lock(session_id);
        let _guard = lock.lock().await;
        let transaction_id = tx_id_opt.unwrap_or_else(create_state_id);

        let (ready, label) = {
            let reg = lock_unpoisoned(&self.windows);
            let lbl = reg
                .session_to_label
                .get(session_id)
                .cloned()
                .ok_or_else(|| "Unknown window".to_string())?;
            let ready = reg.by_label.get(&lbl).is_some_and(|m| m.ready_renderer);
            (ready, lbl)
        };

        if !ready {
            let mut svc = lock_unpoisoned(&self.service);
            let token = svc
                .context_token(session_id)
                .ok_or_else(|| "Missing renderer context".to_string())?;
            let res = svc.flush(session_id, &token);
            let snap = svc
                .get_window(session_id)
                .ok_or_else(|| "Initial checkpoint unavailable".to_string())?;
            if !matches!(res, PersistResult::Persisted { .. }) {
                return Err("Initial checkpoint unavailable".to_string());
            }
            return Ok(snap);
        }

        let context_token = {
            let mut svc = lock_unpoisoned(&self.service);
            svc.begin_close_checkpoint(session_id, &transaction_id)?;
            svc.context_token(session_id)
                .ok_or_else(|| "Missing renderer context".to_string())?
        };

        let (tx, rx) = oneshot::channel();
        {
            let mut pending = lock_unpoisoned(&self.pending_checkpoints);
            if pending.contains_key(session_id) {
                return Err("Another window checkpoint is pending".to_string());
            }
            pending.insert(
                session_id.to_string(),
                PendingCheckpoint {
                    transaction_id: transaction_id.clone(),
                    sender: tx,
                },
            );
        }

        if let Some(win) = app.get_webview_window(&label) {
            emit_to_window(
                &win,
                "mt::state::prepare-close",
                json!({
                    "contextToken": context_token,
                    "transactionId": transaction_id,
                }),
            );
        } else {
            lock_unpoisoned(&self.pending_checkpoints).remove(session_id);
            let mut svc = lock_unpoisoned(&self.service);
            svc.cancel_close_checkpoint(session_id, &transaction_id);
            return Err("Window unavailable".to_string());
        }

        match tokio::time::timeout(Duration::from_secs(10), rx).await {
            Ok(Ok(res)) => res,
            Ok(Err(_)) => Err("The editor did not finish its recovery checkpoint".to_string()),
            Err(_) => {
                lock_unpoisoned(&self.pending_checkpoints).remove(session_id);
                let mut svc = lock_unpoisoned(&self.service);
                svc.cancel_close_checkpoint(session_id, &transaction_id);
                Err("The editor did not finish its recovery checkpoint".to_string())
            }
        }
    }

    pub async fn save_document(
        &self,
        app: &AppHandle<Wry>,
        session_id: &str,
        document_id: &str,
        save_as: bool,
        allow_read_only: bool,
    ) -> ManagedSaveResult {
        let (label, owner_id) = {
            let reg = lock_unpoisoned(&self.windows);
            let Some(lbl) = reg.session_to_label.get(session_id).cloned() else {
                return ManagedSaveResult::Failed;
            };
            let Some(meta) = reg.by_label.get(&lbl) else {
                return ManagedSaveResult::Failed;
            };
            (lbl, meta.numeric_id)
        };
        let doc = {
            let svc = lock_unpoisoned(&self.service);
            let Some(doc) = svc
                .get_window(session_id)
                .and_then(|w| w.documents.into_iter().find(|d| d.id == document_id))
            else {
                return ManagedSaveResult::Failed;
            };
            doc
        };

        if doc.read_only && !allow_read_only {
            return ManagedSaveResult::Failed;
        }
        if allow_read_only && doc.read_only {
            self.doc_writes
                .set_read_only(owner_id, document_id, false)
                .await;
        }

        let captured = {
            let mut svc = lock_unpoisoned(&self.service);
            if svc.has_pending_save(document_id) {
                return ManagedSaveResult::Failed;
            }
            let Ok(snapshot) = svc.documents.get(document_id) else {
                return ManagedSaveResult::Failed;
            };
            let Ok(markdown) = svc.documents.text(document_id) else {
                return ManagedSaveResult::Failed;
            };
            let Ok(revision) = svc.documents.revision(document_id) else {
                return ManagedSaveResult::Failed;
            };
            let baseline = svc.documents.baseline(document_id);
            svc.set_saving(document_id, true);
            (snapshot, markdown, revision, baseline)
        };
        let (cap_snapshot, cap_markdown, cap_revision, cap_baseline) = captured;

        let res = self
            .save_document_inner(
                app,
                &label,
                owner_id,
                session_id,
                document_id,
                save_as,
                cap_snapshot,
                cap_markdown,
                cap_revision,
                cap_baseline,
            )
            .await;

        lock_unpoisoned(&self.service).set_saving(document_id, false);

        if allow_read_only && doc.read_only {
            let still_ro = lock_unpoisoned(&self.service)
                .get_window(session_id)
                .and_then(|w| w.documents.into_iter().find(|d| d.id == document_id))
                .is_some_and(|d| d.read_only);
            if still_ro {
                self.doc_writes
                    .set_read_only(owner_id, document_id, true)
                    .await;
            }
        }

        res
    }

    #[allow(clippy::too_many_arguments)]
    async fn save_document_inner(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        owner_id: u64,
        session_id: &str,
        document_id: &str,
        save_as: bool,
        cap_snapshot: DocumentSnapshot,
        cap_markdown: String,
        cap_revision: i64,
        cap_baseline: Option<DiskBaseline>,
    ) -> ManagedSaveResult {
        let Some(epoch) = self.doc_writes.capture(owner_id, document_id) else {
            return ManagedSaveResult::Failed;
        };

        let previous_path = match &cap_snapshot.resource {
            DocumentResource::File { location, .. } => location.path.clone(),
            DocumentResource::Untitled => String::new(),
        };

        let destination = if save_as || previous_path.is_empty() {
            let default_dir = if previous_path.is_empty() {
                dirs::document_dir()
                    .unwrap_or_else(|| PathBuf::from(&self.env.paths.cwd))
                    .join(format!("{}.md", config::sanitize_filename(Some(&cap_snapshot.title))))
            } else {
                PathBuf::from(&previous_path)
            };
            let Some(chosen) = show_save_dialog_async(
                app,
                app.get_webview_window(label).as_ref(),
                None,
                Some(&default_dir),
                &[],
            )
            .await
            else {
                return ManagedSaveResult::Canceled;
            };
            chosen
        } else {
            let current = disk_baseline(&previous_path);
            let changed = match &cap_baseline {
                Some(b) if b.exists() => {
                    current.exists()
                        && (current.raw_sha256() != b.raw_sha256()
                            || match &cap_snapshot.resource {
                                DocumentResource::File { location, .. } => {
                                    create_file_location(&previous_path)
                                        .map(|l| l.key != location.key)
                                        .unwrap_or(false)
                                }
                                DocumentResource::Untitled => false,
                            })
                }
                _ => current.exists(),
            };
            if changed {
                let replace_btn = t("dialog.replace");
                let cancel_btn = t("dialog.cancel");
                let msg = t_with("dialog.fileExists", &[("filename", previous_path.as_str())]);
                let confirmed = show_confirm_dialog_async(
                    app,
                    app.get_webview_window(label).as_ref(),
                    &msg,
                    &replace_btn,
                    &cancel_btn,
                    MessageDialogKind::Warning,
                )
                .await;
                if !confirmed {
                    return ManagedSaveResult::Canceled;
                }
            }
            previous_path.clone()
        };

        let dest_clone = destination.clone();
        let md_clone = cap_markdown.clone();
        let fmt_clone = cap_snapshot.save_format.clone();
        self.watcher
            .ignore_changed_event(owner_id, &destination, None);

        let written = self
            .doc_writes
            .write(owner_id, document_id, epoch, move || async move {
                tokio::task::spawn_blocking(move || {
                    write_markdown_file_returning_baseline(&dest_clone, &md_clone, &fmt_clone)
                })
                .await
                .map_err(|e| e.to_string())?
            })
            .await;

        let new_baseline = match written {
            Some(Ok(baseline)) => baseline,
            Some(Err(err)) => {
                if let Some(win) = app.get_webview_window(label) {
                    emit_to_window(&win, "mt::tab-save-failure", (document_id, err));
                }
                return ManagedSaveResult::Failed;
            }
            None => {
                if let Some(win) = app.get_webview_window(label) {
                    emit_to_window(
                        &win,
                        "mt::tab-save-failure",
                        (
                            document_id,
                            "Document became read-only before the save completed",
                        ),
                    );
                }
                return ManagedSaveResult::Failed;
            }
        };

        let Ok(location) = create_file_location(&destination) else {
            return ManagedSaveResult::Failed;
        };
        let canonical_dest = location.canonical_path.clone();
        let filename = Path::new(&destination)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled")
            .to_string();
        let saved_snapshot = DocumentSnapshot {
            id: cap_snapshot.id.clone(),
            title: filename,
            resource: DocumentResource::File {
                location,
                pending_creation: false,
            },
            content: DocumentContentState::Disk {
                baseline: new_baseline,
            },
            read_only: cap_snapshot.read_only,
            save_format: cap_snapshot.save_format.clone(),
            view: cap_snapshot.view.clone(),
        };

        let (persist_res, saved_doc, metadata_revision) = {
            let mut svc = lock_unpoisoned(&self.service);
            let res = svc.finish_document_save(
                session_id,
                document_id,
                cap_revision,
                saved_snapshot,
                &cap_markdown,
            );
            let doc = svc.documents.get(document_id).ok();
            let rev = svc.get_state().revision;
            (res, doc, rev)
        };

        if !matches!(persist_res, PersistResult::Persisted { .. }) {
            self.report_session_error(app, Some(label), "Recovery metadata unavailable after save");
            if !matches!(persist_res, PersistResult::Failed { ref reason } if reason == "storage-unavailable")
            {
                return ManagedSaveResult::Failed;
            }
        }

        let Some(saved_doc) = saved_doc else {
            return ManagedSaveResult::Failed;
        };

        {
            let mut reg = lock_unpoisoned(&self.windows);
            if let Some(meta) = reg.by_label.get_mut(label) {
                meta.statuses.retain(|s| s.document_id != document_id);
                if !previous_path.is_empty() && !is_same_path(&previous_path, &canonical_dest) {
                    meta.opened_files.retain(|p| !is_same_path(p, &previous_path));
                    self.watcher
                        .unwatch(owner_id, &previous_path, WatchKind::File);
                }
                if !meta
                    .opened_files
                    .iter()
                    .any(|p| is_same_path(p, &canonical_dest))
                {
                    meta.opened_files.push(canonical_dest.clone());
                }
            }
        }
        self.watcher
            .watch(owner_id, &canonical_dest, WatchKind::File, None);
        self.app_menu.add_recently_used_document(app, &destination);

        let result = ManagedSaveResult::Saved {
            document: saved_doc,
            saved_markdown: cap_markdown,
            saved_format: cap_snapshot.save_format,
            metadata_revision,
        };

        if let Some(win) = app.get_webview_window(label) {
            emit_to_window(&win, "mt::state::document-saved", &result);
        }
        result
    }

    pub async fn close_documents(
        &self,
        app: &AppHandle<Wry>,
        session_id: &str,
        ids: &[String],
    ) -> Value {
        let Ok(_guard) = self.tab_close_lock.try_lock() else {
            return json!({ "status": "canceled" });
        };

        let label = {
            let reg = lock_unpoisoned(&self.windows);
            reg.session_to_label.get(session_id).cloned()
        };
        let Some(lbl) = label else {
            return json!({ "status": "failed" });
        };

        let Ok(initial) = self.request_checkpoint(app, session_id, None).await else {
            return json!({ "status": "failed" });
        };
        let id_set: HashSet<&str> = ids.iter().map(|s| s.as_str()).collect();
        let selected: Vec<DocumentSnapshot> = initial
            .documents
            .iter()
            .filter(|d| id_set.contains(d.id.as_str()))
            .cloned()
            .collect();
        if selected.len() != id_set.len() {
            return json!({ "status": "failed" });
        }

        let dirty: Vec<DocumentSnapshot> = selected
            .iter()
            .filter(|d| matches!(d.content, DocumentContentState::Recovery { .. }))
            .cloned()
            .collect();
        let choice = if !dirty.is_empty() {
            let mut prompt_snap = initial.clone();
            prompt_snap.documents = selected.clone();
            self.prompt_save_changes(app, &lbl, &prompt_snap).await
        } else {
            "discard".to_string()
        };

        if choice == "cancel" {
            return json!({ "status": "canceled" });
        }
        if choice == "save" {
            for doc in &dirty {
                let res = self
                    .save_document(app, session_id, &doc.id, false, true)
                    .await;
                if !matches!(res, ManagedSaveResult::Saved { .. }) {
                    return json!({
                        "status": if matches!(res, ManagedSaveResult::Canceled) { "canceled" } else { "failed" }
                    });
                }
            }
        }

        let Ok(latest) = self.request_checkpoint(app, session_id, None).await else {
            return json!({ "status": "failed" });
        };
        for doc in latest
            .documents
            .iter()
            .filter(|d| id_set.contains(d.id.as_str()))
        {
            let before = selected.iter().find(|item| item.id == doc.id);
            if let DocumentContentState::Recovery { content_revision } = doc.content {
                let before_rev = before.and_then(|b| match b.content {
                    DocumentContentState::Recovery { content_revision } => Some(content_revision),
                    _ => None,
                });
                if choice == "save" || before_rev != Some(content_revision) {
                    return json!({ "status": "canceled" });
                }
            }
        }
        let prepared: Vec<DocumentSnapshot> = latest
            .documents
            .into_iter()
            .filter(|d| id_set.contains(d.id.as_str()))
            .collect();
        if prepared.len() != id_set.len() {
            return json!({ "status": "canceled" });
        }

        let res = self.end_documents(app, session_id, &prepared, choice == "discard", true);
        match res {
            PersistResult::Persisted { .. } => json!({ "status": "closed" }),
            PersistResult::Failed { reason } if reason == "stale-sequence" => {
                json!({ "status": "canceled" })
            }
            _ => json!({ "status": "failed" }),
        }
    }

    fn end_documents(
        &self,
        app: &AppHandle<Wry>,
        session_id: &str,
        documents: &[DocumentSnapshot],
        discard: bool,
        notify: bool,
    ) -> PersistResult {
        let res = lock_unpoisoned(&self.service)
            .end_documents(session_id, documents, discard);
        if !matches!(res, PersistResult::Persisted { .. }) {
            return res;
        }
        let ids: Vec<String> = documents.iter().map(|d| d.id.clone()).collect();
        let id_set: HashSet<&str> = ids.iter().map(|s| s.as_str()).collect();
        let (label, owner_id) = {
            let mut reg = lock_unpoisoned(&self.windows);
            let Some(lbl) = reg.session_to_label.get(session_id).cloned() else {
                return res;
            };
            let Some(meta) = reg.by_label.get_mut(&lbl) else {
                return res;
            };
            meta.statuses
                .retain(|s| !id_set.contains(s.document_id.as_str()));
            for doc in documents {
                if let DocumentResource::File { location, .. } = &doc.resource {
                    meta.opened_files.retain(|p| {
                        !is_same_path(p, &location.canonical_path)
                            && !is_same_path(p, &location.path)
                    });
                    self.watcher
                        .unwatch(meta.numeric_id, &location.canonical_path, WatchKind::File);
                }
            }
            (lbl, meta.numeric_id)
        };
        let _ = owner_id;
        if notify {
            if let Some(win) = app.get_webview_window(&label) {
                emit_to_window(&win, "mt::state::documents-ended", ids);
            }
        }
        res
    }

    pub async fn open_file(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        pathname: &str,
        options: FileOpenOptions,
        selected: bool,
    ) -> Result<(), String> {
        let session_id = {
            let mut reg = lock_unpoisoned(&self.windows);
            let Some(meta) = reg.by_label.get_mut(label) else {
                return Ok(());
            };
            if let Some(req_id) = options.request_id {
                meta.latest_preview_req_id = Some(req_id);
            }
            meta.session_id.clone()
        };
        let Some(sid) = session_id else {
            return Ok(());
        };
        let op_lock = self.window_op_lock(&sid);
        let _op_guard = op_lock.lock().await;

        let is_obsolete = || {
            if !options.preview.unwrap_or(false) {
                return false;
            }
            if let Some(req_id) = options.request_id {
                let reg = lock_unpoisoned(&self.windows);
                return reg
                    .by_label
                    .get(label)
                    .and_then(|m| m.latest_preview_req_id)
                    != Some(req_id);
            }
            false
        };
        if is_obsolete() {
            return Ok(());
        }

        let _ = self.request_checkpoint(app, &sid, None).await?;
        if is_obsolete() {
            return Ok(());
        }

        let loc = create_file_location(pathname)?;
        let existing_path = {
            let svc = lock_unpoisoned(&self.service);
            svc.get_window(&sid).and_then(|w| {
                w.documents.into_iter().find_map(|d| match d.resource {
                    DocumentResource::File { location, .. } if location.key == loc.key => {
                        Some(location.path)
                    }
                    _ => None,
                })
            })
        };
        if let Some(ex_path) = existing_path {
            if let Some(win) = app.get_webview_window(label) {
                let mut opts_json = json!({
                    "selected": options.selected.unwrap_or(selected),
                });
                if let Some(ro) = options.read_only {
                    opts_json["readOnly"] = Value::Bool(ro);
                }
                if let Some(ref anchor) = options.anchor {
                    opts_json["anchor"] = Value::String(anchor.clone());
                }
                if let Some(ref cursor) = options.cursor {
                    opts_json["cursor"] = cursor.clone();
                }
                if let Some(prev) = options.preview {
                    opts_json["preview"] = Value::Bool(prev);
                }
                if let Some(rid) = options.request_id {
                    opts_json["requestId"] = json!(rid);
                }
                emit_to_window(&win, "mt::switch-tab-by-file_path", (ex_path, opts_json));
            }
            return Ok(());
        }

        let (loaded_doc, loaded_content) = self.read_document(pathname, &options, None)?;
        if is_obsolete() {
            return Ok(());
        }

        let _ = self.request_checkpoint(app, &sid, None).await?;
        if is_obsolete() {
            return Ok(());
        }

        let preview = options.preview.unwrap_or(false)
            && self.preferences.get_bool("openFilesInPreviewMode", false);
        let preview_doc_id = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label
                .get(label)
                .and_then(|m| m.preview_document_id.clone())
        };

        let retire: Vec<DocumentSnapshot> = {
            let svc = lock_unpoisoned(&self.service);
            svc.get_window(&sid)
                .map(|snap| {
                    snap.documents
                        .into_iter()
                        .filter(|d| {
                            (preview
                                && preview_doc_id.as_deref() == Some(d.id.as_str())
                                && matches!(d.content, DocumentContentState::Disk { .. }))
                                || (selected
                                    && snap.active_document_id.as_deref() == Some(d.id.as_str())
                                    && matches!(d.resource, DocumentResource::Untitled)
                                    && matches!(d.content, DocumentContentState::Empty))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };

        if !retire.is_empty() {
            let ended = self.end_documents(app, &sid, &retire, false, false);
            if !matches!(ended, PersistResult::Persisted { .. }) {
                return Err("Preview replacement was not committed".to_string());
            }
        }

        let add_res = {
            let mut svc = lock_unpoisoned(&self.service);
            svc.add_document(&sid, loaded_doc.clone(), loaded_content.markdown.clone())?
        };
        if !matches!(add_res, PersistResult::Persisted { .. }) {
            self.report_session_error(app, Some(label), "Recovery storage unavailable");
        }

        let watch_target = match &loaded_doc.resource {
            DocumentResource::File {
                location,
                pending_creation: false,
            } => Some(location.canonical_path.clone()),
            _ => None,
        };
        {
            let mut reg = lock_unpoisoned(&self.windows);
            if let Some(meta) = reg.by_label.get_mut(label) {
                if preview {
                    meta.preview_document_id = Some(loaded_doc.id.clone());
                }
                if let Some(ref canonical_path) = watch_target {
                    if !meta
                        .opened_files
                        .iter()
                        .any(|p| is_same_path(p, canonical_path))
                    {
                        meta.opened_files.push(canonical_path.clone());
                    }
                    self.watcher
                        .watch(meta.numeric_id, canonical_path, WatchKind::File, None);
                }
            }
        }
        self.app_menu
            .add_recently_used_document(app, watch_target.as_deref().unwrap_or(pathname));

        let mut opts_val = Map::new();
        if let Some(p) = options.preview {
            opts_val.insert("preview".into(), Value::Bool(p));
        }
        if let Some(r) = options.request_id {
            opts_val.insert("requestId".into(), json!(r));
        }
        if let Some(a) = options.anchor {
            opts_val.insert("anchor".into(), Value::String(a));
        }
        if let Some(c) = options.cursor {
            opts_val.insert("cursor".into(), c);
        }

        let payload = ManagedDocumentPayload {
            document: loaded_doc,
            markdown: loaded_content.markdown,
            content_revision: 0,
            selected,
            options: if opts_val.is_empty() {
                None
            } else {
                Some(Value::Object(opts_val))
            },
            replaced_document_ids: Some(retire.into_iter().map(|d| d.id).collect()),
        };

        if let Some(win) = app.get_webview_window(label) {
            emit_to_window(&win, "mt::state::document-opened", payload);
        }
        Ok(())
    }

    pub async fn register_new_document(
        &self,
        app: &AppHandle<Wry>,
        session_id: &str,
        title: &str,
        markdown: &str,
        selected: bool,
    ) -> Result<DocumentSnapshot, String> {
        let op_lock = self.window_op_lock(session_id);
        let _guard = op_lock.lock().await;

        let label = {
            let reg = lock_unpoisoned(&self.windows);
            reg.session_to_label
                .get(session_id)
                .cloned()
                .ok_or_else(|| "Unknown window".to_string())?
        };

        let max_doc_num = {
            let svc = lock_unpoisoned(&self.service);
            let snap = svc
                .get_window(session_id)
                .ok_or_else(|| "Unknown window".to_string())?;
            snap.documents.iter().fold(0u64, |acc, d| {
                d.title
                    .strip_prefix("Untitled-")
                    .and_then(|s| s.parse::<u64>().ok())
                    .map(|n| acc.max(n))
                    .unwrap_or(acc)
            })
        };
        let next_num = {
            let mut reg = lock_unpoisoned(&self.windows);
            let cur = reg
                .by_label
                .get(&label)
                .map(|m| m.untitled_counter)
                .unwrap_or(0);
            let next = cur.max(max_doc_num) + 1;
            if let Some(meta) = reg.by_label.get_mut(&label) {
                meta.untitled_counter = next;
            }
            next
        };

        let effective_title = if title.is_empty() {
            format!("Untitled-{}", next_num)
        } else {
            title.to_string()
        };
        let doc = self.blank_document(markdown, &effective_title);
        let content_rev = match &doc.content {
            DocumentContentState::Recovery { content_revision } => *content_revision,
            _ => 0,
        };

        let res = {
            let mut svc = lock_unpoisoned(&self.service);
            svc.add_document(session_id, doc.clone(), markdown.to_string())?
        };
        if !matches!(res, PersistResult::Persisted { .. }) {
            self.report_session_error(app, Some(&label), "Recovery storage unavailable");
        }

        let payload = ManagedDocumentPayload {
            document: doc.clone(),
            markdown: markdown.to_string(),
            content_revision: content_rev,
            selected,
            options: None,
            replaced_document_ids: None,
        };
        if let Some(win) = app.get_webview_window(&label) {
            emit_to_window(&win, "mt::state::document-opened", payload);
        }
        Ok(doc)
    }

    pub async fn change_folder(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        pathname: &str,
        replace: bool,
    ) -> Result<(), String> {
        let session_id = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label.get(label).and_then(|m| m.session_id.clone())
        };
        let Some(sid) = session_id else {
            return Ok(());
        };
        let op_lock = self.window_op_lock(&sid);
        let _guard = op_lock.lock().await;

        let _ = self.request_checkpoint(app, &sid, None).await?;

        let (added_snap, new_root, prev_paths, numeric_id) = {
            let mut reg = lock_unpoisoned(&self.windows);
            let Some(meta) = reg.by_label.get_mut(label) else {
                return Ok(());
            };
            let (snap, new_root, prev_paths) = meta.project_roots.add(pathname, replace)?;
            (snap, new_root, prev_paths, meta.numeric_id)
        };

        for old_dir in prev_paths {
            self.watcher.unwatch(numeric_id, &old_dir, WatchKind::Dir);
        }
        if let Some(root) = new_root {
            let root_path = root.pathname.clone();
            self.app_menu
                .add_recently_used_document(app, &root_path);
            self.watcher
                .watch(numeric_id, &root_path, WatchKind::Dir, Some(root));
        }

        if let Some(win) = app.get_webview_window(label) {
            emit_to_window(&win, "mt::project-roots-changed", added_snap);
        }

        self.synchronize_roots(app, label, &sid).await
    }

    pub async fn remove_root(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        key: &str,
    ) -> Result<bool, String> {
        let session_id = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label.get(label).and_then(|m| m.session_id.clone())
        };
        let Some(sid) = session_id else {
            return Ok(false);
        };
        let op_lock = self.window_op_lock(&sid);
        let _guard = op_lock.lock().await;

        let has_root = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label
                .get(label)
                .is_some_and(|m| m.project_roots.roots.iter().any(|r| r.key == key))
        };
        if !has_root {
            return Ok(false);
        }

        let _ = self.request_checkpoint(app, &sid, None).await?;

        let removed = {
            let mut reg = lock_unpoisoned(&self.windows);
            let Some(meta) = reg.by_label.get_mut(label) else {
                return Ok(false);
            };
            meta.project_roots
                .remove(key)
                .map(|(snap, root)| (snap, root, meta.numeric_id))
        };
        let Some((snap, root, numeric_id)) = removed else {
            return Ok(false);
        };
        self.watcher
            .unwatch(numeric_id, &root.pathname, WatchKind::Dir);
        if let Some(win) = app.get_webview_window(label) {
            emit_to_window(&win, "mt::project-roots-changed", snap);
        }
        self.synchronize_roots(app, label, &sid).await?;
        Ok(true)
    }

    pub fn retry_root(&self, app: &AppHandle<Wry>, label: &str, key: &str) -> bool {
        let result = {
            let mut reg = lock_unpoisoned(&self.windows);
            let Some(meta) = reg.by_label.get_mut(label) else {
                return false;
            };
            meta.project_roots
                .retry(key)
                .map(|(snap, watch_root, old_path)| (snap, watch_root, old_path, meta.numeric_id))
        };
        let Some((snap, watch_root, old_path, numeric_id)) = result else {
            return false;
        };
        self.watcher.unwatch(numeric_id, &old_path, WatchKind::Dir);
        if let Some(root) = watch_root {
            let root_path = root.pathname.clone();
            self.watcher
                .watch(numeric_id, &root_path, WatchKind::Dir, Some(root));
        }
        if let Some(win) = app.get_webview_window(label) {
            emit_to_window(&win, "mt::project-roots-changed", snap);
        }
        true
    }

    async fn synchronize_roots(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        session_id: &str,
    ) -> Result<(), String> {
        let root_paths: Vec<String> = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label
                .get(label)
                .map(|m| {
                    m.project_roots
                        .roots
                        .iter()
                        .map(|r| r.pathname.clone())
                        .collect()
                })
                .unwrap_or_default()
        };
        let workspace = create_workspace_descriptor(&root_paths);
        {
            let mut svc = lock_unpoisoned(&self.service);
            svc.commit_state(|mut state| {
                for w in &mut state.session.windows {
                    if w.id == session_id {
                        w.workspace = workspace.clone();
                        w.project_view.roots.retain(|view| {
                            workspace
                                .as_ref()
                                .is_some_and(|ws| ws.roots.iter().any(|r| r.id == view.root_id))
                        });
                    }
                }
                state
            })?;
        }
        let init = self.build_window_initialization_inner(label, true)?;
        if let Some(win) = app.get_webview_window(label) {
            emit_to_window(&win, "mt::state::context-changed", init);
        }
        Ok(())
    }

    pub fn build_window_initialization(&self, label: &str) -> Result<WindowInitialization, String> {
        self.build_window_initialization_inner(label, false)
    }

    fn build_window_initialization_inner(
        &self,
        label: &str,
        preserve_roots: bool,
    ) -> Result<WindowInitialization, String> {
        let (session_id, was_ready, statuses, persistence_available, startup_warning) = {
            let mut reg = lock_unpoisoned(&self.windows);
            let warn = reg.startup_warning.take();
            let Some(meta) = reg.by_label.get_mut(label) else {
                return Err("Unrecognized editor window".to_string());
            };
            let was_ready = meta.ready_renderer;
            // Only re-restore project roots on full renderer reloads; `synchronize_roots`
            // already reconciled added/removed roots without needing a double scan.
            if was_ready && !preserve_roots {
                let paths: Vec<String> = meta
                    .project_roots
                    .roots
                    .iter()
                    .map(|r| r.pathname.clone())
                    .collect();
                if !paths.is_empty() {
                    meta.project_roots.restore(&paths);
                }
            }
            if !preserve_roots {
                meta.ready_renderer = false;
            }
            (
                meta.session_id.clone(),
                was_ready,
                meta.statuses.clone(),
                meta.persistence_available,
                warn,
            )
        };
        let sid = session_id.ok_or_else(|| "Unrecognized editor window".to_string())?;

        let (context, snapshot, document_contents, flushed_ok) = {
            let mut svc = lock_unpoisoned(&self.service);
            let flush_ok = if was_ready || svc.has_pending_records() {
                let tok = svc
                    .context_token(&sid)
                    .ok_or_else(|| "Missing renderer context".to_string())?;
                matches!(svc.flush(&sid, &tok), PersistResult::Persisted { .. })
            } else {
                true
            };
            let (ctx, snap, contents) = svc.initialize_renderer(&sid)?;
            (ctx, snap, contents, flush_ok && persistence_available)
        };

        let project_roots = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label
                .get(label)
                .map(|m| m.project_roots.snapshot())
        };

        Ok(WindowInitialization {
            context,
            preferences: self.preferences.get_all(),
            snapshot,
            document_contents,
            project_roots,
            persistence_available: Some(flushed_ok),
            startup_warning,
            document_statuses: Some(statuses),
        })
    }

    async fn move_sidebar_item(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        req: &SidebarMoveReqInput,
    ) -> Value {
        let session_id = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label.get(label).and_then(|m| m.session_id.clone())
        };
        let Some(sid) = session_id else {
            return json!({ "status": "failed", "message": sidebar_move_reason_message("invalidTarget") });
        };
        let op_lock = self.window_op_lock(&sid);
        let _guard = op_lock.lock().await;

        let root_path = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label.get(label).and_then(|m| {
                m.project_roots
                    .roots
                    .iter()
                    .find(|r| r.key == req.root_key && r.status == "ready")
                    .map(|r| r.pathname.clone())
            })
        };
        let Some(root) = root_path else {
            return json!({ "status": "failed", "message": sidebar_move_reason_message("invalidTarget") });
        };

        let prepared = match prepare_sidebar_move(&root, &req.source, &req.target_directory) {
            Ok(p) => p,
            Err(msg) => return json!({ "status": "failed", "message": msg }),
        };

        if let Err(msg) =
            self.check_sidebar_move_available(&sid, &prepared.source, &prepared.destination)
        {
            return json!({ "status": "failed", "message": msg });
        }

        let name = Path::new(&req.source)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(&req.source);
        let question = t_with("sideBar.move.question", &[("name", name)]);
        let mut detail = t_with(
            "sideBar.move.detail",
            &[
                ("source", req.source.as_str()),
                ("destination", prepared.destination.as_str()),
            ],
        );
        if prepared.is_dir {
            detail = format!("{}\n{}", detail, t("sideBar.move.directoryContents"));
        }
        let confirm_btn = t("sideBar.move.confirm");
        let cancel_btn = t("dialog.cancel");
        let confirmed = show_confirm_dialog_async(
            app,
            app.get_webview_window(label).as_ref(),
            &format!("{}\n\n{}", question, detail),
            &confirm_btn,
            &cancel_btn,
            MessageDialogKind::Warning,
        )
        .await;
        if !confirmed {
            return json!({ "status": "canceled" });
        }

        let src_c = prepared.source.clone();
        let dest_c = prepared.destination.clone();
        let src_inner = src_c.clone();
        let dest_inner = dest_c.clone();
        let root_c = root.clone();
        let req_src = req.source.clone();
        let req_target = req.target_directory.clone();
        let sid_c = sid.clone();

        match self
            .move_resource_now(app, &sid, &src_c, &dest_c, move || {
                let checked = prepare_sidebar_move(&root_c, &req_src, &req_target)?;
                if checked.source != src_inner || checked.destination != dest_inner {
                    return Err(sidebar_move_reason_message("invalidTarget"));
                }
                move_path_no_overwrite(&checked.source, &checked.destination)
            })
            .await
        {
            Ok(()) => json!({ "status": "moved", "destination": prepared.destination }),
            Err(msg) => {
                let _ = sid_c;
                json!({ "status": "failed", "message": msg })
            }
        }
    }

    fn check_sidebar_move_available(
        &self,
        session_id: &str,
        source: &str,
        destination: &str,
    ) -> Result<(), String> {
        let svc = lock_unpoisoned(&self.service);
        let state = svc.get_state();
        for win in &state.session.windows {
            for doc in &win.documents {
                if let DocumentResource::File { location, .. } = &doc.resource {
                    if win.id != session_id && contains_path(source, &location.canonical_path) {
                        return Err(sidebar_move_reason_message("openElsewhere"));
                    }
                    if contains_path(destination, &location.canonical_path) {
                        return Err(sidebar_move_reason_message("destinationOpen"));
                    }
                }
            }
        }
        Ok(())
    }

    pub async fn move_resource<F>(
        &self,
        app: &AppHandle<Wry>,
        session_id: &str,
        source: &str,
        target: &str,
        move_fn: F,
    ) -> Result<(), String>
    where
        F: FnOnce() -> Result<(), String> + Send + 'static,
    {
        let op_lock = self.window_op_lock(session_id);
        let _guard = op_lock.lock().await;
        self.move_resource_now(app, session_id, source, target, move_fn)
            .await
    }

    async fn move_resource_now<F>(
        &self,
        app: &AppHandle<Wry>,
        session_id: &str,
        source: &str,
        target: &str,
        move_fn: F,
    ) -> Result<(), String>
    where
        F: FnOnce() -> Result<(), String> + Send + 'static,
    {
        let src_loc = create_file_location(source)?;
        let dst_loc = create_file_location(target)?;

        let (label, numeric_id) = {
            let reg = lock_unpoisoned(&self.windows);
            let lbl = reg
                .session_to_label
                .get(session_id)
                .cloned()
                .ok_or_else(|| "Unknown window".to_string())?;
            let numeric_id = reg.by_label.get(&lbl).map(|m| m.numeric_id).unwrap_or(0);
            (lbl, numeric_id)
        };
        let affected: Vec<(DocumentSnapshot, String)> = {
            let svc = lock_unpoisoned(&self.service);
            svc.get_window(session_id)
                .map(|w| {
                    w.documents
                        .into_iter()
                        .filter_map(|doc| match &doc.resource {
                            DocumentResource::File { location, .. } => {
                                relocate_resource_path(
                                    &location.canonical_path,
                                    &src_loc.canonical_path,
                                    &dst_loc.canonical_path,
                                )
                                .map(|new_dest| (doc, new_dest))
                            }
                            DocumentResource::Untitled => None,
                        })
                        .collect()
                })
                .unwrap_or_default()
        };

        if affected.is_empty() {
            tokio::task::spawn_blocking(move_fn)
                .await
                .map_err(|e| e.to_string())??;
            self.app_menu
                .relocate_recently_used_documents(app, source, target);
            return Ok(());
        }

        let _ = self.request_checkpoint(app, session_id, None).await?;
        {
            let svc = lock_unpoisoned(&self.service);
            if affected.iter().any(|(d, _)| svc.has_pending_save(&d.id)) {
                return Err("Cannot move a document while saving".to_string());
            }
        }

        let affected_ids: Vec<String> = affected.iter().map(|(d, _)| d.id.clone()).collect();
        let old_paths: Vec<String> = affected
            .iter()
            .flat_map(|(d, _)| match &d.resource {
                DocumentResource::File { location, .. } => {
                    vec![location.path.clone(), location.canonical_path.clone()]
                }
                DocumentResource::Untitled => Vec::new(),
            })
            .collect();

        let res: Result<(), String> = self
            .doc_writes
            .with_blocked_writes(numeric_id, &affected_ids, || async {
                self.watcher
                    .push_deletion_barrier(numeric_id, old_paths.clone());
                let move_res = tokio::task::spawn_blocking(move_fn)
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r);
                self.watcher
                    .pop_deletion_barrier(numeric_id, &old_paths, move_res.is_err());
                move_res?;

                for (doc, dest) in &affected {
                    let prev_path = match &doc.resource {
                        DocumentResource::File { location, .. } => location.canonical_path.clone(),
                        DocumentResource::Untitled => String::new(),
                    };
                    let new_loc = create_file_location(dest)?;
                    let new_canonical = new_loc.canonical_path.clone();
                    let title = Path::new(dest)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Untitled")
                        .to_string();

                    let (relocated_doc, rev, persist_ok) = {
                        let mut svc = lock_unpoisoned(&self.service);
                        let pres = svc.relocate_document(session_id, &doc.id, new_loc, title)?;
                        let rdoc = svc.documents.get(&doc.id)?;
                        let rev = svc.get_state().revision;
                        (
                            rdoc,
                            rev,
                            matches!(pres, PersistResult::Persisted { .. }),
                        )
                    };

                    {
                        let mut reg = lock_unpoisoned(&self.windows);
                        if let Some(meta) = reg.by_label.get_mut(&label) {
                            if !prev_path.is_empty() {
                                meta.opened_files.retain(|p| !is_same_path(p, &prev_path));
                                self.watcher
                                    .unwatch(numeric_id, &prev_path, WatchKind::File);
                            }
                            if !meta
                                .opened_files
                                .iter()
                                .any(|p| is_same_path(p, &new_canonical))
                            {
                                meta.opened_files.push(new_canonical.clone());
                            }
                            self.watcher
                                .watch(numeric_id, &new_canonical, WatchKind::File, None);
                        }
                    }

                    if let Some(win) = app.get_webview_window(&label) {
                        emit_to_window(&win, "mt::state::document-relocated", (relocated_doc, rev));
                    }
                    if !persist_ok {
                        self.report_session_error(
                            app,
                            Some(&label),
                            "Recovery metadata unavailable after move",
                        );
                    }
                }
                Ok(())
            })
            .await;

        res?;
        self.app_menu
            .relocate_recently_used_documents(app, source, target);
        Ok(())
    }

    pub async fn rename_document(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        document_id: &str,
        destination: &str,
    ) -> Result<(), String> {
        let session_id = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label.get(label).and_then(|m| m.session_id.clone())
        };
        let Some(sid) = session_id else {
            return Ok(());
        };
        let _ = self.request_checkpoint(app, &sid, None).await?;

        let doc = {
            let svc = lock_unpoisoned(&self.service);
            svc.get_window(&sid)
                .and_then(|w| w.documents.into_iter().find(|d| d.id == document_id))
        };
        let Some(doc) = doc else {
            return Ok(());
        };
        let DocumentResource::File {
            location,
            pending_creation: false,
        } = doc.resource
        else {
            return Ok(());
        };

        let source = location.path;
        let target = clean_path_string(&resolve_absolute_path(destination));
        if is_same_path(&source, &target) {
            return Ok(());
        }

        let mut replace = false;
        if Path::new(&target).exists() {
            let replace_btn = t("dialog.replace");
            let cancel_btn = t("dialog.cancel");
            let msg = t_with("dialog.fileExists", &[("filename", target.as_str())]);
            let confirmed = show_confirm_dialog_async(
                app,
                app.get_webview_window(label).as_ref(),
                &msg,
                &replace_btn,
                &cancel_btn,
                MessageDialogKind::Warning,
            )
            .await;
            if !confirmed {
                return Ok(());
            }
            replace = true;
        }

        let src_c = source.clone();
        let tgt_c = target.clone();
        self.move_resource(app, &sid, &source, &target, move || {
            rename_file_or_dir(Path::new(&src_c), Path::new(&tgt_c), replace)
        })
        .await?;
        self.app_menu.add_recently_used_document(app, &target);
        Ok(())
    }

    pub async fn move_document(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        document_id: &str,
    ) -> Result<(), String> {
        let session_id = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label.get(label).and_then(|m| m.session_id.clone())
        };
        let Some(sid) = session_id else {
            return Ok(());
        };
        let doc = {
            let svc = lock_unpoisoned(&self.service);
            svc.get_window(&sid)
                .and_then(|w| w.documents.into_iter().find(|d| d.id == document_id))
        };
        let Some(doc) = doc else {
            return Ok(());
        };
        let DocumentResource::File { location, .. } = doc.resource else {
            return Ok(());
        };
        let Some(dest) = show_save_dialog_async(
            app,
            app.get_webview_window(label).as_ref(),
            Some("Move to"),
            Some(Path::new(&location.path)),
            &[],
        )
        .await
        else {
            return Ok(());
        };
        self.rename_document(app, label, document_id, &dest).await
    }

    pub fn observe_file(
        &self,
        app: &AppHandle<Wry>,
        label: &str,
        event_type: &str,
        pathname: &str,
        raw: Option<&MarkdownDocumentRaw>,
    ) {
        let session_id = {
            let reg = lock_unpoisoned(&self.windows);
            reg.by_label.get(label).and_then(|m| m.session_id.clone())
        };
        let Some(sid) = session_id else {
            return;
        };

        let matching_doc = {
            let svc = lock_unpoisoned(&self.service);
            svc.get_window(&sid).and_then(|w| {
                w.documents.into_iter().find(|d| match &d.resource {
                    DocumentResource::File { location, .. } => {
                        is_same_path(&location.path, pathname)
                            || is_same_path(&location.canonical_path, pathname)
                    }
                    DocumentResource::Untitled => false,
                })
            })
        };
        let Some(doc) = matching_doc else {
            return;
        };

        if event_type == "unlink" {
            {
                let mut reg = lock_unpoisoned(&self.windows);
                if let Some(meta) = reg.by_label.get_mut(label) {
                    meta.statuses.retain(|s| s.document_id != doc.id);
                    meta.statuses.push(DocumentStatusEntry {
                        document_id: doc.id.clone(),
                        disk_missing: true,
                        disk_conflict: false,
                    });
                }
            }
            let res = lock_unpoisoned(&self.service)
                .observe_disk(&sid, &doc.id, None, "");
            if !matches!(res, PersistResult::Persisted { .. }) {
                self.report_session_error(
                    app,
                    Some(label),
                    "Deleted file recovery was not persisted",
                );
            }
        } else if let Some(raw_doc) = raw {
            let Ok(loc) = create_file_location(&raw_doc.pathname) else {
                return;
            };
            let saved_snap = DocumentSnapshot {
                id: doc.id.clone(),
                title: doc.title,
                resource: DocumentResource::File {
                    location: loc,
                    pending_creation: false,
                },
                content: DocumentContentState::Disk {
                    baseline: raw_doc.raw_baseline.clone(),
                },
                read_only: doc.read_only,
                save_format: SaveFormatState {
                    encoding: raw_doc.encoding.clone(),
                    line_ending: raw_doc.line_ending.clone(),
                    adjust_line_ending_on_save: raw_doc.adjust_line_ending_on_save,
                    trim_trailing_newline: raw_doc.trim_trailing_newline,
                },
                view: doc.view,
            };
            let res = lock_unpoisoned(&self.service).observe_disk(
                &sid,
                &doc.id,
                Some(saved_snap),
                &raw_doc.markdown,
            );
            if !matches!(res, PersistResult::Persisted { .. }) {
                self.report_session_error(
                    app,
                    Some(label),
                    "External file state was not persisted",
                );
            }
        }
    }

    pub fn report_session_error(
        &self,
        app: &AppHandle<Wry>,
        label: Option<&str>,
        err_msg: &str,
    ) {
        log::error!("Session recovery operation failed: {}", err_msg);
        let target_label = label
            .map(|l| l.to_string())
            .or_else(|| lock_unpoisoned(&self.windows).active_editor_label());
        if let Some(lbl) = target_label {
            if let Some(win) = app.get_webview_window(&lbl) {
                emit_to_window(
                    &win,
                    "mt::show-notification",
                    json!({
                        "title": t("sideBar.tree.sessionSaveFailed"),
                        "type": "error",
                        "message": "Keep this window open and save your documents before quitting.",
                    }),
                );
            }
        }
    }

    pub fn handle_second_instance(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        argv: Vec<String>,
        cwd: String,
    ) {
        log::info!("{}", t("error.otherInstanceDetected"));
        let parsed = parse_args(argv.into_iter().skip(1));
        let paths = Self::startup_cli_paths(&parsed, &cwd);
        let host = self.clone();
        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            if parsed.new_window {
                host.open_path_list(&app_handle, paths, true).await;
            } else if !paths.is_empty() {
                host.open_path_list(&app_handle, paths, false).await;
            } else {
                let active = {
                    let reg = lock_unpoisoned(&host.windows);
                    reg.active_label
                        .clone()
                        .or_else(|| reg.by_label.keys().next().cloned())
                };
                if let Some(lbl) = active {
                    if let Some(win) = app_handle.get_webview_window(&lbl) {
                        bring_window_to_front(&win);
                    }
                }
            }
        });
    }

    pub async fn open_path_list(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        paths: Vec<StartupPath>,
        force_new_window: bool,
    ) {
        let _guard = self.open_queue_lock.lock().await;
        let open_files_in_new_win = self.preferences.get_bool("openFilesInNewWindow", false);

        let mut dirs = Vec::new();
        let mut files = Vec::new();
        let mut file_opts = HashMap::new();
        for item in paths {
            if item.is_dir {
                if !dirs.contains(&item.path) {
                    dirs.push(item.path);
                }
            } else {
                if !files.contains(&item.path) {
                    files.push(item.path.clone());
                }
                file_opts.insert(
                    item.path,
                    FileOpenOptions {
                        read_only: Some(item.read_only),
                        allow_missing: item.allow_missing,
                        ..Default::default()
                    },
                );
            }
        }

        if !force_new_window {
            let mut remaining_dirs = Vec::new();
            for dir in dirs {
                let dir_key = resolve_existing_path(&dir);
                let existing = {
                    let reg = lock_unpoisoned(&self.windows);
                    reg.by_label.values().find_map(|m| {
                        if m.kind == WindowKind::Editor
                            && m.project_roots.roots.iter().any(|r| r.key == dir_key)
                        {
                            Some(m.label.clone())
                        } else {
                            None
                        }
                    })
                };
                if let Some(lbl) = existing {
                    if let Some(win) = app.get_webview_window(&lbl) {
                        bring_window_to_front(&win);
                    }
                } else {
                    remaining_dirs.push(dir);
                }
            }
            dirs = remaining_dirs;
        }

        if force_new_window {
            if let Some(first_dir) = dirs.first().cloned() {
                let _ = self.create_editor_window(
                    app,
                    Some(&first_dir),
                    &files,
                    &[],
                    &file_opts,
                );
            } else {
                let _ = self.create_editor_window(app, None, &files, &[], &file_opts);
            }
            return;
        }

        if !open_files_in_new_win {
            let target_label = {
                let reg = lock_unpoisoned(&self.windows);
                reg.active_editor_label()
            };
            if let Some(lbl) = target_label {
                for (idx, file_path) in files.iter().enumerate() {
                    let opts = file_opts.get(file_path).cloned().unwrap_or_default();
                    let _ = self
                        .open_file(app, &lbl, file_path, opts, idx == 0)
                        .await;
                }
                if let Some(win) = app.get_webview_window(&lbl) {
                    if !files.is_empty() {
                        bring_window_to_front(&win);
                    }
                }
            } else if !files.is_empty() {
                let _ = self.create_editor_window(app, None, &files, &[], &file_opts);
            }
        } else {
            for file_path in files {
                let _ = self.create_editor_window(app, None, &[file_path], &[], &file_opts);
            }
        }

        for dir in dirs {
            let _ = self.create_editor_window(app, Some(&dir), &[], &[], &file_opts);
        }
    }

    pub fn apply_preferences_patch(&self, app: &AppHandle<Wry>, patch: &Value) -> PreferenceUpdateResult {
        let res = self.preferences.update_patch(patch);
        if let PreferenceUpdateResult::Persisted { ref preferences } = res {
            self.broadcast_preferences_side_effects(app, patch, preferences);
        }
        res
    }

    fn broadcast_preferences_side_effects(
        &self,
        app: &AppHandle<Wry>,
        patch: &Value,
        full_prefs: &Map<String, Value>,
    ) {
        if let Some(obj) = patch.as_object() {
            let mut broadcast_obj = obj.clone();
            broadcast_obj.remove("titleBarStyle");

            let follow_enabled = obj.get("followSystemTheme").and_then(|v| v.as_bool());
            let mut theme_to_apply: Option<String> = None;

            if follow_enabled == Some(true) {
                let sys_dark = should_use_dark_colors();
                let target = if sys_dark {
                    self.preferences.get_string("darkModeTheme", "dark")
                } else {
                    self.preferences.get_string("lightModeTheme", "light")
                };
                theme_to_apply = Some(target);
            } else if self.preferences.get_bool("followSystemTheme", false)
                && (obj.contains_key("lightModeTheme") || obj.contains_key("darkModeTheme"))
            {
                let sys_dark = should_use_dark_colors();
                let target = if sys_dark {
                    obj.get("darkModeTheme")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| self.preferences.get_string("darkModeTheme", "dark"))
                } else {
                    obj.get("lightModeTheme")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| self.preferences.get_string("lightModeTheme", "light"))
                };
                theme_to_apply = Some(target);
            }

            if let Some(next_theme) = theme_to_apply {
                let _ = self
                    .preferences
                    .update_patch(&json!({ "theme": next_theme }));
                broadcast_obj.insert("theme".into(), Value::String(next_theme));
            }

            if obj.contains_key("theme") || obj.contains_key("followSystemTheme") {
                self.app_menu.update_theme_checks();
            }

            if let Some(lang) = obj.get("language").and_then(|v| v.as_str()) {
                set_language(lang);
                self.app_menu.rebuild_all(app);
                emit_to_all_windows(app, "language-changed", lang);
            }

            if obj.contains_key("autoSave")
                || obj.contains_key("texMathDollars")
                || obj.contains_key("githubAlerts")
                || obj.contains_key("showPandocConvert")
            {
                self.app_menu.rebuild_all(app);
            }

            if obj.contains_key("spellcheckerEnabled") {
                let enabled = self.preferences.get_bool("spellcheckerEnabled", false);
                self.spellchecker.set_enabled(enabled);
            }
            if let Some(lang) = obj.get("spellcheckerLanguage").and_then(|v| v.as_str()) {
                let _ = self.spellchecker.switch_language(lang);
            }

            let updated_full = self.preferences.get_all();
            let _ = full_prefs;
            for win in app.webview_windows().values() {
                emit_to_window(win, "mt::preferences::changed", &updated_full);
                if !broadcast_obj.is_empty() {
                    emit_to_window(win, "mt::user-preference", &broadcast_obj);
                }
            }
        }
    }

    pub async fn handle_invoke(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        window: &WebviewWindow<Wry>,
        channel: &str,
        args: Vec<Value>,
    ) -> Result<Value, String> {
        let label = window.label().to_string();
        let (numeric_id, session_id) = {
            let reg = lock_unpoisoned(&self.windows);
            let meta = reg.by_label.get(&label);
            (
                meta.map(|m| m.numeric_id).unwrap_or(0),
                meta.and_then(|m| m.session_id.clone()),
            )
        };

        match channel {
            "mt::state::get-window-initialization" => {
                let init = self.build_window_initialization(&label)?;
                serde_json::to_value(init).map_err(|e| e.to_string())
            }
            "mt::state::register-untitled" => {
                let sid = session_id.ok_or_else(|| "Unrecognized editor window".to_string())?;
                let req = args.first().cloned().unwrap_or(Value::Null);
                let token = req
                    .get("contextToken")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let token_ok = lock_unpoisoned(&self.service).context_matches(&sid, token);
                if !token_ok {
                    return Ok(json!({ "status": "failed", "reason": "stale-context" }));
                }
                let Some(title) = req.get("title").and_then(|v| v.as_str()) else {
                    return Ok(json!({ "status": "failed", "reason": "invalid-data" }));
                };
                let markdown = match req.get("markdown") {
                    None | Some(Value::Null) => "",
                    Some(Value::String(s)) => s.as_str(),
                    _ => return Ok(json!({ "status": "failed", "reason": "invalid-data" })),
                };
                let selected = req
                    .get("selected")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let doc = self
                    .register_new_document(app, &sid, title, markdown, selected)
                    .await?;
                Ok(json!({ "status": "registered", "document": doc }))
            }
            "mt::state::checkpoint" => {
                let sid = session_id.ok_or_else(|| "Unrecognized editor window".to_string())?;
                let raw = args.first().cloned().unwrap_or(Value::Null);
                let req: WindowCheckpointRequest =
                    serde_json::from_value(raw).map_err(|e| e.to_string())?;
                let (result, preview_valid, snapshot) = {
                    let mut svc = lock_unpoisoned(&self.service);
                    let res = svc.checkpoint(&sid, &req);
                    let preview_valid = matches!(res, PersistResult::Persisted { .. })
                        && req.preview_document_id.as_ref().is_some_and(|pid| {
                            svc.get_window(&sid)
                                .is_some_and(|w| w.documents.iter().any(|d| d.id == *pid))
                        });
                    let snap = svc.get_window(&sid);
                    (res, preview_valid, snap)
                };
                if matches!(result, PersistResult::Persisted { .. }) {
                    let mut reg = lock_unpoisoned(&self.windows);
                    if let Some(meta) = reg.by_label.get_mut(&label) {
                        meta.preview_document_id = if preview_valid {
                            req.preview_document_id.clone()
                        } else {
                            None
                        };
                    }
                }

                let matched_sender = {
                    let mut pending = lock_unpoisoned(&self.pending_checkpoints);
                    if let Some(entry) = pending.get(&sid) {
                        if req.close_transaction_id.as_deref()
                            == Some(entry.transaction_id.as_str())
                        {
                            pending.remove(&sid)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };
                if let Some(pending) = matched_sender {
                    lock_unpoisoned(&self.service)
                        .cancel_close_checkpoint(&sid, &pending.transaction_id);
                    if matches!(result, PersistResult::Persisted { .. }) {
                        if let Some(snap) = snapshot {
                            let _ = pending.sender.send(Ok(snap));
                        } else {
                            let _ = pending
                                .sender
                                .send(Err("Final checkpoint was not persisted".into()));
                        }
                    } else {
                        let _ = pending
                            .sender
                            .send(Err("Final checkpoint was not persisted".into()));
                    }
                }
                serde_json::to_value(result).map_err(|e| e.to_string())
            }
            "mt::state::save-document" => {
                let sid = session_id.ok_or_else(|| "Unrecognized editor window".to_string())?;
                let token = arg_str(&args, 0);
                let doc_id = arg_str(&args, 1);
                let save_as = arg_bool(&args, 2, false);
                if !lock_unpoisoned(&self.service).context_matches(&sid, &token) {
                    return Ok(json!({ "status": "failed" }));
                }
                let res = self.save_document(app, &sid, &doc_id, save_as, false).await;
                serde_json::to_value(res).map_err(|e| e.to_string())
            }
            "mt::state::close-documents" => {
                let sid = session_id.ok_or_else(|| "Unrecognized editor window".to_string())?;
                let token = arg_str(&args, 0);
                let ids: Vec<String> = args
                    .get(1)
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                if !lock_unpoisoned(&self.service).context_matches(&sid, &token) || ids.is_empty() {
                    return Ok(json!({ "status": "failed" }));
                }
                Ok(self.close_documents(app, &sid, &ids).await)
            }
            "mt::preferences::get" | "mt::ask-for-user-preference" => {
                Ok(Value::Object(self.preferences.get_all()))
            }
            "mt::ask-for-user-data" => Ok(Value::Object(self.data_center.get_all())),
            "mt::get-current-language" => {
                let lang = self.preferences.get_string("language", "en");
                let effective = if lang.is_empty() {
                    get_current_language()
                } else {
                    lang
                };
                Ok(Value::String(effective))
            }
            "mt::ask-for-image-auto-path" => {
                let req = args.first().cloned().unwrap_or(Value::Null);
                let pathname = req
                    .get("pathname")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let src = req.get("src").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let results = search_files_in_dir(&pathname, &src).await;
                serde_json::to_value(results).map_err(|e| e.to_string())
            }
            "mt::preferences::update" => {
                let patch = args.first().cloned().unwrap_or(Value::Null);
                let res = self.apply_preferences_patch(app, &patch);
                serde_json::to_value(res).map_err(|e| e.to_string())
            }
            "mt::preferences::choose-directory" => {
                let picked = show_pick_folder_async(app, Some(window), None).await;
                Ok(picked.map(Value::String).unwrap_or(Value::Null))
            }
            "mt::get-recently-used-documents" => {
                let recent = self.recent_docs.clone();
                let docs: Vec<RecentDocument> =
                    tokio::task::spawn_blocking(move || recent.read())
                        .await
                        .map_err(|e| e.to_string())?;
                serde_json::to_value(docs).map_err(|e| e.to_string())
            }
            "mt::project-remove-root" => {
                let key = arg_str(&args, 0);
                let ok = self.remove_root(app, &label, &key).await.unwrap_or(false);
                Ok(Value::Bool(ok))
            }
            "mt::project-retry-root" => {
                let key = arg_str(&args, 0);
                let ok = self.retry_root(app, &label, &key);
                Ok(Value::Bool(ok))
            }
            "mt::project-move-item" => {
                let req: SidebarMoveReqInput = args
                    .first()
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .ok_or_else(|| "Invalid sidebar move request".to_string())?;
                Ok(self.move_sidebar_item(app, &label, &req).await)
            }
            "mt::set-document-read-only" => {
                let tab_id = arg_str(&args, 0);
                let Some(ro) = args.get(1).and_then(|v| v.as_bool()) else {
                    return Err("Invalid document mode".to_string());
                };
                if tab_id.is_empty() {
                    return Err("Invalid document mode".to_string());
                }
                self.doc_writes.set_read_only(numeric_id, &tab_id, ro).await;
                Ok(Value::Null)
            }
            "mt::ask-for-image-path" => {
                let picked = show_pick_image_async(app, Some(window)).await;
                Ok(Value::String(picked.unwrap_or_default()))
            }
            "mt::boot-info-async" | "mt::boot-info" => {
                serde_json::to_value(build_boot_info(&self.env)).map_err(|e| e.to_string())
            }
            "mt::clipboard::write-text" => {
                let text = arg_str(&args, 0);
                let ok = tokio::task::spawn_blocking(move || clipboard::write_text(&text))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Value::Bool(ok))
            }
            "mt::clipboard::read-text" => {
                let text = tokio::task::spawn_blocking(clipboard::read_text)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Value::String(text))
            }
            "mt::clipboard::read-html" => {
                let html = tokio::task::spawn_blocking(clipboard::read_html)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Value::String(html))
            }
            "mt::clipboard::guess-file-path" => {
                let path = tokio::task::spawn_blocking(clipboard::guess_file_path)
                    .await
                    .map_err(|e| e.to_string())?;
                if path.is_empty() {
                    Ok(Value::Null)
                } else {
                    Ok(Value::String(path))
                }
            }
            "mt::clipboard::write-image" => {
                let png = arg_bytes(&args, 0)?;
                let opts: Option<ClipboardImageWriteOptions> = args
                    .get(1)
                    .filter(|v| !v.is_null())
                    .and_then(|v| serde_json::from_value(v.clone()).ok());
                let cb = self.clipboard.clone();
                let owner = label.clone();
                let ok = tokio::task::spawn_blocking(move || cb.write_image(&owner, &png, opts))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Value::Bool(ok))
            }
            "mt::clipboard::begin-image-copy" => {
                let marker = arg_opt_str(&args, 0);
                let cb = self.clipboard.clone();
                let owner = label.clone();
                let ticket = tokio::task::spawn_blocking(move || {
                    cb.begin_image_copy(&owner, marker.as_deref())
                })
                .await
                .map_err(|e| e.to_string())?;
                serde_json::to_value(ticket).map_err(|e| e.to_string())
            }
            "mt::clipboard::cancel-image-copy" => {
                let ticket = arg_u64(&args, 0).unwrap_or(0);
                self.clipboard.cancel_image_copy(&label, ticket);
                Ok(Value::Null)
            }
            "mt::clipboard::read-image-source" => {
                let src = arg_str(&args, 0);
                let res = clipboard::read_image_source(&src).await;
                serde_json::to_value(res).map_err(|e| e.to_string())
            }
            "mt::link::fetch-html" => {
                let url = arg_str(&args, 0);
                let html = fetch_link_html(&url).await?;
                Ok(Value::String(html))
            }
            "mt::cmd::exists" => {
                let name = arg_str(&args, 0);
                let exists = tokio::task::spawn_blocking(move || command_exists(&name))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Value::Bool(exists))
            }
            "mt::diagram::fetch-plantuml" => {
                let server = arg_str(&args, 0);
                let encoded = arg_str(&args, 1);
                let format = arg_str(&args, 2);
                let configured = self
                    .preferences
                    .get_string("plantumlServer", "");
                let Some(url) = build_plantuml_url(&server, &encoded, &format, &configured) else {
                    return Ok(json!({ "ok": false, "error": "Invalid PlantUML request" }));
                };
                let res = fetch_image(&url, false, false).await;
                serde_json::to_value(res).map_err(|e| e.to_string())
            }
            "mt::dialog::show-save" => {
                let req: SaveDialogRequest = args
                    .first()
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or(SaveDialogRequest {
                        title: None,
                        default_path: None,
                        filters: None,
                    });
                let default_pb = req.default_path.as_deref().map(PathBuf::from);
                let filters = req.filters.unwrap_or_default();
                let picked = show_save_dialog_async(
                    app,
                    Some(window),
                    req.title.as_deref(),
                    default_pb.as_deref(),
                    &filters,
                )
                .await;
                Ok(picked.map(Value::String).unwrap_or(Value::Null))
            }
            "mt::fonts::list" => {
                let list = tokio::task::spawn_blocking(fonts::get_system_font_families)
                    .await
                    .map_err(|e| e.to_string())??;
                serde_json::to_value(list).map_err(|e| e.to_string())
            }
            "mt::fs-trash-item" => {
                let pathname = arg_str(&args, 0);
                let win_c = window.clone();
                let res = tokio::task::spawn_blocking(move || {
                    confirm_and_trash_item(Some(&win_c), &pathname)
                })
                .await
                .map_err(|e| e.to_string())??;
                Ok(Value::Bool(res))
            }
            "mt::fs::copy" => {
                let src = arg_str(&args, 0);
                let dest = arg_str(&args, 1);
                tokio::task::spawn_blocking(move || copy_recursive(&src, &dest))
                    .await
                    .map_err(|e| e.to_string())??;
                Ok(Value::Null)
            }
            "mt::fs::copy-with-content-hash" => {
                let src = arg_str(&args, 0);
                let out_dir = arg_str(&args, 1);
                let res =
                    tokio::task::spawn_blocking(move || copy_with_content_hash(&src, &out_dir))
                        .await
                        .map_err(|e| e.to_string())??;
                Ok(Value::String(res))
            }
            "mt::fs::empty-dir" => {
                let p = arg_str(&args, 0);
                tokio::task::spawn_blocking(move || empty_dir_fs(&p))
                    .await
                    .map_err(|e| e.to_string())??;
                Ok(Value::Null)
            }
            "mt::fs::ensure-dir" => {
                let p = arg_str(&args, 0);
                tokio::task::spawn_blocking(move || fs::create_dir_all(&p).map_err(|e| e.to_string()))
                    .await
                    .map_err(|e| e.to_string())??;
                Ok(Value::Null)
            }
            "mt::fs::is-directory" => {
                let p = arg_str(&args, 0);
                let res = tokio::task::spawn_blocking(move || is_directory(&p))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Value::Bool(res))
            }
            "mt::fs::is-executable" => {
                let p = arg_str(&args, 0);
                let res = tokio::task::spawn_blocking(move || is_executable_file(&p))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Value::Bool(res))
            }
            "mt::fs::is-file" => {
                let p = arg_str(&args, 0);
                let res = tokio::task::spawn_blocking(move || is_file(&p))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Value::Bool(res))
            }
            "mt::fs::move" => {
                let src = arg_str(&args, 0);
                let dest = arg_str(&args, 1);
                let src_c = src.clone();
                let dest_c = dest.clone();
                if let Some(sid) = session_id {
                    self.move_resource(app, &sid, &src, &dest, move || {
                        move_path_no_overwrite(&src_c, &dest_c)
                    })
                    .await?;
                } else {
                    tokio::task::spawn_blocking(move || move_path_no_overwrite(&src_c, &dest_c))
                        .await
                        .map_err(|e| e.to_string())??;
                }
                Ok(Value::Null)
            }
            "mt::fs::output-file" => {
                let p = arg_str(&args, 0);
                let bytes = arg_data_bytes(args.get(1))?;
                tokio::task::spawn_blocking(move || {
                    if let Some(parent) = Path::new(&p).parent() {
                        if !parent.as_os_str().is_empty() {
                            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                        }
                    }
                    fs::write(&p, &bytes).map_err(|e| e.to_string())
                })
                .await
                .map_err(|e| e.to_string())??;
                Ok(Value::Null)
            }
            "mt::fs::path-exists" => {
                let p = arg_str(&args, 0);
                let exists = tokio::task::spawn_blocking(move || Path::new(&p).exists())
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Value::Bool(exists))
            }
            "mt::fs::read-file" => {
                let p = arg_str(&args, 0);
                let enc = arg_opt_str(&args, 1);
                tokio::task::spawn_blocking(move || -> Result<Value, String> {
                    let bytes = fs::read(&p).map_err(|e| e.to_string())?;
                    if let Some(encoding_name) = enc.filter(|s| !s.is_empty()) {
                        let decoded = crate::encoding::decode_bytes(
                            &bytes,
                            &FileEncoding {
                                encoding: encoding_name,
                                is_bom: false,
                            },
                        )?;
                        Ok(Value::String(decoded))
                    } else {
                        serde_json::to_value(bytes).map_err(|e| e.to_string())
                    }
                })
                .await
                .map_err(|e| e.to_string())?
            }
            "mt::fs::readdir" => {
                let p = arg_str(&args, 0);
                let names = tokio::task::spawn_blocking(move || -> Result<Vec<String>, String> {
                    let mut out = Vec::new();
                    for entry in fs::read_dir(&p).map_err(|e| e.to_string())? {
                        let entry = entry.map_err(|e| e.to_string())?;
                        out.push(entry.file_name().to_string_lossy().into_owned());
                    }
                    Ok(out)
                })
                .await
                .map_err(|e| e.to_string())??;
                serde_json::to_value(names).map_err(|e| e.to_string())
            }
            "mt::fs::stat" => {
                let p = arg_str(&args, 0);
                let stat = tokio::task::spawn_blocking(move || stat_path(&p))
                    .await
                    .map_err(|e| e.to_string())??;
                serde_json::to_value(stat).map_err(|e| e.to_string())
            }
            "mt::fs::unlink" => {
                let p = arg_str(&args, 0);
                tokio::task::spawn_blocking(move || fs::remove_file(&p).map_err(|e| e.to_string()))
                    .await
                    .map_err(|e| e.to_string())??;
                Ok(Value::Null)
            }
            "mt::fs::write-file" => {
                let p = arg_str(&args, 0);
                let bytes = arg_data_bytes(args.get(1))?;
                tokio::task::spawn_blocking(move || fs::write(&p, &bytes).map_err(|e| e.to_string()))
                    .await
                    .map_err(|e| e.to_string())??;
                Ok(Value::Null)
            }
            "mt::i18n::is-supported" => {
                Ok(Value::Bool(is_language_supported(&arg_str(&args, 0))))
            }
            "mt::i18n::load" => Ok(load_translations(&arg_str(&args, 0))),
            "mt::i18n::supported" => {
                serde_json::to_value(get_supported_languages()).map_err(|e| e.to_string())
            }
            "mt::keybinding-get-all-keys" => {
                serde_json::to_value(self.keybindings.get_all_keys()).map_err(|e| e.to_string())
            }
            "mt::keybinding-get-keyboard-info" => {
                let info = tokio::task::spawn_blocking(get_keyboard_info)
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::to_value(info).map_err(|e| e.to_string())
            }
            "mt::keybinding-get-pref-keybindings" => {
                serde_json::to_value(self.keybindings.get_pref_keybindings())
                    .map_err(|e| e.to_string())
            }
            "mt::keybinding-save-user-keybindings" => {
                let parsed = parse_keybindings_arg(args.first());
                let saved = self.keybindings.set_user_keybindings(parsed);
                self.app_menu.rebuild_all(app);
                let all_keys = self.keybindings.get_all_keys();
                emit_to_all_windows(app, "mt::keybindings-response", &all_keys);
                Ok(Value::Bool(saved))
            }
            "mt::pandoc::command" => {
                let info = tokio::task::spawn_blocking(resolve_pandoc_command)
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::to_value(info).map_err(|e| e.to_string())
            }
            "mt::paths::is-image" => {
                let p = arg_str(&args, 0);
                let res = tokio::task::spawn_blocking(move || is_image_file(&p))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Value::Bool(res))
            }
            "mt::paths::is-same-sync" => {
                let a = arg_str(&args, 0);
                let b = arg_str(&args, 1);
                let same = tokio::task::spawn_blocking(move || is_same_path(&a, &b))
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Value::Bool(same))
            }
            "mt::rg::start" => {
                let req: RipgrepRequest = args
                    .first()
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .ok_or_else(|| "Invalid ripgrep request".to_string())?;
                let search_id = req.search_id.clone();
                self.ripgrep.start(window.clone(), req);
                Ok(json!({ "searchId": search_id }))
            }
            "mt::shell::open-external" => {
                let url = arg_str(&args, 0);
                tokio::task::spawn_blocking(move || open_external(&url))
                    .await
                    .map_err(|e| e.to_string())??;
                Ok(Value::Null)
            }
            "mt::shell::open-path" => {
                let p = arg_str(&args, 0);
                let out = tokio::task::spawn_blocking(move || match open_path(&p) {
                    Ok(()) => String::new(),
                    Err(e) => e,
                })
                .await
                .map_err(|e| e.to_string())?;
                Ok(Value::String(out))
            }
            "mt::spellchecker-get-available-dictionaries" => {
                let sc = self.spellchecker.clone();
                let dicts = tokio::task::spawn_blocking(move || sc.get_available_dictionaries())
                    .await
                    .map_err(|e| e.to_string())?;
                serde_json::to_value(dicts).map_err(|e| e.to_string())
            }
            "mt::spellchecker-get-custom-dictionary-words" => {
                serde_json::to_value(self.spellchecker.get_custom_dictionary_words())
                    .map_err(|e| e.to_string())
            }
            "mt::spellchecker-remove-word" => {
                let word = arg_str(&args, 0);
                let sc = self.spellchecker.clone();
                let ok = tokio::task::spawn_blocking(move || sc.remove_word(&word))
                    .await
                    .map_err(|e| e.to_string())??;
                Ok(Value::Bool(ok))
            }
            "mt::spellchecker-set-enabled" => {
                let enabled = arg_bool(&args, 0, false);
                self.spellchecker.set_enabled(enabled);
                Ok(Value::Bool(true))
            }
            "mt::spellchecker-switch-language" => {
                let lang = arg_str(&args, 0);
                let sc = self.spellchecker.clone();
                let ok = tokio::task::spawn_blocking(move || sc.switch_language(&lang))
                    .await
                    .map_err(|e| e.to_string())??;
                Ok(Value::Bool(ok))
            }
            "mt::uploader::upload" => {
                let req: UploadRequest = args
                    .first()
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .ok_or_else(|| "Invalid upload request".to_string())?;
                let uploaded = tokio::task::spawn_blocking(move || handle_upload(req))
                    .await
                    .map_err(|e| e.to_string())??;
                Ok(Value::String(uploaded))
            }
            "mt::win::is-fullscreen" => Ok(Value::Bool(window.is_fullscreen().unwrap_or(false))),
            "mt::win::is-maximized" => Ok(Value::Bool(window.is_maximized().unwrap_or(false))),
            _ => Err(format!("Unsupported invoke channel: {}", channel)),
        }
    }

    pub fn handle_send(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        window: &WebviewWindow<Wry>,
        channel: &str,
        args: Vec<Value>,
    ) {
        let label = window.label().to_string();
        let host = self.clone();
        let app_c = app.clone();
        let win_c = window.clone();

        match channel {
            "mt::window-initialized" => {
                let (startup_ready_active, session_id) = {
                    let mut reg = lock_unpoisoned(&self.windows);
                    let sid = reg.by_label.get(&label).and_then(|m| m.session_id.clone());
                    if let Some(meta) = reg.by_label.get_mut(&label) {
                        meta.ready_renderer = true;
                    }
                    let all_ready = !reg.startup_window_ids.is_empty()
                        && reg.startup_window_ids.iter().all(|id| {
                            reg.session_to_label
                                .get(id)
                                .and_then(|lbl| reg.by_label.get(lbl))
                                .is_some_and(|m| m.ready_renderer)
                        });
                    let active_lbl = if all_ready {
                        let target = reg
                            .startup_active_id
                            .as_ref()
                            .and_then(|id| reg.session_to_label.get(id).cloned());
                        reg.startup_window_ids.clear();
                        reg.startup_active_id = None;
                        target
                    } else {
                        None
                    };
                    (active_lbl, sid)
                };
                let _ = session_id;
                bring_window_to_front(window);
                let line_ending = self.preferences.get_preferred_eol();
                self.app_menu.update_line_ending_menu(&label, line_ending);
                if let Some(active_lbl) = startup_ready_active {
                    if let Some(active_win) = app.get_webview_window(&active_lbl) {
                        bring_window_to_front(&active_win);
                    }
                }
            }
            "mt::project-renderer-ready" => {
                let (numeric_id, restored) = {
                    let mut reg = lock_unpoisoned(&self.windows);
                    let Some(meta) = reg.by_label.get_mut(&label) else {
                        return;
                    };
                    (meta.numeric_id, meta.project_roots.take_restored_to_watch())
                };
                for root in restored {
                    let root_path = root.pathname.clone();
                    self.watcher
                        .watch(numeric_id, &root_path, WatchKind::Dir, Some(root));
                }
            }
            "mt::forget-document" => {
                let tab_id = arg_str(&args, 0);
                let numeric_id = self.numeric_id_for_label(&label);
                self.doc_writes.forget(numeric_id, &tab_id);
            }
            "mt::update-document-mode" => {
                let read_only = arg_bool(&args, 0, false);
                let has_doc = arg_bool(&args, 1, true);
                self.app_menu.update_reading_mode(&label, read_only, has_doc);
            }
            "app-create-editor-window" | "mt::cmd-new-editor-window" => {
                tauri::async_runtime::spawn(async move {
                    let _ = host.create_editor_window(&app_c, None, &[], &[], &HashMap::new());
                });
            }
            "app-create-settings-window" | "mt::open-setting-window" => {
                let cat = arg_opt_str(&args, 0);
                tauri::async_runtime::spawn(async move {
                    let _ = host.open_settings_window(&app_c, cat.as_deref());
                });
            }
            "app-open-directory-by-id" | "mt::open-directory-by-window-id" => {
                let target_id = arg_u64(&args, 0).unwrap_or(0);
                let dir_path = arg_str(&args, 1);
                let open_in_same = arg_bool(&args, 2, false);
                let target_label = self
                    .label_for_numeric_id(target_id)
                    .unwrap_or_else(|| label.clone());
                let open_folder_new_win = self.preferences.get_bool("openFolderInNewWindow", false);
                tauri::async_runtime::spawn(async move {
                    if open_in_same || !open_folder_new_win {
                        let _ = host.change_folder(&app_c, &target_label, &dir_path, true).await;
                    } else {
                        let _ =
                            host.create_editor_window(&app_c, Some(&dir_path), &[], &[], &HashMap::new());
                    }
                });
            }
            "app-open-file-by-id" | "mt::open-file-by-window-id" => {
                let target_id = arg_u64(&args, 0).unwrap_or(0);
                let raw_path = arg_str(&args, 1);
                let file_path = normalize_and_resolve_path(&raw_path);
                let opts = parse_file_open_options(args.get(2));
                let target_label = self
                    .label_for_numeric_id(target_id)
                    .unwrap_or_else(|| label.clone());
                let open_new = self.preferences.get_bool("openFilesInNewWindow", false);
                tauri::async_runtime::spawn(async move {
                    if open_new {
                        let mut map = HashMap::new();
                        map.insert(file_path.clone(), opts);
                        let _ = host.create_editor_window(&app_c, None, &[file_path], &[], &map);
                    } else {
                        let _ = host
                            .open_file(&app_c, &target_label, &file_path, opts, true)
                            .await;
                    }
                });
            }
            "app-open-files-by-id" => {
                let target_id = arg_u64(&args, 0).unwrap_or(0);
                let files: Vec<String> = args
                    .get(1)
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let target_label = self
                    .label_for_numeric_id(target_id)
                    .unwrap_or_else(|| label.clone());
                let open_new = self.preferences.get_bool("openFilesInNewWindow", false);
                tauri::async_runtime::spawn(async move {
                    if open_new {
                        let _ = host.create_editor_window(&app_c, None, &files, &[], &HashMap::new());
                    } else {
                        let md_files: Vec<String> = files
                            .into_iter()
                            .filter_map(|p| normalize_markdown_path(&p))
                            .filter(|i| !i.is_dir)
                            .map(|i| i.path)
                            .collect();
                        for (idx, p) in md_files.iter().enumerate() {
                            let _ = host
                                .open_file(
                                    &app_c,
                                    &target_label,
                                    p,
                                    FileOpenOptions::default(),
                                    idx == 0,
                                )
                                .await;
                        }
                    }
                });
            }
            "app-open-markdown-by-id" => {
                let target_id = arg_u64(&args, 0).unwrap_or(0);
                let markdown = arg_str(&args, 1);
                let target_label = self
                    .label_for_numeric_id(target_id)
                    .unwrap_or_else(|| label.clone());
                let open_new = self.preferences.get_bool("openFilesInNewWindow", false);
                tauri::async_runtime::spawn(async move {
                    if open_new {
                        let _ = host.create_editor_window(
                            &app_c,
                            None,
                            &[],
                            &[markdown],
                            &HashMap::new(),
                        );
                    } else if let Some(sid) = host.session_id_for_label(&target_label) {
                        let _ = host
                            .register_new_document(&app_c, &sid, "", &markdown, true)
                            .await;
                    }
                });
            }
            "mt::open-file" => {
                let file_path = arg_str(&args, 0);
                let opts = parse_file_open_options(args.get(1));
                let open_new = self.preferences.get_bool("openFilesInNewWindow", false);
                tauri::async_runtime::spawn(async move {
                    if open_new {
                        let mut map = HashMap::new();
                        map.insert(file_path.clone(), opts);
                        let _ = host.create_editor_window(&app_c, None, &[file_path], &[], &map);
                    } else {
                        let _ = host.open_file(&app_c, &label, &file_path, opts, true).await;
                    }
                });
            }
            "mt::cancel-pending-preview" => {
                let req_id = arg_u64(&args, 0);
                let mut reg = lock_unpoisoned(&self.windows);
                if let Some(meta) = reg.by_label.get_mut(&label) {
                    if meta.latest_preview_req_id == req_id {
                        meta.latest_preview_req_id = None;
                    }
                }
            }
            "mt::set-user-preference" | "set-user-preference" => {
                let patch = args.first().cloned().unwrap_or(Value::Null);
                let _ = self.apply_preferences_patch(app, &patch);
            }
            "broadcast-preferences-changed" => {
                let patch = args.first().cloned().unwrap_or(Value::Null);
                let full = self.preferences.get_all();
                self.broadcast_preferences_side_effects(app, &patch, &full);
            }
            "mt::cmd-toggle-autosave" => {
                let cur = self.preferences.get_bool("autoSave", false);
                let _ = self.apply_preferences_patch(app, &json!({ "autoSave": !cur }));
            }
            "mt::ask-for-user-preference" => {
                emit_to_window(window, "mt::user-preference", self.preferences.get_all());
            }
            "mt::ask-for-user-data" => {
                emit_to_window(window, "mt::user-preference", self.data_center.get_all());
            }
            "mt::set-user-data" => {
                if let Some(obj) = args.first().and_then(|v| v.as_object()) {
                    let changed = self.data_center.set_items(obj);
                    if !changed.is_empty() {
                        emit_to_all_windows(app, "mt::user-preference", &changed);
                    }
                }
            }
            "broadcast-user-data-changed" => {
                if let Some(obj) = args.first().and_then(|v| v.as_object()) {
                    emit_to_all_windows(app, "mt::user-preference", obj);
                }
            }
            "set-image-folder-path" => {
                let path = arg_str(&args, 0);
                let mut map = Map::new();
                map.insert("imageFolderPath".into(), Value::String(path));
                let changed = self.data_center.set_items(&map);
                if !changed.is_empty() {
                    emit_to_all_windows(app, "mt::user-preference", &changed);
                }
            }
            "mt::ask-for-modify-image-folder-path" => {
                let initial = arg_opt_str(&args, 0).filter(|s| !s.is_empty());
                tauri::async_runtime::spawn(async move {
                    let chosen = match initial {
                        Some(p) => Some(p),
                        None => show_pick_folder_async(&app_c, Some(&win_c), None).await,
                    };
                    if let Some(folder) = chosen {
                        let mut map = Map::new();
                        map.insert("imageFolderPath".into(), Value::String(folder));
                        let changed = host.data_center.set_items(&map);
                        if !changed.is_empty() {
                            emit_to_all_windows(&app_c, "mt::user-preference", &changed);
                        }
                    }
                });
            }
            "mt::add-recently-used-document" | "menu-add-recently-used" => {
                let file_path = arg_str(&args, 0);
                self.app_menu.add_recently_used_document(app, &file_path);
            }
            "mt::remove-recently-used-document" => {
                let pathname = arg_str(&args, 0);
                self.app_menu.remove_recently_used_document(app, &pathname);
            }
            "menu-clear-recently-used" => {
                self.app_menu.clear_recently_used_documents(app);
            }
            "mt::app-try-quit" => {
                tauri::async_runtime::spawn(async move {
                    host.quit_all(&app_c).await;
                });
            }
            "mt::cmd-close-window" | "mt::win::close" => {
                tauri::async_runtime::spawn(async move {
                    let kind = {
                        let reg = lock_unpoisoned(&host.windows);
                        reg.by_label.get(&label).map(|m| m.kind)
                    };
                    if kind == Some(WindowKind::Settings) {
                        host.force_close_by_label(&app_c, &label);
                    } else {
                        host.close_editor_window(&app_c, &label).await;
                    }
                });
            }
            "mt::cmd-open-file" => {
                tauri::async_runtime::spawn(async move {
                    host.cmd_open_file(&app_c, &win_c).await;
                });
            }
            "mt::cmd-open-folder" => {
                tauri::async_runtime::spawn(async move {
                    host.cmd_open_folder(&app_c, &win_c).await;
                });
            }
            "mt::cmd-add-folder" | "mt::ask-for-open-project-in-sidebar" => {
                tauri::async_runtime::spawn(async move {
                    host.cmd_add_folder(&app_c, &win_c).await;
                });
            }
            "mt::cmd-import-file" => {
                tauri::async_runtime::spawn(async move {
                    host.cmd_import_file(&app_c, &win_c).await;
                });
            }
            "mt::ask-for-image-auto-path" => {
                let req = args.first().cloned().unwrap_or(Value::Null);
                let pathname = req
                    .get("pathname")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let src = req.get("src").and_then(|v| v.as_str()).unwrap_or("").to_string();
                let id = req
                    .get("id")
                    .and_then(|v| {
                        v.as_str()
                            .map(|s| s.to_string())
                            .or_else(|| v.as_u64().map(|n| n.to_string()))
                    })
                    .unwrap_or_default();
                tauri::async_runtime::spawn(async move {
                    let results = search_files_in_dir(&pathname, &src).await;
                    emit_to_window(&win_c, &format!("mt::response-of-image-path-{}", id), results);
                });
            }
            "mt::get-current-language" => {
                let lang = self.preferences.get_string("language", "en");
                let effective = if lang.is_empty() {
                    get_current_language()
                } else {
                    lang
                };
                emit_to_window(window, "mt::current-language", effective);
            }
            "mt::handle-renderer-error" => {
                let err = args.first().cloned().unwrap_or(Value::Null);
                let msg = err
                    .get("message")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unknown error");
                let stack = err
                    .get("stack")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let detail = format!("{}\n\n{}", msg, stack);
                log::error!("Renderer error: {}", detail);
                let title = t("error.unexpectedRendererProcess");
                tauri::async_runtime::spawn(async move {
                    show_error_with_copy_dialog(&app_c, Some(&win_c), &title, &detail).await;
                });
            }
            "mt::keybinding-debug-dump-keyboard-info" => {
                let dump_path = std::env::temp_dir().join("marktext_keyboard_info.json");
                if let Ok(json_text) = serde_json::to_string_pretty(&get_keyboard_info()) {
                    if fs::write(&dump_path, json_text).is_ok() {
                        let _ = open_path(&dump_path.to_string_lossy());
                    }
                }
            }
            "mt::open-keybindings-config" => {
                let cfg_path = self.keybindings.ensure_config_file();
                let _ = open_path(&cfg_path.to_string_lossy());
            }
            "mt::request-keybindings" => {
                emit_to_window(window, "mt::keybindings-response", self.keybindings.get_all_keys());
            }
            "mt::make-screenshot" | "screen-capture" => {
                screenshot::capture_screenshot_and_notify(window);
            }
            // Auto-update is disabled; ignore any legacy update triggers silently.
            "mt::check-for-update" | "mt::NEED_UPDATE" => {}
            "mt::log" => {
                let level = arg_str(&args, 0);
                let msg = format_log_args(args.get(1..).unwrap_or(&[]));
                match level.as_str() {
                    "error" => log::error!("[renderer] {}", msg),
                    "warn" => log::warn!("[renderer] {}", msg),
                    "info" => log::info!("[renderer] {}", msg),
                    _ => log::debug!("[renderer] {}", msg),
                }
            }
            "mt::menu::popup" => {
                let template: Vec<MenuTemplateItem> = args
                    .first()
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let pos: Option<MenuPopupPosition> = args
                    .get(1)
                    .and_then(|v| serde_json::from_value(v.clone()).ok());
                let popup_id = arg_opt_str(&args, 2);
                let x = pos.as_ref().and_then(|p| p.x).unwrap_or(0.0);
                let y = pos.as_ref().and_then(|p| p.y).unwrap_or(0.0);

                let (wid, prev_popup_id) = {
                    let mut reg = lock_unpoisoned(&self.windows);
                    reg.last_popup_label = Some(label.clone());
                    let wid = reg.by_label.get(&label).map(|m| m.numeric_id).unwrap_or(0);
                    let prev = reg
                        .by_label
                        .get_mut(&label)
                        .and_then(|m| std::mem::replace(&mut m.active_popup_id, popup_id.clone()));
                    (wid, prev)
                };
                if let Some(prev_id) = prev_popup_id {
                    emit_to_window(
                        window,
                        "mt::menu::closed",
                        json!({ "windowId": wid, "popupId": prev_id }),
                    );
                }

                let popped_ok = if let Ok(menu) = build_dynamic_popup_menu(app, &template) {
                    use tauri::menu::ContextMenu;
                    menu.popup_at(
                        window.as_ref().window(),
                        Position::Logical(LogicalPosition::new(x, y)),
                    )
                    .is_ok()
                } else {
                    false
                };

                if !popped_ok {
                    let mut reg = lock_unpoisoned(&self.windows);
                    if let Some(meta) = reg.by_label.get_mut(&label) {
                        if meta.active_popup_id == popup_id {
                            meta.active_popup_id = None;
                        }
                    }
                    emit_to_window(
                        window,
                        "mt::menu::closed",
                        json!({ "windowId": wid, "popupId": popup_id }),
                    );
                } else if cfg!(windows) {
                    // On Windows, `TrackPopupMenu` blocks until dismissal while `WM_COMMAND`
                    // arrives right after return. Wait briefly so clicks are never dropped before
                    // notifying dismissal when the user cancelled without selecting an item.
                    let expected_id = popup_id.clone();
                    tauri::async_runtime::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                        let still_active = {
                            let mut reg = lock_unpoisoned(&host.windows);
                            if let Some(meta) = reg.by_label.get_mut(&label) {
                                if meta.active_popup_id == expected_id {
                                    meta.active_popup_id = None;
                                    true
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        };
                        if still_active {
                            emit_to_window(
                                &win_c,
                                "mt::menu::closed",
                                json!({ "windowId": wid, "popupId": expected_id }),
                            );
                        }
                    });
                }
            }
            "mt::menu::popup-application" => {
                lock_unpoisoned(&self.windows).last_popup_label = Some(label.clone());
                let pos: Option<MenuPopupPosition> = args
                    .first()
                    .and_then(|v| serde_json::from_value(v.clone()).ok());
                let x = pos.as_ref().and_then(|p| p.x).unwrap_or(0.0);
                let y = pos.as_ref().and_then(|p| p.y).unwrap_or(0.0);
                self.app_menu.popup_application_menu(app, window, x, y);
            }
            "mt::editor-selection-changed" => {
                let target_id = arg_u64(&args, 0).unwrap_or(0);
                let target_label = self
                    .label_for_numeric_id(target_id)
                    .unwrap_or_else(|| label.clone());
                if let Some(state_val) = args.get(1) {
                    let sel = map_frontend_selection_to_menu(state_val);
                    self.app_menu.update_paragraph_menu(&target_label, &sel);
                    let is_disabled = state_val
                        .get("isDisabled")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                        || state_val
                            .get("isCodeFences")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                    let empty_fmt = SelectionFormatState::default();
                    if is_disabled {
                        self.app_menu
                            .update_format_menu(&target_label, true, &empty_fmt);
                    }
                }
            }
            "mt::update-format-menu" => {
                let target_id = arg_u64(&args, 0).unwrap_or(0);
                let target_label = self
                    .label_for_numeric_id(target_id)
                    .unwrap_or_else(|| label.clone());
                let formats: Option<HashMap<String, bool>> = args
                    .get(1)
                    .and_then(|v| serde_json::from_value(v.clone()).ok());
                let sel = SelectionFormatState {
                    formats,
                    ..Default::default()
                };
                self.app_menu.update_format_menu(&target_label, false, &sel);
            }
            "mt::set-editor-format-menus-enabled" => {
                let target_id = arg_u64(&args, 0).unwrap_or(0);
                let enabled = arg_bool(&args, 1, true);
                let target_label = self
                    .label_for_numeric_id(target_id)
                    .unwrap_or_else(|| label.clone());
                self.app_menu.update_format_menu(
                    &target_label,
                    !enabled,
                    &SelectionFormatState::default(),
                );
            }
            "mt::update-line-ending-menu" => {
                let target_id = arg_u64(&args, 0).unwrap_or(0);
                let line_ending = arg_str(&args, 1);
                let target_label = self
                    .label_for_numeric_id(target_id)
                    .unwrap_or_else(|| label.clone());
                self.app_menu
                    .update_line_ending_menu(&target_label, &line_ending);
            }
            "mt::update-sidebar-menu" => {
                let target_id = arg_u64(&args, 0).unwrap_or(0);
                let visible = arg_bool(&args, 1, false);
                let target_label = self
                    .label_for_numeric_id(target_id)
                    .unwrap_or_else(|| label.clone());
                self.app_menu.update_sidebar_menu(&target_label, visible);
            }
            "mt::view-layout-changed" => {
                let target_id = arg_u64(&args, 0).unwrap_or(0);
                let target_label = self
                    .label_for_numeric_id(target_id)
                    .unwrap_or_else(|| label.clone());
                if let Some(layout) = args.get(1) {
                    self.app_menu.update_view_layout(&target_label, layout);
                }
            }
            "mt::format-link-click" => {
                let payload = args.first().cloned().unwrap_or(Value::Null);
                tauri::async_runtime::spawn(async move {
                    host.handle_format_link_click(&app_c, &win_c, &label, payload)
                        .await;
                });
            }
            "mt::rename" => {
                let payload = args.first().cloned().unwrap_or(Value::Null);
                let doc_id = payload
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let new_path = payload
                    .get("newPathname")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = host.rename_document(&app_c, &label, &doc_id, &new_path).await
                    {
                        log::error!("Rename document failed: {}", err);
                    }
                });
            }
            "mt::response-file-move-to" => {
                let payload = args.first().cloned().unwrap_or(Value::Null);
                let doc_id = payload
                    .get("id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = host.move_document(&app_c, &label, &doc_id).await {
                        log::error!("Move document failed: {}", err);
                    }
                });
            }
            "mt::response-export" => {
                if let Some(payload) = args
                    .first()
                    .and_then(|v| serde_json::from_value::<FrontendExportPayload>(v.clone()).ok())
                {
                    tauri::async_runtime::spawn(async move {
                        host.handle_export(&app_c, &win_c, payload).await;
                    });
                }
            }
            "mt::response-pandoc-export" => {
                if let Some(payload) = args.first().and_then(|v| {
                    serde_json::from_value::<FrontendPandocExportPayload>(v.clone()).ok()
                }) {
                    tauri::async_runtime::spawn(async move {
                        host.handle_pandoc_export(&app_c, &win_c, payload).await;
                    });
                }
            }
            "mt::response-print" => {
                // Renderer cleans up print styles on `window.onafterprint`; do not clear immediately.
                let _ = show_print_ui(window);
            }
            "mt::rg::cancel" => {
                let search_id = arg_str(&args, 0);
                self.ripgrep.cancel(&search_id, Some(window));
            }
            "mt::shell::open-external" => {
                let _ = open_external(&arg_str(&args, 0));
            }
            "mt::shell::show-item" => {
                let _ = show_item_in_folder(&arg_str(&args, 0));
            }
            "mt::win::maximize" => {
                let _ = window.maximize();
            }
            "mt::win::unmaximize" => {
                let _ = window.unmaximize();
            }
            "mt::win::minimize" => {
                let _ = window.minimize();
            }
            "mt::win::toggle-maximize" => {
                if window.is_maximized().unwrap_or(false) {
                    let _ = window.unmaximize();
                } else {
                    let _ = window.maximize();
                }
            }
            "mt::win::set-fullscreen" => {
                let flag = arg_bool(&args, 0, false);
                let _ = window.set_fullscreen(flag);
            }
            "mt::win::toggle-fullscreen" => {
                let cur = window.is_fullscreen().unwrap_or(false);
                let _ = window.set_fullscreen(!cur);
            }
            "mt::window-toggle-always-on-top" => {
                self.toggle_always_on_top(window, &label);
            }
            "window-toggle-always-on-top" => {
                let tid = arg_u64(&args, 0).unwrap_or(0);
                let tlabel = self
                    .label_for_numeric_id(tid)
                    .unwrap_or_else(|| label.clone());
                if let Some(win) = app.get_webview_window(&tlabel) {
                    self.toggle_always_on_top(&win, &tlabel);
                }
            }
            "mt::window-add-file-path" => {
                let (tlabel, file_path) = if args.len() >= 2 && args[0].is_u64() {
                    let tid = arg_u64(&args, 0).unwrap_or(0);
                    (
                        self.label_for_numeric_id(tid)
                            .unwrap_or_else(|| label.clone()),
                        arg_str(&args, 1),
                    )
                } else {
                    (label.clone(), arg_str(&args, 0))
                };
                self.watch_opened_file(&tlabel, &file_path);
            }
            "window-add-file-path" => {
                let tid = arg_u64(&args, 0).unwrap_or(0);
                let file_path = arg_str(&args, 1);
                if let Some(tlabel) = self.label_for_numeric_id(tid) {
                    self.watch_opened_file(&tlabel, &file_path);
                }
            }
            "window-change-file-path" => {
                let tid = arg_u64(&args, 0).unwrap_or(0);
                let old_path = arg_str(&args, 1);
                let new_path = arg_str(&args, 2);
                if let Some(tlabel) = self.label_for_numeric_id(tid) {
                    self.unwatch_opened_file(&tlabel, &old_path);
                    self.watch_opened_file(&tlabel, &new_path);
                }
            }
            "mt::window-tab-closed" => {
                let pathname = arg_str(&args, 0);
                self.unwatch_opened_file(&label, &pathname);
            }
            "window-close-by-id" => {
                let tid = arg_u64(&args, 0).unwrap_or(0);
                if let Some(tlabel) = self.label_for_numeric_id(tid) {
                    self.force_close_by_label(app, &tlabel);
                }
            }
            "window-file-saved" => {
                let tid = arg_u64(&args, 0).unwrap_or(0);
                let pathname = arg_str(&args, 1);
                self.watcher.ignore_changed_event(tid, &pathname, None);
            }
            "window-reload-by-id" => {
                let tid = arg_u64(&args, 0).unwrap_or(0);
                if let Some(tlabel) = self.label_for_numeric_id(tid) {
                    if let Some(win) = app.get_webview_window(&tlabel) {
                        let _ = win.eval("window.location.reload()");
                    }
                }
            }
            "watcher-unwatch-all-by-id" => {
                let tid = arg_u64(&args, 0).unwrap_or(0);
                self.watcher.unwatch_by_window_id(tid);
            }
            "watcher-unwatch-directory" => {
                let tid = arg_u64(&args, 0).unwrap_or(0);
                self.watcher
                    .unwatch(tid, &arg_str(&args, 1), WatchKind::Dir);
            }
            "watcher-unwatch-file" => {
                let tid = arg_u64(&args, 0).unwrap_or(0);
                self.watcher
                    .unwatch(tid, &arg_str(&args, 1), WatchKind::File);
            }
            "watcher-watch-directory" => {
                let tid = arg_u64(&args, 0).unwrap_or(0);
                self.watcher
                    .watch(tid, &arg_str(&args, 1), WatchKind::Dir, None);
            }
            "watcher-watch-file" => {
                let tid = arg_u64(&args, 0).unwrap_or(0);
                self.watcher
                    .watch(tid, &arg_str(&args, 1), WatchKind::File, None);
            }
            "mt::window::drop" => {
                let files: Vec<String> = args
                    .first()
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                tauri::async_runtime::spawn(async move {
                    for file in files {
                        if Path::new(&file).is_dir() {
                            host.open_file_or_folder(
                                &app_c,
                                &label,
                                &file,
                                FileOpenOptions::default(),
                            )
                            .await;
                            continue;
                        }
                        if is_markdown_file(&file) {
                            let resolved = normalize_and_resolve_path(&file);
                            let _ = host
                                .open_file(&app_c, &label, &resolved, FileOpenOptions::default(), true)
                                .await;
                            continue;
                        }
                        let lower = file.to_ascii_lowercase();
                        if PANDOC_EXTENSIONS
                            .iter()
                            .any(|ext| lower.ends_with(&format!(".{ext}")))
                        {
                            let has_pandoc = tokio::task::spawn_blocking(pandoc_exists)
                                .await
                                .unwrap_or(false);
                            if !has_pandoc {
                                emit_to_window(
                                    &win_c,
                                    "mt::pandoc-not-exists",
                                    json!({
                                        "title": import_warning_title(),
                                        "type": "warning",
                                        "message": t("dialog.installPandoc"),
                                        "time": 10000,
                                    }),
                                );
                            } else if let Err(err) =
                                host.import_pandoc_file(&app_c, &label, &file).await
                            {
                                log::error!("Pandoc import failed for {}: {}", file, err);
                                emit_to_window(
                                    &win_c,
                                    "mt::show-notification",
                                    json!({
                                        "title": import_warning_title(),
                                        "type": "error",
                                        "message": escape_html(&err).replace('\n', "<br>"),
                                    }),
                                );
                            }
                            continue;
                        }
                    }
                });
            }
            _ => {
                log::debug!("Unhandled mt_send channel: {}", channel);
            }
        }
    }

    pub fn handle_menu_event(self: &Arc<Self>, app: &AppHandle<Wry>, menu_id: &str) {
        let target_label = {
            let mut reg = lock_unpoisoned(&self.windows);
            let popup_lbl = if menu_id.starts_with("popup.") || menu_id.starts_with("cm.") {
                reg.last_popup_label.take()
            } else {
                None
            };
            popup_lbl
                .or_else(|| {
                    app.webview_windows()
                        .values()
                        .find(|w| w.is_focused().unwrap_or(false))
                        .map(|w| w.label().to_string())
                })
                .or_else(|| reg.active_label.clone())
                .or_else(|| reg.active_editor_label())
                .or_else(|| reg.by_label.keys().next().cloned())
        };
        let Some(label) = target_label else {
            return;
        };
        let Some(win) = app.get_webview_window(&label) else {
            return;
        };
        self.execute_command(app, &win, menu_id);
    }

    pub fn execute_command(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        win: &WebviewWindow<Wry>,
        command_id: &str,
    ) {
        let label = win.label().to_string();

        if let Some(rest) = command_id.strip_prefix("popup.") {
            let (wid, popup_id) = {
                let mut reg = lock_unpoisoned(&self.windows);
                let wid = reg.by_label.get(&label).map(|m| m.numeric_id).unwrap_or(0);
                let pid = reg
                    .by_label
                    .get_mut(&label)
                    .and_then(|m| m.active_popup_id.take());
                (wid, pid)
            };
            let id = if rest.starts_with("label:") { "" } else { rest };
            emit_to_window(
                win,
                "mt::menu::click",
                json!({ "windowId": wid, "id": id, "popupId": popup_id }),
            );
            emit_to_window(
                win,
                "mt::menu::closed",
                json!({ "windowId": wid, "popupId": popup_id }),
            );
            return;
        }

        if let Some(path) = command_id.strip_prefix("recent.open:") {
            let pathname = path.to_string();
            let host = self.clone();
            let app_c = app.clone();
            tauri::async_runtime::spawn(async move {
                host.open_file_or_folder(&app_c, &label, &pathname, FileOpenOptions::default())
                    .await;
            });
            return;
        }

        if let Some(theme_id) = command_id.strip_prefix("theme.") {
            if !theme_id.starts_with("header.") && theme_id != "follow-disabled" {
                let _ = self.apply_preferences_patch(app, &json!({ "theme": theme_id }));
            }
            return;
        }

        if let Some(target) = command_id.strip_prefix("file.export-pandoc.") {
            let tgt = target.to_string();
            let win_c = win.clone();
            tauri::async_runtime::spawn(async move {
                let exists = tokio::task::spawn_blocking(pandoc_exists)
                    .await
                    .unwrap_or(false);
                if exists {
                    emit_to_window(&win_c, "mt::export-with-pandoc", tgt);
                } else {
                    emit_to_window(
                        &win_c,
                        "mt::pandoc-not-exists",
                        json!({
                            "title": t("dialog.exportWarning"),
                            "type": "warning",
                            "message": t("dialog.installPandoc"),
                            "time": 10000,
                        }),
                    );
                }
            });
            return;
        }

        if let Some(rest) = command_id.strip_prefix("cm.") {
            match rest {
                "spell.switch-language" => {
                    emit_to_window(win, "mt::spelling-show-switch-language", ());
                }
                "spell.edit-dictionary" => {
                    let h = self.clone();
                    let a = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let _ = h.open_settings_window(&a, Some("editor"));
                    });
                }
                "insert-before" => {
                    emit_to_window(win, "mt::cm-insert-paragraph", "before");
                }
                "insert-after" => {
                    emit_to_window(win, "mt::cm-insert-paragraph", "after");
                }
                "cut" => {
                    let _ = win.eval("document.execCommand('cut')");
                }
                "copy" => {
                    let _ = win.eval("document.execCommand('copy')");
                }
                "paste" => {
                    self.paste_into_window(win, true);
                }
                "copy-as-rich" => {
                    emit_to_window(win, "mt::cm-copy-as-rich", ());
                }
                "copy-as-html" => {
                    emit_to_window(win, "mt::cm-copy-as-html", ());
                }
                "paste-as-plain-text" => {
                    emit_to_window(win, "mt::cm-paste-as-plain-text", ());
                }
                _ if rest.starts_with("spell.add:") => {
                    let word = &rest["spell.add:".len()..];
                    let _ = self.spellchecker.add_word(word);
                }
                _ if rest.starts_with("spell.replace:") => {
                    let pair = &rest["spell.replace:".len()..];
                    if let Some((word, replacement)) = pair.split_once('|') {
                        emit_to_window(
                            win,
                            "mt::spelling-replace-misspelling",
                            json!({ "word": word, "replacement": replacement }),
                        );
                    }
                }
                _ => {}
            }
            return;
        }

        match command_id {
            "pref.cut" | "edit.cut" => {
                let _ = win.eval("document.execCommand('cut')");
            }
            "pref.copy" | "edit.copy" => {
                let _ = win.eval("document.execCommand('copy')");
            }
            "pref.paste" => {
                self.paste_into_window(win, false);
            }
            "edit.paste" => {
                self.paste_into_window(win, true);
            }
            "pref.selectAll" => {
                let _ = win.eval("document.execCommand('selectAll')");
            }
            "file.new-tab" => {
                emit_to_window(win, "mt::new-untitled-tab", ());
            }
            "file.new-window" => {
                let h = self.clone();
                let a = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = h.create_editor_window(&a, None, &[], &[], &HashMap::new());
                });
            }
            "file.open-file" => {
                let h = self.clone();
                let a = app.clone();
                let w = win.clone();
                tauri::async_runtime::spawn(async move { h.cmd_open_file(&a, &w).await });
            }
            "file.open-folder" => {
                let h = self.clone();
                let a = app.clone();
                let w = win.clone();
                tauri::async_runtime::spawn(async move { h.cmd_open_folder(&a, &w).await });
            }
            "file.open-recent-more" => {
                emit_to_window(win, "mt::execute-command-by-id", "file.quick-open-recent");
            }
            "file.clear-recent" => {
                self.app_menu.clear_recently_used_documents(app);
            }
            "file.save" => {
                emit_to_window(win, "mt::editor-ask-file-save", ());
            }
            "file.save-as" => {
                emit_to_window(win, "mt::editor-ask-file-save-as", ());
            }
            "file.auto-save" => {
                let cur = self.preferences.get_bool("autoSave", false);
                let _ = self.apply_preferences_patch(app, &json!({ "autoSave": !cur }));
            }
            "file.move-file" => {
                emit_to_window(win, "mt::editor-move-file", ());
            }
            "file.rename-file" => {
                emit_to_window(win, "mt::editor-rename-file", ());
            }
            "file.export-html" => {
                emit_to_window(win, "mt::show-export-dialog", "styledHtml");
            }
            "file.export-file.pdf" => {
                emit_to_window(win, "mt::show-export-dialog", "pdf");
            }
            "file.import" => {
                let h = self.clone();
                let a = app.clone();
                let w = win.clone();
                tauri::async_runtime::spawn(async move { h.cmd_import_file(&a, &w).await });
            }
            "file.print" => {
                emit_to_window(win, "mt::show-export-dialog", "print");
            }
            "file.preferences" => {
                let h = self.clone();
                let a = app.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = h.open_settings_window(&a, None);
                });
            }
            "file.close-tab" => {
                emit_to_window(win, "mt::editor-close-tab", ());
            }
            "file.close-window" => {
                let h = self.clone();
                let a = app.clone();
                let lbl = label.clone();
                tauri::async_runtime::spawn(async move {
                    let kind = {
                        let reg = lock_unpoisoned(&h.windows);
                        reg.by_label.get(&lbl).map(|m| m.kind)
                    };
                    if kind == Some(WindowKind::Settings) {
                        h.force_close_by_label(&a, &lbl);
                    } else {
                        h.close_editor_window(&a, &lbl).await;
                    }
                });
            }
            "file.quit" => {
                let h = self.clone();
                let a = app.clone();
                tauri::async_runtime::spawn(async move { h.quit_all(&a).await });
            }
            "edit.undo" => {
                emit_to_window(win, "mt::editor-edit-action", "undo");
            }
            "edit.redo" => {
                emit_to_window(win, "mt::editor-edit-action", "redo");
            }
            "edit.copy-as-rich" => {
                emit_to_window(win, "mt::editor-edit-action", "copyAsRich");
            }
            "edit.copy-as-html" => {
                emit_to_window(win, "mt::editor-edit-action", "copyAsHtml");
            }
            "edit.paste-as-plaintext" => {
                emit_to_window(win, "mt::editor-edit-action", "pasteAsPlainText");
            }
            "edit.select-all" => {
                emit_to_window(win, "mt::editor-edit-action", "selectAll");
            }
            "edit.duplicate" => {
                emit_to_window(win, "mt::editor-edit-action", "duplicate");
            }
            "edit.create-paragraph" => {
                emit_to_window(win, "mt::editor-edit-action", "createParagraph");
            }
            "edit.delete-paragraph" => {
                emit_to_window(win, "mt::editor-edit-action", "deleteParagraph");
            }
            "edit.find" => {
                emit_to_window(win, "mt::editor-edit-action", "find");
            }
            "edit.find-next" => {
                emit_to_window(win, "mt::editor-edit-action", "findNext");
            }
            "edit.find-previous" => {
                emit_to_window(win, "mt::editor-edit-action", "findPrev");
            }
            "edit.replace" => {
                emit_to_window(win, "mt::editor-edit-action", "replace");
            }
            "edit.find-in-folder" => {
                emit_to_window(win, "mt::editor-edit-action", "findInFolder");
            }
            "edit.screenshot" => {
                screenshot::capture_screenshot_and_notify(win);
            }
            "edit.line-ending.crlf" => {
                emit_to_window(win, "mt::set-line-ending", "crlf");
            }
            "edit.line-ending.lf" => {
                emit_to_window(win, "mt::set-line-ending", "lf");
            }
            "paragraph.paragraph" => emit_paragraph(win, "paragraph"),
            "paragraph.heading-1" => emit_paragraph(win, "heading 1"),
            "paragraph.heading-2" => emit_paragraph(win, "heading 2"),
            "paragraph.heading-3" => emit_paragraph(win, "heading 3"),
            "paragraph.heading-4" => emit_paragraph(win, "heading 4"),
            "paragraph.heading-5" => emit_paragraph(win, "heading 5"),
            "paragraph.heading-6" => emit_paragraph(win, "heading 6"),
            "paragraph.upgrade-heading" => emit_paragraph(win, "upgrade heading"),
            "paragraph.degrade-heading" => emit_paragraph(win, "degrade heading"),
            "paragraph.table" => emit_paragraph(win, "table"),
            "paragraph.code-fence" => emit_paragraph(win, "pre"),
            "paragraph.quote-block" => emit_paragraph(win, "blockquote"),
            "paragraph.github-alerts" => emit_paragraph(win, "github-alert NOTE"),
            "paragraph.math-formula" => emit_paragraph(win, "mathblock"),
            "paragraph.html-block" => emit_paragraph(win, "html"),
            "paragraph.order-list" => emit_paragraph(win, "ol-order"),
            "paragraph.bullet-list" => emit_paragraph(win, "ul-bullet"),
            "paragraph.task-list" => emit_paragraph(win, "ul-task"),
            "paragraph.loose-list-item" => emit_paragraph(win, "loose-list-item"),
            "paragraph.horizontal-line" => emit_paragraph(win, "hr"),
            "paragraph.front-matter" => emit_paragraph(win, "front-matter"),
            "format.strong" => emit_format(win, "strong"),
            "format.emphasis" => emit_format(win, "em"),
            "format.underline" => emit_format(win, "u"),
            "format.superscript" => emit_format(win, "sup"),
            "format.subscript" => emit_format(win, "sub"),
            "format.highlight" => emit_format(win, "mark"),
            "format.inline-code" => emit_format(win, "inline_code"),
            "format.inline-math" => emit_format(win, "inline_math"),
            "format.strike" => emit_format(win, "del"),
            "format.hyperlink" => emit_format(win, "link"),
            "format.image" => emit_format(win, "image"),
            "format.clear-format" => emit_format(win, "clear"),
            "window.minimize" => {
                let _ = win.minimize();
            }
            "window.toggle-always-on-top" => {
                self.toggle_always_on_top(win, &label);
            }
            "window.zoomIn" => {
                let cur = self
                    .preferences
                    .get_item("zoom")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0);
                emit_to_window(win, "mt::window-zoom", (cur + 0.125).min(2.0));
            }
            "window.zoomOut" => {
                let cur = self
                    .preferences
                    .get_item("zoom")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(1.0);
                emit_to_window(win, "mt::window-zoom", (cur - 0.125).max(0.5));
            }
            "window.resetZoom" => {
                emit_to_window(win, "mt::window-zoom", 1.0_f64);
            }
            "window.toggle-full-screen" => {
                let cur = win.is_fullscreen().unwrap_or(false);
                let _ = win.set_fullscreen(!cur);
            }
            "window.bring-all-to-front" => {
                for w in app.webview_windows().values() {
                    bring_window_to_front(w);
                }
            }
            "view.command-palette" => {
                emit_to_window(win, "mt::show-command-palette", ());
            }
            "view.read-only-mode" => {
                emit_to_window(win, "mt::toggle-read-only", ());
            }
            "view.source-code-mode" => {
                emit_to_window(win, "mt::toggle-view-mode-entry", "sourceCode");
            }
            "view.typewriter-mode" => {
                emit_to_window(win, "mt::toggle-view-mode-entry", "typewriter");
            }
            "view.focus-mode" => {
                emit_to_window(win, "mt::toggle-view-mode-entry", "focus");
            }
            "view.toggle-sidebar" => {
                emit_to_window(win, "mt::toggle-view-layout-entry", "showSideBar");
            }
            "view.toggle-toc" => {
                emit_to_window(win, "mt::toggle-view-layout-entry", "showToc");
            }
            "view.toggle-tabbar" => {
                emit_to_window(win, "mt::toggle-view-layout-entry", "showTabBar");
            }
            "view.reload-images" => {
                emit_to_window(win, "mt::invalidate-image-cache", ());
            }
            "view.toggle-dev-tools" => {
                #[cfg(any(debug_assertions, feature = "devtools"))]
                if self.env.debug {
                    if win.is_devtools_open() {
                        win.close_devtools();
                    } else {
                        win.open_devtools();
                    }
                }
            }
            "view.dev-reload" => {
                if self.env.debug {
                    let _ = win.eval("window.location.reload()");
                }
            }
            "view.outline-collapse-all" | "view.outline-expand-all" => {
                emit_to_window(win, "mt::execute-command-by-id", command_id);
            }
            "tabs.cycleForward" | "tabs.switchToRight" => {
                emit_to_window(win, "mt::tabs-cycle-right", ());
            }
            "tabs.cycleBackward" | "tabs.switchToLeft" => {
                emit_to_window(win, "mt::tabs-cycle-left", ());
            }
            "tabs.switchToFirst" => {
                emit_to_window(win, "mt::switch-tab-by-index", 0usize);
            }
            "tabs.switchToSecond" => {
                emit_to_window(win, "mt::switch-tab-by-index", 1usize);
            }
            "tabs.switchToThird" => {
                emit_to_window(win, "mt::switch-tab-by-index", 2usize);
            }
            "tabs.switchToFourth" => {
                emit_to_window(win, "mt::switch-tab-by-index", 3usize);
            }
            "tabs.switchToFifth" => {
                emit_to_window(win, "mt::switch-tab-by-index", 4usize);
            }
            "tabs.switchToSixth" => {
                emit_to_window(win, "mt::switch-tab-by-index", 5usize);
            }
            "tabs.switchToSeventh" => {
                emit_to_window(win, "mt::switch-tab-by-index", 6usize);
            }
            "tabs.switchToEighth" => {
                emit_to_window(win, "mt::switch-tab-by-index", 7usize);
            }
            "tabs.switchToNinth" => {
                emit_to_window(win, "mt::switch-tab-by-index", 8usize);
            }
            "tabs.switchToTenth" => {
                emit_to_window(win, "mt::switch-tab-by-index", 9usize);
            }
            "help.markdown-reference" => {
                let _ = open_external("https://marktext.me/docs/markdown-syntax");
            }
            "help.changelog" => {
                let _ = open_external("https://github.com/marktext/marktext/releases");
            }
            "help.ask-question" => {
                let _ = open_external("https://github.com/marktext/marktext/discussions");
            }
            "help.report-bug" => {
                let _ = create_and_open_github_issue(None, None);
            }
            "help.view-source" => {
                let _ = open_external(GITHUB_REPO_URL);
            }
            "help.follow-us" => {
                let _ = open_external("https://twitter.com/marktextapp");
            }
            "help.support" => {
                let _ = open_external("https://github.com/sponsors/marktext");
            }
            "help.license" => {
                let _ = open_external("https://github.com/marktext/marktext/blob/develop/LICENSE");
            }
            "help.check-updates" => {}
            "help.about" => {
                emit_to_window(win, "mt::about-dialog", ());
            }
            _ => {
                emit_to_window(win, "mt::execute-command-by-id", command_id);
            }
        }
    }

    fn paste_into_window(&self, win: &WebviewWindow<Wry>, fallback_to_editor_plain: bool) {
        let text = clipboard::read_text();
        let escaped = serde_json::to_string(&text).unwrap_or_else(|_| "\"\"".to_string());
        if !fallback_to_editor_plain {
            // Preferences / standalone input paste path.
            let script = format!(
                "if (!document.execCommand('paste')) {{ document.execCommand('insertText', false, {}); }}",
                escaped
            );
            let _ = win.eval(&script);
        } else {
            // Handle focused plain inputs (Find bar, sidebar search) without colliding with Muya or CodeMirror.
            let script = format!(
                "(function(){{var e=document.activeElement;if(e&&(e.tagName==='INPUT'||e.tagName==='TEXTAREA')&&!e.closest('.CodeMirror')&&!e.closest('#ag-editor-id')){{if(!document.execCommand('paste')){{document.execCommand('insertText',false,{});}}}}}})()",
                escaped
            );
            let _ = win.eval(&script);
        }
        emit_to_window(
            win,
            "mt::editor-paste",
            json!({ "asPlainText": !fallback_to_editor_plain }),
        );
    }

    async fn cmd_open_file(self: &Arc<Self>, app: &AppHandle<Wry>, win: &WebviewWindow<Wry>) {
        let (tx, rx) = oneshot::channel();
        app.dialog()
            .file()
            .set_parent(win)
            .add_filter("Markdown document", MARKDOWN_EXTENSIONS)
            .pick_files(move |paths| {
                let _ = tx.send(paths);
            });
        let Some(Some(picked)) = rx.await.ok() else {
            return;
        };
        let file_paths: Vec<String> = picked
            .into_iter()
            .filter_map(|fp| fp.into_path().ok().map(|p| clean_path_string(&p)))
            .collect();
        if file_paths.is_empty() {
            return;
        }
        let open_new = self.preferences.get_bool("openFilesInNewWindow", false);
        if open_new {
            let _ = self.create_editor_window(app, None, &file_paths, &[], &HashMap::new());
        } else {
            let lbl = win.label();
            for (idx, fp) in file_paths.iter().enumerate() {
                let _ = self
                    .open_file(app, lbl, fp, FileOpenOptions::default(), idx == 0)
                    .await;
            }
        }
    }

    async fn cmd_open_folder(self: &Arc<Self>, app: &AppHandle<Wry>, win: &WebviewWindow<Wry>) {
        let Some(folder) = show_pick_folder_async(app, Some(win), None).await else {
            return;
        };
        self.open_file_or_folder(app, win.label(), &folder, FileOpenOptions::default())
            .await;
    }

    async fn cmd_add_folder(self: &Arc<Self>, app: &AppHandle<Wry>, win: &WebviewWindow<Wry>) {
        let title = t("menu.file.addFolder");
        let Some(folder) = show_pick_folder_async(app, Some(win), Some(&title)).await else {
            return;
        };
        if let Err(err) = self.change_folder(app, win.label(), &folder, false).await {
            log::error!("Unable to choose a project folder: {}", err);
            emit_to_window(
                win,
                "mt::show-notification",
                json!({
                    "title": title,
                    "type": "error",
                    "message": err,
                }),
            );
        }
    }

    async fn cmd_import_file(self: &Arc<Self>, app: &AppHandle<Wry>, win: &WebviewWindow<Wry>) {
        let has_pandoc = tokio::task::spawn_blocking(pandoc_exists)
            .await
            .unwrap_or(false);
        if !has_pandoc {
            emit_to_window(
                win,
                "mt::pandoc-not-exists",
                json!({
                    "title": import_warning_title(),
                    "type": "warning",
                    "message": t("dialog.installPandoc"),
                    "time": 10000,
                }),
            );
            return;
        }
        let (tx, rx) = oneshot::channel();
        app.dialog()
            .file()
            .set_parent(win)
            .add_filter("All Files", PANDOC_EXTENSIONS)
            .pick_file(move |fp| {
                let _ = tx.send(fp);
            });
        let Some(Some(fp)) = rx.await.ok() else {
            return;
        };
        if let Ok(p) = fp.into_path() {
            if let Err(err) = self
                .import_pandoc_file(app, win.label(), &clean_path_string(&p))
                .await
            {
                log::error!("Pandoc import failed: {}", err);
                emit_to_window(
                    win,
                    "mt::show-notification",
                    json!({
                        "title": import_warning_title(),
                        "type": "error",
                        "message": escape_html(&err).replace('\n', "<br>"),
                    }),
                );
            }
        }
    }

    async fn import_pandoc_file(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        label: &str,
        pathname: &str,
    ) -> Result<(), String> {
        let ext = Path::new(pathname)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("html")
            .to_ascii_lowercase();
        let pandoc_from = match ext.as_str() {
            "tex" | "ltx" => "latex",
            "rest" => "rst",
            "wiki" => "mediawiki",
            other => other,
        };
        let from_arg = format!("-f{}", pandoc_from);
        let p_clone = pathname.to_string();
        let md = tokio::task::spawn_blocking(move || {
            pandoc_convert(&from_arg, "markdown", &p_clone, &[])
        })
        .await
        .map_err(|e| e.to_string())??;

        let open_new = self.preferences.get_bool("openFilesInNewWindow", false);
        if open_new {
            let _ = self.create_editor_window(app, None, &[], &[md], &HashMap::new());
        } else if let Some(sid) = self.session_id_for_label(label) {
            let _ = self.register_new_document(app, &sid, "", &md, true).await?;
        }
        Ok(())
    }

    async fn open_file_or_folder(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        label: &str,
        pathname: &str,
        options: FileOpenOptions,
    ) {
        let resolved = normalize_and_resolve_path(pathname);
        if is_file(&resolved) {
            let open_new = self.preferences.get_bool("openFilesInNewWindow", false);
            if open_new {
                let mut map = HashMap::new();
                map.insert(resolved.clone(), options);
                let _ = self.create_editor_window(app, None, &[resolved], &[], &map);
            } else {
                let _ = self
                    .open_file(app, label, &resolved, options, true)
                    .await;
            }
        } else if is_directory(&resolved) {
            let open_folder_new = self.preferences.get_bool("openFolderInNewWindow", false);
            if open_folder_new {
                let _ =
                    self.create_editor_window(app, Some(&resolved), &[], &[], &HashMap::new());
            } else {
                let _ = self.change_folder(app, label, &resolved, true).await;
            }
        }
    }

    async fn handle_format_link_click(
        self: &Arc<Self>,
        app: &AppHandle<Wry>,
        win: &WebviewWindow<Wry>,
        label: &str,
        payload: Value,
    ) {
        let href = payload
            .pointer("/data/href")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let text = payload
            .pointer("/data/text")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty());
        let Some(raw_url) = href.or(text) else {
            return;
        };
        let dirname = payload
            .get("dirname")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let read_only = payload.get("readOnly").and_then(|v| v.as_bool());

        let url_candidate = raw_url
            .strip_prefix('<')
            .and_then(|s| s.strip_suffix('>'))
            .unwrap_or(raw_url);
        if url_candidate == raw_url && raw_url.chars().any(char::is_whitespace) {
            emit_to_window(
                win,
                "mt::show-notification",
                json!({
                    "title": "Links cannot contain spaces",
                    "type": "error",
                    "message": "Either URI encode: <code>My%20Link.md</code> <br> or wrap it in brackets: <br> <code>&lt;./My Link.md&gt;</code>. <br> See CommonMark #488 for details.",
                }),
            );
            return;
        }

        if URL_REG.is_match(url_candidate) {
            let _ = open_external(url_candidate);
            return;
        }
        if has_scheme_prefix(url_candidate) {
            return;
        }

        let (pathname, anchor) = resolve_local_link_target(url_candidate, dirname);
        if pathname.is_empty() {
            return;
        }
        if is_markdown_file(&pathname) {
            let opts = FileOpenOptions {
                anchor: if anchor.is_empty() {
                    None
                } else {
                    Some(anchor)
                },
                read_only,
                ..Default::default()
            };
            self.open_file_or_folder(app, label, &pathname, opts).await;
        } else {
            let target_path = Path::new(&pathname);
            if needs_unsafe_executable_confirm(target_path) {
                let (title, msg, detail, open_btn, cancel_btn) =
                    unsafe_executable_prompt(target_path);
                let confirmed = show_confirm_dialog_async(
                    app,
                    Some(win),
                    &format!("{}\n\n{}", msg, detail),
                    &open_btn,
                    &cancel_btn,
                    MessageDialogKind::Warning,
                )
                .await;
                let _ = title;
                if !confirmed {
                    return;
                }
            }
            let _ = open_path(&pathname);
        }
    }

    async fn handle_export(
        &self,
        app: &AppHandle<Wry>,
        win: &WebviewWindow<Wry>,
        payload: FrontendExportPayload,
    ) {
        let Some(ext) = export_extension(&payload.kind) else {
            return;
        };
        let dirname = payload
            .pathname
            .as_deref()
            .filter(|s| !s.is_empty())
            .and_then(|p| Path::new(p).parent())
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| {
                dirs::document_dir().unwrap_or_else(|| PathBuf::from(&self.env.paths.cwd))
            });
        let stem_raw = payload
            .pathname
            .as_deref()
            .filter(|s| !s.is_empty())
            .and_then(|p| Path::new(p).file_stem().and_then(|s| s.to_str()))
            .or(payload.title.as_deref());
        let stem = config::sanitize_filename(stem_raw);
        let default_path = dirname.join(format!("{}{}", stem, ext));

        let filters = if payload.kind == "pdf" {
            vec![DialogFilterInput {
                name: "Portable Document Format".into(),
                extensions: vec!["pdf".into()],
            }]
        } else {
            vec![DialogFilterInput {
                name: "Hypertext Markup Language".into(),
                extensions: vec!["html".into()],
            }]
        };

        let chosen = show_save_dialog_async(app, Some(win), None, Some(&default_path), &filters).await;
        let Some(file_path) = chosen else {
            if payload.kind == "pdf" {
                emit_to_window(win, "mt::print-service-clearup", ());
            }
            return;
        };

        let res: Result<(), String> = (async {
            assert_export_destination(payload.pathname.as_deref(), &file_path)?;
            if payload.kind == "pdf" {
                let opts: PdfExportOptions = payload
                    .page_options
                    .as_ref()
                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default();
                let export_res = export_window_to_pdf(win, &file_path, opts).await;
                emit_to_window(win, "mt::print-service-clearup", ());
                export_res?;
            } else {
                let content = payload
                    .content
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| "No HTML content found.".to_string())?;
                let fp_c = file_path.clone();
                let bytes = content.as_bytes().to_vec();
                tokio::task::spawn_blocking(move || atomic_write_bytes(&fp_c, &bytes))
                    .await
                    .map_err(|e| e.to_string())??;
            }
            Ok(())
        })
        .await;

        match res {
            Ok(()) => {
                emit_to_window(
                    win,
                    "mt::export-success",
                    json!({ "type": payload.kind, "filePath": file_path }),
                );
            }
            Err(err) => {
                log::error!("Error while exporting: {}", err);
                emit_to_window(
                    win,
                    "mt::show-notification",
                    json!({
                        "title": t("editor.export.error"),
                        "type": "error",
                        "message": if err.is_empty() {
                            t_with("editor.export.errorExporting", &[("type", payload.kind.as_str())])
                        } else {
                            err
                        },
                    }),
                );
            }
        }
    }

    async fn handle_pandoc_export(
        &self,
        app: &AppHandle<Wry>,
        win: &WebviewWindow<Wry>,
        payload: FrontendPandocExportPayload,
    ) {
        let Some(format) = PANDOC_EXPORT_FORMATS
            .iter()
            .find(|f| f.id == payload.target)
        else {
            log::error!("Unknown pandoc export target: {}", payload.target);
            return;
        };

        let source_dir = if payload.pathname.is_empty() {
            None
        } else {
            Path::new(&payload.pathname)
                .parent()
                .map(|p| p.to_string_lossy().into_owned())
        };
        let stem_raw = if !payload.pathname.is_empty() {
            Path::new(&payload.pathname)
                .file_stem()
                .and_then(|s| s.to_str())
        } else {
            Some(payload.title.as_str())
        };
        let stem = config::sanitize_filename(stem_raw);
        let base_dir = source_dir
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::document_dir().unwrap_or_else(|| PathBuf::from(&self.env.paths.cwd))
            });
        let default_path = base_dir.join(format!("{}{}", stem, format.extension));
        let filters = vec![DialogFilterInput {
            name: format.label.to_string(),
            extensions: vec![format.extension.trim_start_matches('.').to_string()],
        }];

        let Some(chosen) =
            show_save_dialog_async(app, Some(win), None, Some(&default_path), &filters).await
        else {
            return;
        };

        let src_opt = if payload.pathname.is_empty() {
            None
        } else {
            Some(payload.pathname.as_str())
        };
        if let Err(err) = assert_export_destination(src_opt, &chosen) {
            emit_to_window(
                win,
                "mt::show-notification",
                json!({
                    "title": t_with("editor.export.failed", &[("type", format.label)]),
                    "type": "error",
                    "message": err,
                }),
            );
            return;
        }

        let pandoc_req = PandocExportPayload {
            markdown: payload.markdown,
            target: format.target.to_string(),
            output_path: chosen.clone(),
            source_dir,
            document_title: if format.target == "epub3" {
                Some(if payload.title.is_empty() {
                    stem
                } else {
                    payload.title
                })
            } else {
                None
            },
            language: Some(get_current_language()),
            options: PandocReaderOptions {
                github_alerts: payload.github_alerts.unwrap_or(false),
                super_sub_script: payload.super_sub_script,
                footnotes: payload.footnote,
                tex_math_dollars: payload.tex_math_dollars,
                tex_math_gfm: payload.tex_math_gfm,
                tex_math_single_backslash: payload.tex_math_single_backslash,
                tex_math_double_backslash: payload.tex_math_double_backslash,
                fancy_lists: payload.fancy_lists,
            },
        };

        let res = tokio::task::spawn_blocking(move || pandoc_export_file(&pandoc_req))
            .await
            .map_err(|e| e.to_string())
            .and_then(|r| r);

        match res {
            Ok(out) => {
                if !out.warnings.trim().is_empty() {
                    let (warn_title, warn_msg) = format_export_warning_message(&out.warnings, 5);
                    emit_to_window(
                        win,
                        "mt::show-notification",
                        json!({
                            "title": warn_title,
                            "type": "warning",
                            "message": escape_html(&warn_msg).replace('\n', "<br>"),
                        }),
                    );
                }
                emit_to_window(
                    win,
                    "mt::export-success",
                    json!({
                        "type": format.id,
                        "filePath": chosen,
                        "linksMedia": out.links_media,
                    }),
                );
            }
            Err(err) => {
                log::error!("Error while exporting with pandoc: {}", err);
                emit_to_window(
                    win,
                    "mt::show-notification",
                    json!({
                        "title": t_with("editor.export.failed", &[("type", format.label)]),
                        "type": "error",
                        "message": escape_html(&err).replace('\n', "<br>"),
                    }),
                );
            }
        }
    }

    fn toggle_always_on_top(&self, win: &WebviewWindow<Wry>, label: &str) {
        let next = {
            let mut reg = lock_unpoisoned(&self.windows);
            let Some(meta) = reg.by_label.get_mut(label) else {
                return;
            };
            meta.always_on_top = !meta.always_on_top;
            meta.always_on_top
        };
        let _ = win.set_always_on_top(next);
        self.app_menu.update_always_on_top(label, next);
    }

    fn watch_opened_file(&self, label: &str, file_path: &str) {
        let canonical = resolve_existing_path(file_path);
        let target = if canonical.is_empty() {
            file_path.to_string()
        } else {
            canonical
        };
        let numeric_id = {
            let mut reg = lock_unpoisoned(&self.windows);
            let Some(meta) = reg.by_label.get_mut(label) else {
                return;
            };
            if !meta.opened_files.iter().any(|p| is_same_path(p, &target)) {
                meta.opened_files.push(target.clone());
            }
            meta.numeric_id
        };
        self.watcher
            .watch(numeric_id, &target, WatchKind::File, None);
    }

    fn unwatch_opened_file(&self, label: &str, file_path: &str) {
        let canonical = resolve_existing_path(file_path);
        let target = if canonical.is_empty() {
            file_path.to_string()
        } else {
            canonical
        };
        let numeric_id = {
            let mut reg = lock_unpoisoned(&self.windows);
            let Some(meta) = reg.by_label.get_mut(label) else {
                return;
            };
            meta.opened_files
                .retain(|p| !is_same_path(p, &target) && !is_same_path(p, file_path));
            meta.numeric_id
        };
        self.watcher
            .unwatch(numeric_id, &target, WatchKind::File);
    }

    pub fn numeric_id_for_label(&self, label: &str) -> u64 {
        lock_unpoisoned(&self.windows)
            .by_label
            .get(label)
            .map(|m| m.numeric_id)
            .unwrap_or(0)
    }

    pub fn label_for_numeric_id(&self, id: u64) -> Option<String> {
        lock_unpoisoned(&self.windows)
            .numeric_to_label
            .get(&id)
            .cloned()
    }

    pub fn session_id_for_label(&self, label: &str) -> Option<String> {
        lock_unpoisoned(&self.windows)
            .by_label
            .get(label)
            .and_then(|m| m.session_id.clone())
    }
}

pub async fn run_watcher_pump(
    host: Arc<SessionHost>,
    app: AppHandle<Wry>,
    mut rx: mpsc::UnboundedReceiver<WatchSinkEvent>,
) {
    while let Some(ev) = rx.recv().await {
        match ev {
            WatchSinkEvent::TreeEvent {
                window_id,
                root_key,
                watch_token,
                event_type,
                change,
            } => {
                if let Some(label) = host.label_for_numeric_id(window_id) {
                    if let Some(win) = app.get_webview_window(&label) {
                        emit_to_window(
                            &win,
                            "mt::update-object-tree",
                            json!({
                                "rootKey": root_key,
                                "watchToken": watch_token,
                                "type": event_type,
                                "change": change,
                            }),
                        );
                    }
                }
            }
            WatchSinkEvent::TreeBatch {
                window_id,
                root_key,
                watch_token,
                entries,
            } => {
                if let Some(label) = host.label_for_numeric_id(window_id) {
                    if let Some(win) = app.get_webview_window(&label) {
                        emit_to_window(
                            &win,
                            "mt::update-object-tree-batch",
                            json!({
                                "rootKey": root_key,
                                "rootId": root_key,
                                "watchToken": watch_token,
                                "events": entries,
                            }),
                        );
                    }
                }
            }
            WatchSinkEvent::FileEvent {
                window_id,
                event_type,
                pathname,
                raw,
            } => {
                if let Some(label) = host.label_for_numeric_id(window_id) {
                    host.observe_file(&app, &label, &event_type, &pathname, raw.as_ref());
                    if let Some(win) = app.get_webview_window(&label) {
                        let data_payload = raw.as_ref().map(MarkdownFileDataPayload::from);
                        emit_to_window(
                            &win,
                            "mt::update-file",
                            json!({
                                "type": event_type,
                                "change": {
                                    "pathname": pathname,
                                    "data": data_payload,
                                }
                            }),
                        );
                    }
                }
            }
            WatchSinkEvent::RootStatus {
                window_id,
                root_key,
                watch_token,
                status,
                error,
            } => {
                if let Some(label) = host.label_for_numeric_id(window_id) {
                    let snap = {
                        let mut reg = lock_unpoisoned(&host.windows);
                        reg.by_label.get_mut(&label).and_then(|meta| {
                            meta.project_roots
                                .set_status(&root_key, &watch_token, &status, error)
                        })
                    };
                    if let Some(s) = snap {
                        if let Some(win) = app.get_webview_window(&label) {
                            emit_to_window(&win, "mt::project-roots-changed", s);
                        }
                    }
                }
            }
            WatchSinkEvent::Notification {
                window_id,
                title,
                kind,
                message,
            } => {
                if let Some(label) = host.label_for_numeric_id(window_id) {
                    if let Some(win) = app.get_webview_window(&label) {
                        emit_to_window(
                            &win,
                            "mt::show-notification",
                            json!({
                                "title": title,
                                "type": kind,
                                "message": message,
                            }),
                        );
                    }
                }
            }
        }
    }
}

pub async fn search_files_in_dir(pathname: &str, src: &str) -> Vec<DirOrImageEntry> {
    if src.is_empty() {
        return Vec::new();
    }
    let full_path = if Path::new(src).is_absolute() {
        PathBuf::from(src)
    } else {
        Path::new(pathname)
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join(src)
    };
    let (dir, search_key) = if src.ends_with('/') || src.ends_with('\\') {
        (clean_path_string(&full_path), String::new())
    } else {
        let dir = full_path
            .parent()
            .map(clean_path_string)
            .unwrap_or_default();
        let key = full_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        (dir, key)
    };
    if dir.is_empty() {
        return Vec::new();
    }
    tokio::task::spawn_blocking(move || search_files_and_dir(&dir, &search_key))
        .await
        .ok()
        .and_then(|r| r.ok())
        .unwrap_or_default()
}

pub fn create_github_issue_url(title: Option<&str>, msg: Option<&str>) -> String {
    let base = format!("{}/issues/new", GITHUB_REPO_URL);
    let Ok(mut url) = url::Url::parse(&base) else {
        return format!("{}/issues", GITHUB_REPO_URL);
    };
    let sys_info = format!(
        "### Environment\n- MarkText: v{}\n- OS: {} ({})\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let body = match msg.filter(|s| !s.is_empty()) {
        Some(m) => format!("{}\n\n{}", m, sys_info),
        None => sys_info,
    };
    {
        let mut pairs = url.query_pairs_mut();
        if let Some(t) = title.filter(|s| !s.is_empty()) {
            pairs.append_pair("title", t);
        }
        pairs.append_pair("body", &body);
    }
    url.to_string()
}

pub fn create_and_open_github_issue(
    title: Option<&str>,
    msg: Option<&str>,
) -> Result<(), String> {
    let url = create_github_issue_url(title, msg);
    open_external(&url)
}

pub async fn show_error_with_copy_dialog(
    app: &AppHandle<Wry>,
    parent: Option<&WebviewWindow<Wry>>,
    title: &str,
    detail: &str,
) {
    if std::env::var_os("MARKTEXT_EXIT_ON_ERROR").is_some() {
        log::error!("{}", t("error.terminatedDueToError"));
        app.exit(1);
        return;
    }
    if std::env::var_os("MARKTEXT_ERROR_INTERACTION").is_some() {
        return;
    }
    let ok_btn = t("common.ok");
    let copy_btn = t("error.copyError");
    let (tx, rx) = oneshot::channel();
    let mut builder = app
        .dialog()
        .message(format!("{}\n\n{}", title, detail))
        .title(title)
        .kind(MessageDialogKind::Error)
        .buttons(MessageDialogButtons::OkCancelCustom(
            ok_btn.clone(),
            copy_btn.clone(),
        ));
    if let Some(win) = parent {
        builder = builder.parent(win);
    }
    builder.show_with_result(move |res| {
        let _ = tx.send(res);
    });
    if let Ok(res) = rx.await {
        if matches!(res, MessageDialogResult::Cancel)
            || matches!(res, MessageDialogResult::Custom(ref s) if s == &copy_btn)
        {
            let _ = clipboard::write_text(&format!("{}\n{}", title, detail));
        }
    }
}

pub fn report_fatal_startup_error(
    app: &AppHandle<Wry>,
    message: &str,
    is_schema_violation: bool,
) {
    let hint = if is_schema_violation {
        t("error.configSchemaViolation")
    } else {
        String::new()
    };
    log::error!(
        "{}: {}",
        t_with("error.initializationFailed", &[("hint", hint.as_str())]),
        message
    );
    if std::env::var_os("MARKTEXT_EXIT_ON_ERROR").is_some() {
        log::error!("{}", t("error.terminatedDueToError"));
        app.exit(1);
        return;
    }
    if std::env::var_os("MARKTEXT_ERROR_INTERACTION").is_none() {
        let title = t("error.startupError");
        let err_title = t("error.unexpectedMainProcess");
        let _ = app
            .dialog()
            .message(format!("{}\n\n{}{}", err_title, hint, message))
            .title(title)
            .kind(MessageDialogKind::Error)
            .blocking_show();
    }
}

#[allow(clippy::too_many_arguments)]
fn build_window_query(
    numeric_id: u64,
    window_type: &str,
    env: &AppEnvironment,
    code_font_family: &str,
    code_font_size: i64,
    hide_scrollbar: bool,
    theme: &str,
    title_bar_style: &str,
) -> String {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    ser.append_pair("udp", &env.paths.user_data_path);
    ser.append_pair("debug", if env.debug { "1" } else { "0" });
    ser.append_pair("wid", &numeric_id.to_string());
    ser.append_pair("type", window_type);
    ser.append_pair("cff", code_font_family);
    ser.append_pair("cfs", &code_font_size.to_string());
    ser.append_pair("hsb", if hide_scrollbar { "1" } else { "0" });
    ser.append_pair("theme", theme);
    ser.append_pair("tbs", title_bar_style);
    ser.finish()
}

fn configure_webview_platform(win: &WebviewWindow<Wry>) {
    #[cfg(windows)]
    {
        let _ = win.with_webview(|webview| {
            use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
            use windows::core::Interface;
            if let Ok(core) = unsafe { webview.controller().CoreWebView2() } {
                if let Ok(settings) = unsafe { core.Settings() } {
                    if let Ok(s3) = settings.cast::<ICoreWebView2Settings3>() {
                        let _ = unsafe { s3.SetAreBrowserAcceleratorKeysEnabled(false) };
                    }
                }
            }
        });
    }
    #[cfg(not(windows))]
    {
        let _ = win;
    }
}

fn parse_hex_color(hex_str: &str) -> Option<tauri::window::Color> {
    let s = hex_str.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(tauri::window::Color(r, g, b, 255))
}

fn bring_window_to_front(win: &WebviewWindow<Wry>) {
    if win.is_minimized().unwrap_or(false) {
        let _ = win.unminimize();
    }
    if !win.is_visible().unwrap_or(false) {
        let _ = win.show();
    }
    let _ = win.set_focus();
}

fn monitor_to_display_area(idx: usize, m: &Monitor) -> DisplayArea {
    let scale = m.scale_factor().max(0.5);
    let area = m.work_area();
    DisplayArea {
        id: m
            .name()
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("display-{}", idx)),
        work_area: Bounds {
            x: (area.position.x as f64 / scale).round() as i32,
            y: (area.position.y as f64 / scale).round() as i32,
            width: (area.size.width as f64 / scale).round() as i32,
            height: (area.size.height as f64 / scale).round() as i32,
        },
    }
}

fn monitor_areas_for_window(win: &WebviewWindow<Wry>) -> (Vec<DisplayArea>, String) {
    let monitors = win.available_monitors().unwrap_or_default();
    let areas: Vec<DisplayArea> = monitors
        .iter()
        .enumerate()
        .map(|(idx, m)| monitor_to_display_area(idx, m))
        .collect();
    let primary = win
        .primary_monitor()
        .ok()
        .flatten()
        .and_then(|m| m.name().map(|s| s.to_string()))
        .or_else(|| areas.first().map(|a| a.id.clone()))
        .unwrap_or_else(|| "display-0".to_string());
    (areas, primary)
}

fn capture_geometry(
    win: &WebviewWindow<Wry>,
    prev: Option<&WindowGeometryState>,
) -> WindowGeometryState {
    let maximized = win.is_maximized().unwrap_or(false);
    let scale = win.scale_factor().unwrap_or(1.0).max(0.5);
    let display_id = win
        .current_monitor()
        .ok()
        .flatten()
        .and_then(|m| m.name().map(|s| s.to_string()))
        .or_else(|| prev.and_then(|p| p.display_id.clone()));

    let normal_bounds = if maximized {
        prev.map(|p| p.normal_bounds.clone()).unwrap_or(Bounds {
            x: 0,
            y: 0,
            width: 1200,
            height: 800,
        })
    } else {
        let pos = win
            .outer_position()
            .map(|p| {
                (
                    (p.x as f64 / scale).round() as i32,
                    (p.y as f64 / scale).round() as i32,
                )
            })
            .unwrap_or((0, 0));
        let size = win
            .inner_size()
            .map(|s| {
                (
                    (s.width as f64 / scale).round() as i32,
                    (s.height as f64 / scale).round() as i32,
                )
            })
            .unwrap_or((1200, 800));
        Bounds {
            x: pos.0,
            y: pos.1,
            width: size.0.max(550),
            height: size.1.max(350),
        }
    };

    WindowGeometryState {
        normal_bounds,
        maximized,
        display_id,
    }
}

fn disk_baseline(pathname: &str) -> DiskBaseline {
    match (fs::read(pathname), fs::metadata(pathname)) {
        (Ok(bytes), Ok(meta)) => DiskBaseline::Present {
            exists: true,
            size_bytes: bytes.len() as u64,
            mtime_ms: system_time_ms(meta.modified()),
            raw_sha256: content_sha256_bytes(&bytes),
        },
        _ => DiskBaseline::Missing { exists: false },
    }
}

struct PreparedMove {
    source: String,
    destination: String,
    is_dir: bool,
}

fn prepare_sidebar_move(
    root: &str,
    source: &str,
    target_directory: &str,
) -> Result<PreparedMove, String> {
    if !Path::new(root).is_absolute()
        || !Path::new(source).is_absolute()
        || !Path::new(target_directory).is_absolute()
    {
        return Err(sidebar_move_reason_message("invalidTarget"));
    }
    let real_root = fs::canonicalize(root).map_err(|_| sidebar_move_reason_message("missing"))?;
    let real_src = fs::canonicalize(source).map_err(|_| sidebar_move_reason_message("missing"))?;
    let real_target =
        fs::canonicalize(target_directory).map_err(|_| sidebar_move_reason_message("missing"))?;
    let src_sym = fs::symlink_metadata(source).map_err(|_| sidebar_move_reason_message("missing"))?;
    let tgt_sym = fs::symlink_metadata(target_directory)
        .map_err(|_| sidebar_move_reason_message("missing"))?;

    let target_is_root = is_same_path(root, target_directory);
    if src_sym.file_type().is_symlink() || (tgt_sym.file_type().is_symlink() && !target_is_root) {
        return Err(sidebar_move_reason_message("invalidTarget"));
    }

    let real_root_s = clean_path_string(&real_root);
    let real_src_s = clean_path_string(&real_src);
    let real_target_s = clean_path_string(&real_target);

    if !contains_path(&real_root_s, &real_src_s) || !contains_path(&real_root_s, &real_target_s) {
        return Err(sidebar_move_reason_message("invalidTarget"));
    }
    if is_same_path(&real_root_s, &real_src_s) || (!real_src.is_dir() && !real_src.is_file()) {
        return Err(sidebar_move_reason_message("invalidTarget"));
    }
    let src_parent = real_src
        .parent()
        .map(clean_path_string)
        .unwrap_or_default();
    if !real_target.is_dir()
        || contains_path(&real_src_s, &real_target_s)
        || is_same_path(&src_parent, &real_target_s)
    {
        return Err(sidebar_move_reason_message("invalidTarget"));
    }

    let file_name = Path::new(source)
        .file_name()
        .ok_or_else(|| sidebar_move_reason_message("invalidTarget"))?;
    let dest = real_target.join(file_name);
    if fs::symlink_metadata(&dest).is_ok() {
        return Err(sidebar_move_reason_message("conflict"));
    }

    Ok(PreparedMove {
        source: real_src_s,
        destination: clean_path_string(&dest),
        is_dir: real_src.is_dir(),
    })
}

fn relocate_resource_path(candidate: &str, old_base: &str, new_base: &str) -> Option<String> {
    relocate_path(candidate, old_base, new_base)
}

fn assert_export_destination(source: Option<&str>, destination: &str) -> Result<(), String> {
    let Some(src) = source.filter(|s| !s.is_empty()) else {
        return Ok(());
    };
    if is_same_path(src, destination) {
        return Err(t("readingMode.exportSource"));
    }
    if let Ok(true) = same_file::is_same_file(src, destination) {
        return Err(t("readingMode.exportSource"));
    }
    Ok(())
}

fn empty_dir_fs(path: &str) -> Result<(), String> {
    let p = Path::new(path);
    if !p.exists() {
        return fs::create_dir_all(p).map_err(|e| e.to_string());
    }
    for entry in fs::read_dir(p).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let child = entry.path();
        if child.is_dir() {
            fs::remove_dir_all(&child).map_err(|e| e.to_string())?;
        } else {
            fs::remove_file(&child).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

async fn show_pick_folder_async(
    app: &AppHandle<Wry>,
    parent: Option<&WebviewWindow<Wry>>,
    title: Option<&str>,
) -> Option<String> {
    let (tx, rx) = oneshot::channel();
    let mut builder = app.dialog().file().set_can_create_directories(true);
    if let Some(p) = parent {
        builder = builder.set_parent(p);
    }
    if let Some(t) = title {
        builder = builder.set_title(t);
    }
    builder.pick_folder(move |fp| {
        let _ = tx.send(fp);
    });
    rx.await
        .ok()
        .flatten()
        .and_then(|fp| fp.into_path().ok())
        .map(|p| clean_path_string(&p))
}

async fn show_pick_image_async(
    app: &AppHandle<Wry>,
    parent: Option<&WebviewWindow<Wry>>,
) -> Option<String> {
    let (tx, rx) = oneshot::channel();
    let mut builder = app.dialog().file().add_filter("Images", IMAGE_EXTENSIONS);
    if let Some(p) = parent {
        builder = builder.set_parent(p);
    }
    builder.pick_file(move |fp| {
        let _ = tx.send(fp);
    });
    rx.await
        .ok()
        .flatten()
        .and_then(|fp| fp.into_path().ok())
        .map(|p| clean_path_string(&p))
}

async fn show_save_dialog_async(
    app: &AppHandle<Wry>,
    parent: Option<&WebviewWindow<Wry>>,
    title: Option<&str>,
    default_path: Option<&Path>,
    filters: &[DialogFilterInput],
) -> Option<String> {
    let (tx, rx) = oneshot::channel();
    let mut builder = app.dialog().file();
    if let Some(p) = parent {
        builder = builder.set_parent(p);
    }
    if let Some(t) = title {
        builder = builder.set_title(t);
    }
    if let Some(dp) = default_path {
        if dp.is_dir() {
            builder = builder.set_directory(dp);
        } else {
            if let Some(dir) = dp.parent().filter(|d| !d.as_os_str().is_empty()) {
                builder = builder.set_directory(dir);
            }
            if let Some(name) = dp.file_name().and_then(|n| n.to_str()) {
                builder = builder.set_file_name(name);
            }
        }
    }
    for f in filters {
        let exts: Vec<&str> = f.extensions.iter().map(|s| s.as_str()).collect();
        builder = builder.add_filter(&f.name, &exts);
    }
    builder.save_file(move |fp| {
        let _ = tx.send(fp);
    });
    rx.await
        .ok()
        .flatten()
        .and_then(|fp| fp.into_path().ok())
        .map(|p| clean_path_string(&p))
}

async fn show_confirm_dialog_async(
    app: &AppHandle<Wry>,
    parent: Option<&WebviewWindow<Wry>>,
    message: &str,
    ok_label: &str,
    cancel_label: &str,
    kind: MessageDialogKind,
) -> bool {
    let (tx, rx) = oneshot::channel();
    let ok_c = ok_label.to_string();
    let mut builder = app
        .dialog()
        .message(message)
        .kind(kind)
        .buttons(MessageDialogButtons::OkCancelCustom(
            ok_label.to_string(),
            cancel_label.to_string(),
        ));
    if let Some(p) = parent {
        builder = builder.parent(p);
    }
    builder.show_with_result(move |res| {
        let _ = tx.send(res);
    });
    match rx.await {
        Ok(MessageDialogResult::Ok | MessageDialogResult::Yes) => true,
        Ok(MessageDialogResult::Custom(s)) => s == ok_c,
        _ => false,
    }
}

fn map_frontend_selection_to_menu(state: &Value) -> SelectionFormatState {
    let aff_obj = state.get("affiliation").and_then(|v| v.as_object());
    let alert_type = state
        .get("alertType")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let is_table = state
        .get("isTable")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let is_code_fences = state
        .get("isCodeFences")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let mapped_type = if !alert_type.is_empty() {
        "alert"
    } else if is_table {
        "table"
    } else if is_code_fences
        && aff_obj.is_some_and(|m| m.keys().any(|k| k.ends_with("code")))
    {
        "code-fence"
    } else if let Some(obj) = aff_obj {
        if obj.get("h1").and_then(|v| v.as_bool()) == Some(true) {
            "atx-heading1"
        } else if obj.get("h2").and_then(|v| v.as_bool()) == Some(true) {
            "atx-heading2"
        } else if obj.get("h3").and_then(|v| v.as_bool()) == Some(true) {
            "atx-heading3"
        } else if obj.get("h4").and_then(|v| v.as_bool()) == Some(true) {
            "atx-heading4"
        } else if obj.get("h5").and_then(|v| v.as_bool()) == Some(true) {
            "atx-heading5"
        } else if obj.get("h6").and_then(|v| v.as_bool()) == Some(true) {
            "atx-heading6"
        } else if obj.get("multiplemath").and_then(|v| v.as_bool()) == Some(true) {
            "math-block"
        } else if obj.get("html").and_then(|v| v.as_bool()) == Some(true) {
            "html-block"
        } else if obj.get("frontmatter").and_then(|v| v.as_bool()) == Some(true) {
            "frontmatter"
        } else if obj.get("blockquote").and_then(|v| v.as_bool()) == Some(true) {
            "block-quote"
        } else if obj.get("task").and_then(|v| v.as_bool()) == Some(true) {
            "task-list"
        } else if obj.get("ol").and_then(|v| v.as_bool()) == Some(true) {
            "order-list"
        } else if obj.get("ul").and_then(|v| v.as_bool()) == Some(true) {
            "bullet-list"
        } else if obj.get("hr").and_then(|v| v.as_bool()) == Some(true) {
            "thematic-break"
        } else if obj.get("p").and_then(|v| v.as_bool()) == Some(true) {
            "p"
        } else {
            ""
        }
    } else {
        ""
    };

    SelectionFormatState {
        formats: None,
        selection: Value::Null,
        affiliation: json!({ "type": mapped_type }),
    }
}

fn parse_keybindings_arg(val: Option<&Value>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let Some(v) = val else {
        return out;
    };
    if let Some(obj) = v.as_object() {
        for (k, val) in obj {
            if let Some(s) = val.as_str() {
                out.insert(k.clone(), s.to_string());
            }
        }
    } else if let Some(arr) = v.as_array() {
        for entry in arr {
            if let Some(pair) = entry.as_array() {
                if pair.len() >= 2 {
                    if let (Some(k), Some(val)) = (pair[0].as_str(), pair[1].as_str()) {
                        out.insert(k.to_string(), val.to_string());
                    }
                }
            }
        }
    }
    out
}

fn parse_file_open_options(val: Option<&Value>) -> FileOpenOptions {
    let Some(obj) = val.and_then(|v| v.as_object()) else {
        return FileOpenOptions::default();
    };
    FileOpenOptions {
        read_only: obj.get("readOnly").and_then(|v| v.as_bool()),
        selected: obj.get("selected").and_then(|v| v.as_bool()),
        anchor: obj
            .get("anchor")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string()),
        cursor: obj.get("cursor").filter(|v| !v.is_null()).cloned(),
        preview: obj.get("preview").and_then(|v| v.as_bool()),
        request_id: obj.get("requestId").and_then(|v| v.as_u64()),
        allow_missing: obj
            .get("allowMissing")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    }
}

fn arg_str(args: &[Value], idx: usize) -> String {
    args.get(idx)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string()
}

fn arg_opt_str(args: &[Value], idx: usize) -> Option<String> {
    args.get(idx)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn arg_bool(args: &[Value], idx: usize, default: bool) -> bool {
    args.get(idx).and_then(|v| v.as_bool()).unwrap_or(default)
}

fn arg_u64(args: &[Value], idx: usize) -> Option<u64> {
    args.get(idx).and_then(|v| v.as_u64())
}

fn arg_bytes(args: &[Value], idx: usize) -> Result<Vec<u8>, String> {
    arg_data_bytes(args.get(idx))
}

fn arg_data_bytes(val: Option<&Value>) -> Result<Vec<u8>, String> {
    let Some(v) = val else {
        return Ok(Vec::new());
    };
    if let Some(s) = v.as_str() {
        return Ok(s.as_bytes().to_vec());
    }
    if let Some(arr) = v.as_array() {
        return Ok(arr
            .iter()
            .filter_map(|n| n.as_u64().map(|b| b as u8))
            .collect());
    }
    if let Some(arr) = v.get("data").and_then(|d| d.as_array()) {
        return Ok(arr
            .iter()
            .filter_map(|n| n.as_u64().map(|b| b as u8))
            .collect());
    }
    if let Some(b64) = v.get("base64").and_then(|s| s.as_str()) {
        return base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| e.to_string());
    }
    Err("Invalid binary/text data payload".to_string())
}

fn format_log_args(args: &[Value]) -> String {
    args.iter()
        .map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn emit_paragraph(win: &WebviewWindow<Wry>, action_type: &str) {
    emit_to_window(win, "mt::editor-paragraph-action", json!({ "type": action_type }));
}

fn emit_format(win: &WebviewWindow<Wry>, action_type: &str) {
    emit_to_window(win, "mt::editor-format-action", json!({ "type": action_type }));
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn has_scheme_prefix(s: &str) -> bool {
    let Some((scheme, _)) = s.split_once("://") else {
        return false;
    };
    !scheme.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric())
}

// Keep unused-check clean for helper if needed by external modules
#[allow(dead_code)]
fn _keep_menu_type_in_scope(_: Option<Menu<Wry>>, _: Option<String>) {
    let _ = file_location_key("");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_file_open_options_extracts_cursor() {
        let input = json!({
            "selected": true,
            "cursor": { "line": 42, "ch": 7 }
        });
        let parsed = parse_file_open_options(Some(&input));
        assert_eq!(parsed.selected, Some(true));
        assert_eq!(parsed.cursor, Some(json!({ "line": 42, "ch": 7 })));
    }

    #[test]
    fn relocate_resource_path_handles_nested_and_windows_casing() {
        let nested = relocate_resource_path("/tmp/a/b/c.md", "/tmp/a", "/tmp/x")
            .map(|p| p.replace('\\', "/"));
        assert_eq!(nested.as_deref(), Some("/tmp/x/b/c.md"));
        let win = crate::filesystem::relocate_path_inner(
            r"C:\Users\Docs\Sub\note.md",
            "c:/users/docs",
            r"D:\Archive",
            true,
        );
        assert!(win.is_some());
        let relocated = win.unwrap().replace('/', "\\");
        assert!(relocated.ends_with(r"D:\Archive\Sub\note.md"));
    }
}
