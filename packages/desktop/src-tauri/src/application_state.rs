use crate::app_state_types::*;
use crate::filesystem::{clean_path_string, content_sha256_bytes, content_sha256_str, resolve_absolute_path};
use crate::markdown::{DiskBaseline, SaveFormatState};
use crate::preferences::atomic_write_string;
use chrono::Utc;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

pub const LIMIT_RECENT_WORKSPACES: usize = 50;
pub const LIMIT_FILES_PER_RECENT_WORKSPACE: usize = 100;
pub const LIMIT_COLLAPSED_PATHS_PER_ROOT: usize = 2000;
pub const LIMIT_COLLAPSED_OUTLINE_KEYS: usize = 2000;

pub fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub fn create_state_id() -> String {
    Uuid::new_v4().to_string()
}

pub fn valid_identity(val: &str) -> bool {
    Uuid::parse_str(val).is_ok()
}

fn resolve_canonical_path(pathname: &Path) -> String {
    let mut suffix: Vec<std::ffi::OsString> = Vec::new();
    let mut current = pathname.to_path_buf();
    loop {
        if let Ok(real) = fs::canonicalize(&current) {
            let mut out = real;
            for part in suffix {
                out.push(part);
            }
            return clean_path_string(&out);
        }
        let Some(parent) = current.parent().map(|p| p.to_path_buf()) else {
            return clean_path_string(pathname);
        };
        if parent == current {
            return clean_path_string(pathname);
        }
        if let Some(name) = current.file_name() {
            suffix.insert(0, name.to_os_string());
        }
        current = parent;
    }
}

pub fn create_file_location(pathname: &str) -> Result<FileLocation, String> {
    if pathname.is_empty() {
        return Err("Resource path must not be empty".to_string());
    }
    let abs = resolve_absolute_path(pathname);
    let abs_str = clean_path_string(&abs);
    let canonical = resolve_canonical_path(&abs);
    let key = content_sha256_str(&canonical);
    Ok(FileLocation {
        path: abs_str,
        canonical_path: canonical,
        key,
    })
}

pub fn create_workspace_descriptor(pathnames: &[String]) -> Option<WorkspaceDescriptor> {
    let mut seen = HashSet::new();
    let mut roots = Vec::new();
    for p in pathnames {
        let Ok(loc) = create_file_location(p) else {
            continue;
        };
        if seen.insert(loc.key.clone()) {
            roots.push(WorkspaceRootEntry {
                id: loc.key.clone(),
                location: loc,
            });
        }
    }
    if roots.is_empty() {
        return None;
    }
    let mut ids: Vec<String> = roots.iter().map(|r| r.id.clone()).collect();
    ids.sort();
    let serialized = serde_json::to_string(&ids).ok()?;
    Some(WorkspaceDescriptor {
        id: content_sha256_str(&serialized),
        roots,
    })
}

pub fn create_default_layout(prefs: &Map<String, Value>) -> WindowLayoutState {
    let toc_position = prefs
        .get("tocPosition")
        .and_then(|v| v.as_str())
        .filter(|s| *s == "left" || *s == "right")
        .unwrap_or("left")
        .to_string();
    let source_code = prefs
        .get("sourceCodeModeEnabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    WindowLayoutState {
        sidebar: SidebarLayout {
            visible: false,
            active_view: "files".to_string(),
            preferred_width_px: 280.0,
            opened_files: OpenedFilesLayout {
                expanded: true,
                preferred_height_px: 240.0,
            },
        },
        outline: OutlineLayout {
            visible: false,
            position: toc_position,
            preferred_width_px: 240.0,
        },
        tab_bar: TabBarLayout { visible: false },
        modes: ModesLayout {
            source_code,
            focus: false,
            typewriter: false,
        },
    }
}

pub fn create_empty_application_state(session_id: String, now: i64) -> ApplicationState {
    ApplicationState {
        schema_version: 1,
        revision: 0,
        updated_at_ms: now,
        session: SessionState {
            id: session_id,
            lifecycle: "running".to_string(),
            windows: Vec::new(),
            active_window_id: None,
            last_window: None,
        },
        last_active_workspace_id: None,
        recent_workspaces: Vec::new(),
        recent_empty_window_layout: None,
    }
}

// ── Window geometry helpers ────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct DisplayArea {
    pub id: String,
    pub work_area: Bounds,
}

fn rect_overlap(a: &Bounds, b: &Bounds) -> i64 {
    let x1 = a.x.max(b.x) as i64;
    let y1 = a.y.max(b.y) as i64;
    let x2 = (a.x + a.width).min(b.x + b.width) as i64;
    let y2 = (a.y + a.height).min(b.y + b.height) as i64;
    (x2 - x1).max(0) * (y2 - y1).max(0)
}

pub fn select_display<'a>(
    bounds: &Bounds,
    displays: &'a [DisplayArea],
    preferred: Option<&str>,
    primary: &str,
) -> Option<&'a DisplayArea> {
    if displays.is_empty() {
        return None;
    }
    if let Some(pref) = preferred {
        if let Some(found) = displays.iter().find(|d| d.id == pref) {
            return Some(found);
        }
    }
    let best = displays
        .iter()
        .max_by_key(|d| rect_overlap(bounds, &d.work_area));
    if let Some(d) = best {
        if rect_overlap(bounds, &d.work_area) > 0 {
            return Some(d);
        }
    }
    displays
        .iter()
        .find(|d| d.id == primary)
        .or_else(|| displays.first())
}

pub fn fit_window_geometry(
    state: &WindowGeometryState,
    displays: &[DisplayArea],
    primary: &str,
) -> WindowGeometryState {
    let Some(display) = select_display(&state.normal_bounds, displays, state.display_id.as_deref(), primary) else {
        return state.clone();
    };
    let area = &display.work_area;
    let width = state.normal_bounds.width.max(550).min(area.width.max(550));
    let height = state.normal_bounds.height.max(350).min(area.height.max(350));
    let x = state
        .normal_bounds
        .x
        .max(area.x)
        .min((area.x + area.width - width).max(area.x));
    let y = state
        .normal_bounds
        .y
        .max(area.y)
        .min((area.y + area.height - height).max(area.y));
    WindowGeometryState {
        normal_bounds: Bounds { x, y, width, height },
        maximized: state.maximized,
        display_id: Some(display.id.clone()),
    }
}

// ── Session & Workspace Recents ────────────────────────────────────────────

pub fn get_active_session_window<'a>(
    windows: &'a [WindowSnapshot],
    preferred: Option<&str>,
) -> Option<&'a WindowSnapshot> {
    if let Some(pref) = preferred {
        if let Some(win) = windows.iter().find(|w| w.id == pref) {
            return Some(win);
        }
    }
    windows.iter().max_by_key(|w| w.last_activated_at_ms)
}

pub fn activate_session_window(mut session: SessionState, id: &str, now: i64) -> SessionState {
    if !session.windows.iter().any(|w| w.id == id) {
        return session;
    }
    session.active_window_id = Some(id.to_string());
    for w in &mut session.windows {
        if w.id == id {
            w.last_activated_at_ms = now;
        }
    }
    session
}

pub fn close_session_window(mut session: SessionState, id: &str) -> SessionState {
    let Some(pos) = session.windows.iter().position(|w| w.id == id) else {
        return session;
    };
    let closing = session.windows.remove(pos);
    session.active_window_id = get_active_session_window(&session.windows, session.active_window_id.as_deref())
        .map(|w| w.id.clone());
    session.last_window = if session.windows.is_empty() {
        Some(closing)
    } else {
        None
    };
    session
}

pub fn finish_session(mut session: SessionState) -> SessionState {
    session.lifecycle = "closed".to_string();
    session
}

fn sanitize_collapsed_paths(paths: &[String], max_paths: usize) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for p in paths {
        let is_abs = p.starts_with('/')
            || p.starts_with('\\')
            || (p.len() >= 3 && p.as_bytes()[1] == b':' && (p.as_bytes()[2] == b'/' || p.as_bytes()[2] == b'\\'));
        if is_abs || p.split(['/', '\\']).any(|seg| seg == "..") {
            continue;
        }
        if seen.insert(p.clone()) {
            out.push(p.clone());
            if out.len() >= max_paths {
                break;
            }
        }
    }
    out
}

pub fn remember_window_context(
    mut state: ApplicationState,
    snapshot: &WindowSnapshot,
    saved_documents: &HashMap<String, DocumentSnapshot>,
) -> ApplicationState {
    let is_active = state.session.active_window_id.as_deref() == Some(snapshot.id.as_str());
    let Some(workspace) = &snapshot.workspace else {
        if is_active {
            state.recent_empty_window_layout = Some(EmptyWindowLayoutEntry {
                updated_at_ms: snapshot.updated_at_ms,
                layout: snapshot.layout.clone(),
            });
        }
        return state;
    };
    if workspace.roots.is_empty() {
        if is_active {
            state.recent_empty_window_layout = Some(EmptyWindowLayoutEntry {
                updated_at_ms: snapshot.updated_at_ms,
                layout: snapshot.layout.clone(),
            });
        }
        return state;
    }

    let existing = state
        .recent_workspaces
        .iter()
        .find(|w| w.workspace.id == workspace.id)
        .cloned();
    if let Some(ex) = &existing {
        if !is_active && ex.source_window_id != snapshot.id {
            return state;
        }
        if ex.source_window_id == snapshot.id && ex.updated_at_ms > snapshot.updated_at_ms {
            return state;
        }
    }

    let mut seen_keys = HashSet::new();
    let mut files: Vec<WorkspaceFileState> = Vec::new();
    for doc in &snapshot.documents {
        let DocumentResource::File { location, pending_creation } = &doc.resource else {
            continue;
        };
        if *pending_creation || !seen_keys.insert(location.key.clone()) {
            continue;
        }
        let saved_format = match &doc.content {
            DocumentContentState::Disk { baseline } if baseline.exists() => Some(doc.save_format.clone()),
            _ => {
                if let Some(saved) = saved_documents.get(&doc.id) {
                    if let DocumentResource::File {
                        location: s_loc,
                        pending_creation: false,
                    } = &saved.resource
                    {
                        if s_loc.key == location.key
                            && matches!(&saved.content, DocumentContentState::Disk { baseline } if baseline.exists())
                        {
                            Some(saved.save_format.clone())
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    existing
                        .as_ref()
                        .and_then(|ex| ex.files.iter().find(|f| f.location.key == location.key))
                        .map(|f| f.save_format.clone())
                }
            }
        };
        let Some(sf) = saved_format else {
            continue;
        };
        files.push(WorkspaceFileState {
            location: location.clone(),
            read_only: doc.read_only,
            save_format: sf,
            view: doc.view.clone(),
        });
    }

    if files.len() > LIMIT_FILES_PER_RECENT_WORKSPACE {
        let active_key = snapshot.documents.iter().find_map(|d| {
            if Some(d.id.as_str()) == snapshot.active_document_id.as_deref() {
                if let DocumentResource::File { location, .. } = &d.resource {
                    return Some(location.key.as_str());
                }
            }
            None
        });
        let active_idx = active_key.and_then(|ak| files.iter().position(|f| f.location.key == ak));
        let mut trimmed: Vec<WorkspaceFileState> = files
            .iter()
            .take(LIMIT_FILES_PER_RECENT_WORKSPACE - 1)
            .cloned()
            .collect();
        if let Some(idx) = active_idx {
            if idx >= LIMIT_FILES_PER_RECENT_WORKSPACE {
                trimmed.push(files[idx].clone());
            } else if files.len() >= LIMIT_FILES_PER_RECENT_WORKSPACE {
                trimmed.push(files[LIMIT_FILES_PER_RECENT_WORKSPACE - 1].clone());
            }
        } else if files.len() >= LIMIT_FILES_PER_RECENT_WORKSPACE {
            trimmed.push(files[LIMIT_FILES_PER_RECENT_WORKSPACE - 1].clone());
        }
        files = trimmed;
    }

    let active_key = snapshot.documents.iter().find_map(|d| {
        if Some(d.id.as_str()) == snapshot.active_document_id.as_deref() {
            if let DocumentResource::File { location, .. } = &d.resource {
                return Some(location.key.clone());
            }
        }
        None
    });
    let active_file_key = active_key
        .filter(|ak| files.iter().any(|f| f.location.key == *ak))
        .or_else(|| files.first().map(|f| f.location.key.clone()));

    let root_ids: HashSet<String> = workspace.roots.iter().map(|r| r.id.clone()).collect();
    let project_view = ProjectViewState {
        roots: snapshot
            .project_view
            .roots
            .iter()
            .filter(|r| root_ids.contains(&r.root_id))
            .map(|r| RootViewState {
                root_id: r.root_id.clone(),
                collapsed_paths: sanitize_collapsed_paths(
                    &r.collapsed_paths,
                    LIMIT_COLLAPSED_PATHS_PER_ROOT,
                ),
            })
            .collect(),
    };

    let entry = WorkspaceRecentState {
        workspace: workspace.clone(),
        updated_at_ms: snapshot.updated_at_ms,
        source_window_id: snapshot.id.clone(),
        layout: snapshot.layout.clone(),
        project_view,
        files,
        active_file_key,
    };

    let mut recents = if is_active {
        let mut next = vec![entry.clone()];
        next.extend(
            state
                .recent_workspaces
                .into_iter()
                .filter(|item| item.workspace.id != entry.workspace.id),
        );
        next
    } else if existing.is_some() {
        state
            .recent_workspaces
            .into_iter()
            .map(|item| {
                if item.workspace.id == entry.workspace.id {
                    entry.clone()
                } else {
                    item
                }
            })
            .collect()
    } else {
        let mut next = state.recent_workspaces;
        next.push(entry.clone());
        next
    };

    recents.truncate(LIMIT_RECENT_WORKSPACES);
    let preferred = if is_active {
        Some(entry.workspace.id.clone())
    } else {
        state.last_active_workspace_id.clone()
    };
    state.last_active_workspace_id = preferred
        .filter(|p| recents.iter().any(|r| r.workspace.id == *p))
        .or_else(|| recents.first().map(|r| r.workspace.id.clone()));
    state.recent_workspaces = recents;
    state
}

// ── Startup Planning ───────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum ExplicitTarget {
    File { pathname: String, read_only: bool },
    Folder { workspace: WorkspaceDescriptor },
}

#[derive(Debug, Clone)]
pub enum StartupWindowPlan {
    Explicit {
        targets: Vec<ExplicitTarget>,
    },
    Empty {
        layout: WindowLayoutState,
    },
    Restore {
        snapshot: WindowSnapshot,
        restore_geometry: bool,
    },
    Workspace {
        workspace: WorkspaceDescriptor,
        files: Vec<WorkspaceFileState>,
        active_file_key: Option<String>,
        project_view: ProjectViewState,
        layout: WindowLayoutState,
    },
}

pub fn build_workspace_plan(
    workspace: &WorkspaceDescriptor,
    state: &ApplicationState,
    prefs: &Map<String, Value>,
) -> StartupWindowPlan {
    let recent = state
        .recent_workspaces
        .iter()
        .find(|w| w.workspace.id == workspace.id);
    let restore_editors = prefs
        .get("restoreEditors")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let restore_view = prefs
        .get("restoreViewState")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let restore_layout = prefs
        .get("restoreLayoutState")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);

    let mut files = if restore_editors {
        recent.map(|r| r.files.clone()).unwrap_or_default()
    } else {
        Vec::new()
    };
    if !restore_view {
        for f in &mut files {
            f.view = None;
        }
    }
    let active_file_key = recent
        .and_then(|r| r.active_file_key.clone())
        .filter(|ak| files.iter().any(|f| f.location.key == *ak))
        .or_else(|| files.first().map(|f| f.location.key.clone()));
    StartupWindowPlan::Workspace {
        workspace: workspace.clone(),
        files,
        active_file_key,
        layout: if restore_layout {
            recent
                .map(|r| r.layout.clone())
                .unwrap_or_else(|| create_default_layout(prefs))
        } else {
            create_default_layout(prefs)
        },
        project_view: if restore_layout {
            recent
                .map(|r| r.project_view.clone())
                .unwrap_or_default()
        } else {
            ProjectViewState::default()
        },
    }
}

fn merge_recovery(window: &WindowSnapshot, records: &[RecoveryRecord]) -> WindowSnapshot {
    let mut snapshot = window.clone();
    let mut docs: HashMap<String, DocumentSnapshot> = snapshot
        .documents
        .iter()
        .map(|d| (d.id.clone(), d.clone()))
        .collect();
    let mut order: Vec<String> = snapshot.documents.iter().map(|d| d.id.clone()).collect();

    for rec in records {
        if rec.owner_window_id() != window.id {
            continue;
        }
        let doc_id = rec.document_id().to_string();
        let existing = docs.get(&doc_id).cloned();
        if matches!(rec, RecoveryRecord::Saved { .. }) && existing.is_none() {
            continue;
        }
        if let Some(ex) = &existing {
            if let DocumentContentState::Recovery { content_revision } = ex.content {
                if content_revision > rec.content_revision() {
                    continue;
                }
            }
        }
        match rec {
            RecoveryRecord::Discarded { .. } => {
                docs.remove(&doc_id);
                order.retain(|id| id != &doc_id);
            }
            RecoveryRecord::Saved { document, .. } => {
                if !docs.contains_key(&doc_id) {
                    order.push(doc_id.clone());
                }
                docs.insert(doc_id, document.clone());
            }
            RecoveryRecord::Dirty {
                document,
                content_revision,
                updated_at_ms,
                ..
            } => {
                let mut recovered = document.clone();
                if let Some(ex) = &existing {
                    if let DocumentContentState::Recovery {
                        content_revision: ex_rev,
                    } = ex.content
                    {
                        if ex_rev == *content_revision && *updated_at_ms <= window.updated_at_ms {
                            recovered.view = ex.view.clone();
                            recovered.read_only = ex.read_only;
                        }
                    }
                }
                if !docs.contains_key(&doc_id) {
                    order.push(doc_id.clone());
                }
                docs.insert(doc_id, recovered);
            }
        }
    }

    snapshot.documents = order.into_iter().filter_map(|id| docs.remove(&id)).collect();
    if !snapshot
        .documents
        .iter()
        .any(|d| Some(d.id.as_str()) == snapshot.active_document_id.as_deref())
    {
        snapshot.active_document_id = snapshot.documents.first().map(|d| d.id.clone());
    }
    snapshot
}

pub fn build_startup_plan(
    state: &ApplicationState,
    prefs: &Map<String, Value>,
    explicit: Option<(&[ExplicitTarget], bool)>,
    configured_workspace: Option<&WorkspaceDescriptor>,
    recovery_records: &HashMap<String, Vec<RecoveryRecord>>,
) -> Vec<StartupWindowPlan> {
    let restore_layout = prefs
        .get("restoreLayoutState")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let restore_editors = prefs
        .get("restoreEditors")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let restore_view = prefs
        .get("restoreViewState")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let open_in_new_win = prefs
        .get("openFilesInNewWindow")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let startup_action = prefs
        .get("startUpAction")
        .and_then(|v| v.as_str())
        .unwrap_or("restoreAll");

    let empty_plan = || {
        let layout = if restore_layout {
            state
                .recent_empty_window_layout
                .as_ref()
                .map(|r| r.layout.clone())
                .unwrap_or_else(|| create_default_layout(prefs))
        } else {
            create_default_layout(prefs)
        };
        StartupWindowPlan::Empty { layout }
    };

    if let Some((targets, force_new_window)) = explicit {
        if targets.is_empty() {
            return vec![empty_plan()];
        }
        if open_in_new_win && !force_new_window {
            return targets
                .iter()
                .map(|t| StartupWindowPlan::Explicit {
                    targets: vec![t.clone()],
                })
                .collect();
        }
        return vec![StartupWindowPlan::Explicit {
            targets: targets.to_vec(),
        }];
    }

    if startup_action == "blank" {
        return vec![empty_plan()];
    }
    if startup_action == "folder" {
        return vec![configured_workspace
            .map(|ws| build_workspace_plan(ws, state, prefs))
            .unwrap_or_else(empty_plan)];
    }
    if startup_action == "openLastFolder" {
        let recent = state
            .last_active_workspace_id
            .as_deref()
            .and_then(|id| state.recent_workspaces.iter().find(|w| w.workspace.id == id))
            .or_else(|| state.recent_workspaces.first());
        return vec![recent
            .map(|r| build_workspace_plan(&r.workspace, state, prefs))
            .unwrap_or_else(empty_plan)];
    }

    let mut windows: Vec<WindowSnapshot> = if !state.session.windows.is_empty() {
        state.session.windows.clone()
    } else if let Some(last) = &state.session.last_window {
        vec![last.clone()]
    } else {
        Vec::new()
    };

    if startup_action == "restoreLastWindow" {
        windows = get_active_session_window(&windows, state.session.active_window_id.as_deref())
            .cloned()
            .into_iter()
            .collect();
    }

    let mut plans = Vec::new();
    for win in &windows {
        let recs = recovery_records
            .get(&win.id)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        let mut snap = merge_recovery(win, recs);
        if !restore_editors {
            snap.documents
                .retain(|d| matches!(d.content, DocumentContentState::Recovery { .. }));
        }
        if snap.workspace.is_none() && snap.documents.is_empty() {
            continue;
        }
        if !restore_view {
            for d in &mut snap.documents {
                d.view = None;
            }
        }
        if !restore_layout {
            snap.layout = create_default_layout(prefs);
            snap.project_view = ProjectViewState::default();
        }
        if !snap
            .documents
            .iter()
            .any(|d| Some(d.id.as_str()) == snap.active_document_id.as_deref())
        {
            snap.active_document_id = snap.documents.first().map(|d| d.id.clone());
        }
        plans.push(StartupWindowPlan::Restore {
            snapshot: snap,
            restore_geometry: restore_layout,
        });
    }

    if plans.is_empty() {
        vec![empty_plan()]
    } else {
        plans
    }
}

pub fn unsaved_documents(snapshot: &WindowSnapshot) -> Vec<DocumentSnapshot> {
    snapshot
        .documents
        .iter()
        .filter(|d| matches!(d.content, DocumentContentState::Recovery { .. }))
        .cloned()
        .collect()
}

// ── File-backed Metadata & Recovery Storage ────────────────────────────────

pub struct ApplicationStateStore {
    pathname: PathBuf,
}

impl ApplicationStateStore {
    pub fn new(user_data_path: &str) -> Self {
        Self {
            pathname: Path::new(user_data_path)
                .join("state")
                .join("application-state.json"),
        }
    }

    pub fn load(&self) -> (ApplicationState, bool) {
        let fallback = create_empty_application_state(create_state_id(), now_ms());
        match fs::read_to_string(&self.pathname) {
            Ok(text) => match serde_json::from_str::<ApplicationState>(&text) {
                Ok(state) if state.schema_version == 1 => (state, true),
                _ => (fallback, false),
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => (fallback, true),
            Err(_) => (fallback, false),
        }
    }

    pub fn write(&self, state: &ApplicationState) -> Result<(), String> {
        let json = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
        atomic_write_string(&self.pathname, &json).map_err(|e| e.to_string())
    }
}

pub struct RecoveryStore {
    user_data_path: String,
}

impl RecoveryStore {
    pub fn new(user_data_path: &str) -> Self {
        Self {
            user_data_path: user_data_path.to_string(),
        }
    }

    fn pathname(&self, window_id: &str, document_id: &str) -> Result<PathBuf, String> {
        if !valid_identity(window_id) || !valid_identity(document_id) {
            return Err("Invalid recovery identity".to_string());
        }
        Ok(Path::new(&self.user_data_path)
            .join("recovery")
            .join(window_id)
            .join(format!("{document_id}.json")))
    }

    pub fn read_window(&self, window_id: &str) -> Vec<RecoveryRecord> {
        if !valid_identity(window_id) {
            return Vec::new();
        }
        let dir = Path::new(&self.user_data_path)
            .join("recovery")
            .join(window_id);
        let Ok(entries) = fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut names: Vec<PathBuf> = entries
            .filter_map(|e| e.ok().map(|entry| entry.path()))
            .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
            .collect();
        names.sort();
        let mut out = Vec::new();
        for p in names {
            let Ok(text) = fs::read_to_string(&p) else {
                continue;
            };
            let Ok(rec) = serde_json::from_str::<RecoveryRecord>(&text) else {
                continue;
            };
            if rec.owner_window_id() == window_id {
                out.push(rec);
            }
        }
        out
    }

    pub fn write(&self, record: &RecoveryRecord) -> Result<(), String> {
        let p = self.pathname(record.owner_window_id(), record.document_id())?;
        let json = serde_json::to_string_pretty(record).map_err(|e| e.to_string())?;
        atomic_write_string(&p, &json).map_err(|e| e.to_string())
    }

    pub fn remove(&self, window_id: &str, document_id: &str) -> Result<(), String> {
        let p = self.pathname(window_id, document_id)?;
        if p.exists() {
            let _ = fs::remove_file(&p);
        }
        if let Some(parent) = p.parent() {
            let _ = fs::remove_dir(parent);
        }
        Ok(())
    }
}

// ── Document Registry & CheckpointService ──────────────────────────────────

#[derive(Debug, Clone)]
pub struct RegisteredDocumentContent {
    pub document_id: String,
    pub markdown: String,
    pub content_revision: Option<i64>,
    pub baseline: Option<DiskBaseline>,
    pub saved: Option<(DocumentSnapshot, String)>,
}

#[derive(Debug, Clone)]
struct SavedDocument {
    snapshot: DocumentSnapshot,
    text_hash: String,
}

#[derive(Debug, Clone)]
struct DocumentEntry {
    owner_window_id: String,
    snapshot: DocumentSnapshot,
    markdown: String,
    revision: i64,
    saved: Option<SavedDocument>,
    empty_format: SaveFormatState,
    baseline: Option<DiskBaseline>,
    pending: Option<String>,
    closed: bool,
}

#[derive(Default)]
pub struct DocumentRegistry {
    entries: HashMap<String, DocumentEntry>,
}

impl DocumentRegistry {
    pub fn register(
        &mut self,
        owner_window_id: &str,
        snapshot: DocumentSnapshot,
        markdown: String,
        opts: &RegisteredDocumentContent,
    ) -> Result<(), String> {
        if !valid_identity(owner_window_id) || self.entries.contains_key(&snapshot.id) {
            return Err("Invalid document registration".to_string());
        }
        let revision = opts.content_revision.unwrap_or_else(|| match &snapshot.content {
            DocumentContentState::Recovery { content_revision } => *content_revision,
            _ => 0,
        });
        let saved = match &snapshot.content {
            DocumentContentState::Disk { .. } => Some(SavedDocument {
                snapshot: snapshot.clone(),
                text_hash: content_sha256_bytes(markdown.as_bytes()),
            }),
            _ => opts.saved.as_ref().map(|(s, md)| SavedDocument {
                snapshot: s.clone(),
                text_hash: content_sha256_bytes(md.as_bytes()),
            }),
        };
        let baseline = match &snapshot.content {
            DocumentContentState::Disk { baseline } => Some(baseline.clone()),
            _ => opts.baseline.clone().or_else(|| {
                if let DocumentResource::File {
                    pending_creation: true,
                    ..
                } = &snapshot.resource
                {
                    Some(DiskBaseline::Missing { exists: false })
                } else {
                    None
                }
            }),
        };
        let pending = if matches!(snapshot.content, DocumentContentState::Recovery { .. }) {
            Some("dirty".to_string())
        } else {
            None
        };
        let empty_format = snapshot.save_format.clone();
        self.entries.insert(
            snapshot.id.clone(),
            DocumentEntry {
                owner_window_id: owner_window_id.to_string(),
                snapshot,
                markdown,
                revision,
                saved,
                empty_format,
                baseline,
                pending,
                closed: false,
            },
        );
        Ok(())
    }

    pub fn get(&self, id: &str) -> Result<DocumentSnapshot, String> {
        self.entries
            .get(id)
            .filter(|e| !e.closed)
            .map(|e| e.snapshot.clone())
            .ok_or_else(|| "Unknown document".to_string())
    }

    pub fn text(&self, id: &str) -> Result<String, String> {
        self.entries
            .get(id)
            .filter(|e| !e.closed)
            .map(|e| e.markdown.clone())
            .ok_or_else(|| "Unknown document".to_string())
    }

    pub fn revision(&self, id: &str) -> Result<i64, String> {
        self.entries
            .get(id)
            .filter(|e| !e.closed)
            .map(|e| e.revision)
            .ok_or_else(|| "Unknown document".to_string())
    }

    pub fn baseline(&self, id: &str) -> Option<DiskBaseline> {
        self.entries
            .get(id)
            .filter(|e| !e.closed)
            .and_then(|e| e.baseline.clone())
    }

    pub fn owned_documents(&self, window_id: &str) -> Vec<DocumentSnapshot> {
        self.entries
            .values()
            .filter(|e| e.owner_window_id == window_id && !e.closed)
            .map(|e| e.snapshot.clone())
            .collect()
    }

    pub fn saved_documents(&self) -> HashMap<String, DocumentSnapshot> {
        self.entries
            .iter()
            .filter(|(_, e)| !e.closed && e.saved.is_some())
            .map(|(id, e)| (id.clone(), e.saved.as_ref().unwrap().snapshot.clone()))
            .collect()
    }

    pub fn has_pending_records(&self) -> bool {
        self.entries.values().any(|e| e.pending.is_some())
    }

    pub fn validate_checkpoint_item(
        &self,
        owner_window_id: &str,
        metadata: &RendererDocumentCheckpoint,
        update: Option<&DirtyContentUpdate>,
    ) -> Result<(), String> {
        let current = self
            .entries
            .get(&metadata.id)
            .filter(|e| !e.closed && e.owner_window_id == owner_window_id)
            .ok_or_else(|| "Invalid document owner".to_string())?;

        let revision = update.map(|u| u.content_revision).unwrap_or(current.revision);
        let markdown = update
            .map(|u| u.markdown.as_str())
            .unwrap_or(current.markdown.as_str());
        if revision < current.revision {
            return Err("Invalid content revision".to_string());
        }

        let changed =
            markdown != current.markdown || metadata.save_format != current.snapshot.save_format;
        if changed && revision == current.revision {
            return Err("Content changed without a new revision".to_string());
        }

        let matches_saved = current.saved.as_ref().is_some_and(|s| {
            content_sha256_bytes(markdown.as_bytes()) == s.text_hash
                && metadata.save_format == s.snapshot.save_format
        });
        let is_untitled_or_pending = matches!(
            &current.snapshot.resource,
            DocumentResource::Untitled
                | DocumentResource::File {
                    pending_creation: true,
                    ..
                }
        );
        let matches_empty = current.saved.is_none()
            && is_untitled_or_pending
            && markdown.is_empty()
            && metadata.save_format == current.empty_format;

        if !matches!(metadata.content, DocumentContentState::Recovery { .. })
            && !matches_saved
            && !matches_empty
        {
            return Err("Clean content does not match saved content".to_string());
        }
        Ok(())
    }

    pub fn apply_checkpoint_item(
        &mut self,
        owner_window_id: &str,
        metadata: &RendererDocumentCheckpoint,
        update: Option<&DirtyContentUpdate>,
    ) -> Result<DocumentSnapshot, String> {
        let current = self
            .entries
            .get_mut(&metadata.id)
            .filter(|e| !e.closed && e.owner_window_id == owner_window_id)
            .ok_or_else(|| "Invalid document owner".to_string())?;

        let revision = update.map(|u| u.content_revision).unwrap_or(current.revision);
        let markdown = update
            .map(|u| u.markdown.clone())
            .unwrap_or_else(|| current.markdown.clone());
        if revision < current.revision {
            return Err("Invalid content revision".to_string());
        }

        let changed =
            markdown != current.markdown || metadata.save_format != current.snapshot.save_format;
        if changed && revision == current.revision {
            return Err("Content changed without a new revision".to_string());
        }

        let matches_saved = current.saved.as_ref().is_some_and(|s| {
            content_sha256_bytes(markdown.as_bytes()) == s.text_hash
                && metadata.save_format == s.snapshot.save_format
        });
        let is_untitled_or_pending = matches!(
            &current.snapshot.resource,
            DocumentResource::Untitled
                | DocumentResource::File {
                    pending_creation: true,
                    ..
                }
        );
        let matches_empty = current.saved.is_none()
            && is_untitled_or_pending
            && markdown.is_empty()
            && metadata.save_format == current.empty_format;

        if !matches!(metadata.content, DocumentContentState::Recovery { .. })
            && !matches_saved
            && !matches_empty
        {
            return Err("Clean content does not match saved content".to_string());
        }

        let prev_content_was_recovery =
            matches!(current.snapshot.content, DocumentContentState::Recovery { .. });
        let mut next_snap = current.snapshot.clone();
        next_snap.read_only = metadata.read_only;
        next_snap.save_format = metadata.save_format.clone();
        next_snap.view = metadata.view.clone();

        if matches_saved {
            if let Some(s) = &current.saved {
                next_snap.content = s.snapshot.content.clone();
                if let DocumentContentState::Disk { baseline } = &s.snapshot.content {
                    next_snap.resource = s.snapshot.resource.clone();
                    current.baseline = Some(baseline.clone());
                }
            }
        } else if matches_empty {
            next_snap.content = DocumentContentState::Empty;
        } else {
            next_snap.content = DocumentContentState::Recovery {
                content_revision: revision,
            };
        }

        let mut baseline_changed = false;
        if let Some(s) = &current.saved {
            if let DocumentContentState::Disk { baseline } = &s.snapshot.content {
                if metadata.accepted_disk_sha256.as_deref() == baseline.raw_sha256() {
                    if current.baseline.as_ref().and_then(|b| b.raw_sha256())
                        != baseline.raw_sha256()
                    {
                        baseline_changed = true;
                    }
                    current.baseline = Some(baseline.clone());
                }
            }
        }

        if matches!(next_snap.content, DocumentContentState::Recovery { .. })
            && (changed
                || baseline_changed
                || revision != current.revision
                || !prev_content_was_recovery)
        {
            current.pending = Some("dirty".to_string());
        } else if !matches!(next_snap.content, DocumentContentState::Recovery { .. })
            && (current.pending.is_some() || prev_content_was_recovery)
        {
            current.pending = Some(match next_snap.content {
                DocumentContentState::Disk { .. } => "saved".to_string(),
                _ => "discarded".to_string(),
            });
        }

        current.snapshot = next_snap.clone();
        current.markdown = markdown;
        current.revision = revision;
        Ok(next_snap)
    }

    pub fn mark_saved(
        &mut self,
        id: &str,
        saved_revision: i64,
        saved_snapshot: DocumentSnapshot,
        saved_markdown: &str,
    ) -> Result<(), String> {
        let current = self
            .entries
            .get_mut(id)
            .filter(|e| !e.closed)
            .ok_or_else(|| "Unknown document".to_string())?;
        if saved_revision < 0 || saved_revision > current.revision {
            return Err("Invalid saved document revision".to_string());
        }
        let saved_baseline = match &saved_snapshot.content {
            DocumentContentState::Disk { baseline } => baseline.clone(),
            _ => return Err("Saved snapshot missing disk baseline".to_string()),
        };
        let text_hash = content_sha256_bytes(saved_markdown.as_bytes());
        current.saved = Some(SavedDocument {
            snapshot: saved_snapshot.clone(),
            text_hash: text_hash.clone(),
        });
        current.baseline = Some(saved_baseline);
        let clean = content_sha256_bytes(current.markdown.as_bytes()) == text_hash
            && current.snapshot.save_format == saved_snapshot.save_format;
        current.snapshot.title = saved_snapshot.title;
        current.snapshot.resource = saved_snapshot.resource;
        current.snapshot.content = if clean {
            saved_snapshot.content
        } else {
            DocumentContentState::Recovery {
                content_revision: current.revision,
            }
        };
        current.pending = Some(if clean { "saved" } else { "dirty" }.to_string());
        Ok(())
    }

    pub fn relocate(
        &mut self,
        id: &str,
        location: FileLocation,
        title: String,
    ) -> Result<(), String> {
        let entry = self
            .entries
            .get_mut(id)
            .filter(|e| !e.closed)
            .ok_or_else(|| "Unknown document".to_string())?;
        let DocumentResource::File {
            pending_creation, ..
        } = entry.snapshot.resource
        else {
            return Err("Cannot relocate an untitled document".to_string());
        };
        let new_res = DocumentResource::File {
            location,
            pending_creation,
        };
        entry.snapshot.resource = new_res.clone();
        entry.snapshot.title = title.clone();
        if let Some(saved) = &mut entry.saved {
            saved.snapshot.resource = new_res;
            saved.snapshot.title = title;
        }
        entry.pending = Some(
            match entry.snapshot.content {
                DocumentContentState::Recovery { .. } => "dirty",
                DocumentContentState::Disk { .. } => "saved",
                DocumentContentState::Empty => "discarded",
            }
            .to_string(),
        );
        Ok(())
    }

    pub fn observe_disk(
        &mut self,
        id: &str,
        snapshot: Option<DocumentSnapshot>,
        markdown: &str,
    ) -> Result<(), String> {
        let entry = self
            .entries
            .get_mut(id)
            .filter(|e| !e.closed)
            .ok_or_else(|| "Unknown document".to_string())?;
        match snapshot {
            None => {
                entry.saved = None;
                entry.snapshot.content = DocumentContentState::Recovery {
                    content_revision: entry.revision,
                };
                entry.pending = Some("dirty".to_string());
            }
            Some(saved_snap) => {
                let text_hash = content_sha256_bytes(markdown.as_bytes());
                let saved_format = saved_snap.save_format.clone();
                let saved_content = saved_snap.content.clone();
                let saved_res = saved_snap.resource.clone();
                entry.saved = Some(SavedDocument {
                    snapshot: saved_snap,
                    text_hash,
                });
                if entry.markdown == markdown && entry.snapshot.save_format == saved_format {
                    entry.snapshot.content = saved_content.clone();
                    entry.snapshot.resource = saved_res;
                    if let DocumentContentState::Disk { baseline } = saved_content {
                        entry.baseline = Some(baseline);
                    }
                    entry.pending = Some("saved".to_string());
                }
            }
        }
        Ok(())
    }

    pub fn prepare_close_record(
        &self,
        id: &str,
        discard: bool,
        now: i64,
    ) -> Result<RecoveryRecord, String> {
        let entry = self
            .entries
            .get(id)
            .filter(|e| !e.closed)
            .ok_or_else(|| "Unknown document".to_string())?;
        if !discard && matches!(entry.snapshot.content, DocumentContentState::Recovery { .. }) {
            return Err("Cannot close unsaved document".to_string());
        }
        Ok(RecoveryRecord::Discarded {
            schema_version: 1,
            owner_window_id: entry.owner_window_id.clone(),
            document_id: id.to_string(),
            content_revision: entry.revision,
            updated_at_ms: now,
        })
    }

    pub fn discard(&mut self, id: &str) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.closed = true;
            entry.markdown.clear();
            entry.pending = Some("discarded".to_string());
        }
    }

    pub fn pending_records(&self, now: i64) -> Vec<RecoveryRecord> {
        let mut out = Vec::new();
        for entry in self.entries.values() {
            match entry.pending.as_deref() {
                Some("discarded") => out.push(RecoveryRecord::Discarded {
                    schema_version: 1,
                    owner_window_id: entry.owner_window_id.clone(),
                    document_id: entry.snapshot.id.clone(),
                    content_revision: entry.revision,
                    updated_at_ms: now,
                }),
                Some("saved") => out.push(RecoveryRecord::Saved {
                    schema_version: 1,
                    owner_window_id: entry.owner_window_id.clone(),
                    document_id: entry.snapshot.id.clone(),
                    content_revision: entry.revision,
                    updated_at_ms: now,
                    document: entry.snapshot.clone(),
                }),
                Some("dirty") => out.push(RecoveryRecord::Dirty {
                    schema_version: 1,
                    owner_window_id: entry.owner_window_id.clone(),
                    document_id: entry.snapshot.id.clone(),
                    content_revision: entry.revision,
                    updated_at_ms: now,
                    document: entry.snapshot.clone(),
                    markdown: entry.markdown.clone(),
                    content_sha256: content_sha256_bytes(entry.markdown.as_bytes()),
                    baseline: entry.baseline.clone(),
                }),
                _ => {}
            }
        }
        out
    }

    pub fn settle(&mut self, rec: &RecoveryRecord) {
        let doc_id = rec.document_id();
        let should_delete = match self.entries.get_mut(doc_id) {
            Some(entry)
                if entry.revision == rec.content_revision()
                    && entry.pending.as_deref() == Some(rec.status_str()) =>
            {
                if entry.closed {
                    true
                } else {
                    entry.pending = None;
                    false
                }
            }
            _ => false,
        };
        if should_delete {
            self.entries.remove(doc_id);
        }
    }

    pub fn release_window(&mut self, window_id: &str) {
        let keys: Vec<String> = self
            .entries
            .iter()
            .filter(|(_, e)| e.owner_window_id == window_id)
            .map(|(k, _)| k.clone())
            .collect();
        for id in keys {
            if let Some(entry) = self.entries.get_mut(&id) {
                if entry.pending.is_none() {
                    self.entries.remove(&id);
                } else {
                    entry.closed = true;
                    entry.markdown.clear();
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
struct RendererContextState {
    token: String,
    sequence: u64,
    digest: Option<String>,
    result: Option<PersistResult>,
    close_transaction_id: Option<String>,
}

pub struct CheckpointService {
    state: ApplicationState,
    metadata: ApplicationStateStore,
    recovery: RecoveryStore,
    pub documents: DocumentRegistry,
    contexts: HashMap<String, RendererContextState>,
    saving_docs: HashSet<String>,
}

impl CheckpointService {
    pub fn new(
        initial: ApplicationState,
        metadata: ApplicationStateStore,
        recovery: RecoveryStore,
    ) -> Self {
        Self {
            state: initial,
            metadata,
            recovery,
            documents: DocumentRegistry::default(),
            contexts: HashMap::new(),
            saving_docs: HashSet::new(),
        }
    }

    pub fn get_state(&self) -> ApplicationState {
        self.state.clone()
    }

    pub fn get_window(&self, id: &str) -> Option<WindowSnapshot> {
        self.state
            .session
            .windows
            .iter()
            .find(|w| w.id == id)
            .cloned()
    }

    pub fn context_matches(&self, window_id: &str, token: &str) -> bool {
        self.get_window(window_id).is_some()
            && self
                .contexts
                .get(window_id)
                .is_some_and(|c| c.token == token)
    }

    pub fn context_token(&self, window_id: &str) -> Option<String> {
        self.contexts.get(window_id).map(|c| c.token.clone())
    }

    pub fn has_pending_records(&self) -> bool {
        self.documents.has_pending_records()
    }

    pub fn has_pending_save(&self, doc_id: &str) -> bool {
        self.saving_docs.contains(doc_id)
    }

    pub fn set_saving(&mut self, doc_id: &str, active: bool) {
        if active {
            self.saving_docs.insert(doc_id.to_string());
        } else {
            self.saving_docs.remove(doc_id);
        }
    }

    pub fn attach_window(
        &mut self,
        snapshot: WindowSnapshot,
        contents: &[RegisteredDocumentContent],
    ) -> Result<RuntimeWindowContext, String> {
        for doc in &snapshot.documents {
            let body = contents
                .iter()
                .find(|c| c.document_id == doc.id)
                .ok_or_else(|| "Missing document content".to_string())?;
            self.documents
                .register(&snapshot.id, doc.clone(), body.markdown.clone(), body)?;
        }
        let wid = snapshot.id.clone();
        if let Some(pos) = self.state.session.windows.iter().position(|w| w.id == wid) {
            self.state.session.windows[pos] = snapshot;
        } else {
            self.state.session.windows.push(snapshot);
        }
        self.state.session.last_window = None;
        if self.state.session.active_window_id.is_none() {
            self.state.session.active_window_id = Some(wid.clone());
        }
        Ok(self.rotate_context(&wid))
    }

    fn rotate_context(&mut self, window_id: &str) -> RuntimeWindowContext {
        let token = create_state_id();
        self.contexts.insert(
            window_id.to_string(),
            RendererContextState {
                token: token.clone(),
                sequence: 0,
                digest: None,
                result: None,
                close_transaction_id: None,
            },
        );
        RuntimeWindowContext {
            context_token: token,
        }
    }

    pub fn initialize_renderer(
        &mut self,
        window_id: &str,
    ) -> Result<(RuntimeWindowContext, WindowSnapshot, Vec<DirtyContentUpdate>), String> {
        let snapshot = self
            .get_window(window_id)
            .ok_or_else(|| "Unknown window".to_string())?;
        if !self.contexts.contains_key(window_id) {
            return Err("Unknown window".to_string());
        }
        let ctx = self.rotate_context(window_id);
        let mut contents = Vec::new();
        for doc in &snapshot.documents {
            contents.push(DirtyContentUpdate {
                document_id: doc.id.clone(),
                content_revision: self.documents.revision(&doc.id)?,
                markdown: self.documents.text(&doc.id)?,
            });
        }
        Ok((ctx, snapshot, contents))
    }

    pub fn begin_close_checkpoint(&mut self, window_id: &str, tx_id: &str) -> Result<(), String> {
        if self.get_window(window_id).is_none() || tx_id.is_empty() {
            return Err("Invalid close transaction".to_string());
        }
        let ctx = self
            .contexts
            .get_mut(window_id)
            .ok_or_else(|| "Invalid close transaction".to_string())?;
        ctx.close_transaction_id = Some(tx_id.to_string());
        Ok(())
    }

    pub fn cancel_close_checkpoint(&mut self, window_id: &str, tx_id: &str) {
        if let Some(ctx) = self.contexts.get_mut(window_id) {
            if ctx.close_transaction_id.as_deref() == Some(tx_id) {
                ctx.close_transaction_id = None;
            }
        }
    }

    pub fn checkpoint(
        &mut self,
        window_id: &str,
        request: &WindowCheckpointRequest,
    ) -> PersistResult {
        let digest = content_sha256_str(
            &serde_json::to_string(request).unwrap_or_default(),
        );
        let Some(ctx) = self.contexts.get(window_id).cloned() else {
            return PersistResult::Failed {
                reason: "stale-context".to_string(),
            };
        };
        let Some(mut snapshot) = self.get_window(window_id) else {
            return PersistResult::Failed {
                reason: "stale-context".to_string(),
            };
        };
        if ctx.token != request.context_token {
            return PersistResult::Failed {
                reason: "stale-context".to_string(),
            };
        }
        if request.sequence < 1 {
            return PersistResult::Failed {
                reason: "invalid-data".to_string(),
            };
        }
        if request.close_transaction_id.is_some()
            && request.close_transaction_id != ctx.close_transaction_id
        {
            return PersistResult::Failed {
                reason: "invalid-data".to_string(),
            };
        }
        if request.sequence < ctx.sequence
            || (request.sequence == ctx.sequence && ctx.digest.as_deref() != Some(digest.as_str()))
        {
            return PersistResult::Failed {
                reason: "stale-sequence".to_string(),
            };
        }
        if request.sequence == ctx.sequence {
            if let Some(res @ PersistResult::Persisted { .. }) = ctx.result {
                return res;
            }
        }

        let owned = self.documents.owned_documents(window_id);
        let req_ids: HashSet<&str> = request.documents.iter().map(|d| d.id.as_str()).collect();
        if req_ids.len() != request.documents.len()
            || req_ids.len() != owned.len()
            || owned.iter().any(|d| !req_ids.contains(d.id.as_str()))
        {
            return PersistResult::Failed {
                reason: "invalid-data".to_string(),
            };
        }
        let body_map: HashMap<&str, &DirtyContentUpdate> = request
            .dirty_contents
            .iter()
            .map(|b| (b.document_id.as_str(), b))
            .collect();
        if let Some(active) = &request.active_document_id {
            if !req_ids.contains(active.as_str()) {
                return PersistResult::Failed {
                    reason: "invalid-data".to_string(),
                };
            }
        }

        // Validate every document before mutating `self.documents` so a failing item leaves state untouched.
        for meta in &request.documents {
            let body = body_map.get(meta.id.as_str()).copied();
            if self
                .documents
                .validate_checkpoint_item(window_id, meta, body)
                .is_err()
            {
                return PersistResult::Failed {
                    reason: "invalid-data".to_string(),
                };
            }
        }

        let mut next_docs = Vec::with_capacity(request.documents.len());
        for meta in &request.documents {
            let body = body_map.get(meta.id.as_str()).copied();
            match self
                .documents
                .apply_checkpoint_item(window_id, meta, body)
            {
                Ok(doc) => next_docs.push(doc),
                Err(_) => {
                    return PersistResult::Failed {
                        reason: "invalid-data".to_string(),
                    };
                }
            }
        }
        snapshot.layout = request.layout.clone();
        snapshot.project_view = request.project_view.clone();
        snapshot.documents = next_docs;
        snapshot.active_document_id = request.active_document_id.clone();
        snapshot.updated_at_ms = now_ms();
        self.replace_window(snapshot);

        if let Some(ctx_mut) = self.contexts.get_mut(window_id) {
            ctx_mut.sequence = request.sequence;
            ctx_mut.digest = Some(digest);
        }
        let result = self.persist_result(window_id);
        if let Some(ctx_mut) = self.contexts.get_mut(window_id) {
            ctx_mut.result = Some(result.clone());
        }
        result
    }

    pub fn flush(&mut self, window_id: &str, token: &str) -> PersistResult {
        if !self.context_matches(window_id, token) {
            return PersistResult::Failed {
                reason: "stale-context".to_string(),
            };
        }
        self.persist_result(window_id)
    }

    fn replace_window(&mut self, snapshot: WindowSnapshot) {
        if let Some(pos) = self
            .state
            .session
            .windows
            .iter()
            .position(|w| w.id == snapshot.id)
        {
            self.state.session.windows[pos] = snapshot;
        }
    }

    fn refresh_documents(&mut self, window_id: &str) -> Result<(), String> {
        let mut snapshot = self
            .get_window(window_id)
            .ok_or_else(|| "Unknown window".to_string())?;
        let mut remaining: HashMap<String, DocumentSnapshot> = self
            .documents
            .owned_documents(window_id)
            .into_iter()
            .map(|d| (d.id.clone(), d))
            .collect();
        let mut next_docs = Vec::new();
        for d in &snapshot.documents {
            if let Some(cur) = remaining.remove(&d.id) {
                next_docs.push(cur);
            }
        }
        next_docs.extend(remaining.into_values());
        if !next_docs
            .iter()
            .any(|d| Some(d.id.as_str()) == snapshot.active_document_id.as_deref())
        {
            snapshot.active_document_id = next_docs.first().map(|d| d.id.clone());
        }
        snapshot.documents = next_docs;
        snapshot.updated_at_ms = now_ms();
        self.replace_window(snapshot);
        Ok(())
    }

    pub fn add_document(
        &mut self,
        window_id: &str,
        document: DocumentSnapshot,
        markdown: String,
    ) -> Result<PersistResult, String> {
        if self.get_window(window_id).is_none() || !self.contexts.contains_key(window_id) {
            return Err("Unknown window".to_string());
        }
        let reg = RegisteredDocumentContent {
            document_id: document.id.clone(),
            markdown: markdown.clone(),
            content_revision: None,
            baseline: None,
            saved: None,
        };
        self.documents.register(window_id, document, markdown, &reg)?;
        self.refresh_documents(window_id)?;
        Ok(self.persist_result(window_id))
    }

    pub fn end_documents(
        &mut self,
        window_id: &str,
        documents: &[DocumentSnapshot],
        discard: bool,
    ) -> PersistResult {
        let mut candidate = self.state.clone();
        let Some(snapshot) = candidate.session.windows.iter().find(|w| w.id == window_id) else {
            return PersistResult::Failed {
                reason: "invalid-data".to_string(),
            };
        };
        for doc in documents {
            if self.saving_docs.contains(&doc.id) {
                return PersistResult::Failed {
                    reason: "stale-sequence".to_string(),
                };
            }
            if !snapshot.documents.iter().any(|d| d.id == doc.id) {
                return PersistResult::Failed {
                    reason: "stale-sequence".to_string(),
                };
            }
        }
        let mut ended = Vec::new();
        let now = now_ms();
        for doc in documents {
            match self.documents.prepare_close_record(&doc.id, discard, now) {
                Ok(rec) => ended.push(rec),
                Err(_) => {
                    return PersistResult::Failed {
                        reason: "storage-unavailable".to_string(),
                    };
                }
            }
        }
        let ids: HashSet<String> = ended.iter().map(|r| r.document_id().to_string()).collect();
        for win in &mut candidate.session.windows {
            if win.id == window_id {
                win.documents.retain(|d| !ids.contains(&d.id));
                if !win
                    .documents
                    .iter()
                    .any(|d| Some(d.id.as_str()) == win.active_document_id.as_deref())
                {
                    win.active_document_id = win.documents.first().map(|d| d.id.clone());
                }
            }
        }
        match self.commit_state_inner(candidate, ended) {
            Ok(_) => self.receipt(window_id),
            Err(_) => PersistResult::Failed {
                reason: "storage-unavailable".to_string(),
            },
        }
    }

    pub fn relocate_document(
        &mut self,
        window_id: &str,
        document_id: &str,
        location: FileLocation,
        title: String,
    ) -> Result<PersistResult, String> {
        if !self
            .get_window(window_id)
            .is_some_and(|w| w.documents.iter().any(|d| d.id == document_id))
            || self.saving_docs.contains(document_id)
        {
            return Err("Document cannot be relocated while saving".to_string());
        }
        self.documents.relocate(document_id, location, title)?;
        self.refresh_documents(window_id)?;
        Ok(self.persist_result(window_id))
    }

    pub fn observe_disk(
        &mut self,
        window_id: &str,
        document_id: &str,
        snapshot: Option<DocumentSnapshot>,
        markdown: &str,
    ) -> PersistResult {
        if !self
            .get_window(window_id)
            .is_some_and(|w| w.documents.iter().any(|d| d.id == document_id))
        {
            return PersistResult::Failed {
                reason: "invalid-data".to_string(),
            };
        }
        if self.documents.observe_disk(document_id, snapshot, markdown).is_err() {
            return PersistResult::Failed {
                reason: "invalid-data".to_string(),
            };
        }
        let _ = self.refresh_documents(window_id);
        self.persist_result(window_id)
    }

    pub fn finish_document_save(
        &mut self,
        window_id: &str,
        document_id: &str,
        saved_revision: i64,
        snapshot: DocumentSnapshot,
        markdown: &str,
    ) -> PersistResult {
        if self
            .documents
            .mark_saved(document_id, saved_revision, snapshot, markdown)
            .is_err()
        {
            return PersistResult::Failed {
                reason: "invalid-data".to_string(),
            };
        }
        let _ = self.refresh_documents(window_id);
        self.persist_result(window_id)
    }

    pub fn commit_state<F>(&mut self, transform: F) -> Result<(), String>
    where
        F: FnOnce(ApplicationState) -> ApplicationState,
    {
        let next = transform(self.state.clone());
        self.commit_state_inner(next, Vec::new())
    }

    pub fn close_windows(
        &mut self,
        snapshots: &[WindowSnapshot],
        window_id: Option<&str>,
    ) -> Result<bool, String> {
        let mut candidate = self.state.clone();
        let current: Vec<WindowSnapshot> = match window_id {
            Some(wid) => candidate
                .session
                .windows
                .iter()
                .filter(|w| w.id == wid)
                .cloned()
                .collect(),
            None => candidate.session.windows.clone(),
        };
        if current.len() != snapshots.len() {
            return Ok(false);
        }
        if let Some(wid) = window_id {
            if snapshots.len() != 1 || snapshots[0].id != wid {
                return Ok(false);
            }
        }
        for win in &current {
            if win
                .documents
                .iter()
                .any(|d| self.saving_docs.contains(&d.id))
            {
                return Ok(false);
            }
        }
        let mut ended = Vec::new();
        let now = now_ms();
        for win in &current {
            for doc in win
                .documents
                .iter()
                .filter(|d| matches!(d.content, DocumentContentState::Recovery { .. }))
            {
                ended.push(self.documents.prepare_close_record(&doc.id, true, now)?);
            }
        }
        let ids: HashSet<String> = ended.iter().map(|r| r.document_id().to_string()).collect();
        for win in &mut candidate.session.windows {
            if current.iter().any(|c| c.id == win.id) {
                win.documents.retain(|d| !ids.contains(&d.id));
                if !win
                    .documents
                    .iter()
                    .any(|d| Some(d.id.as_str()) == win.active_document_id.as_deref())
                {
                    win.active_document_id = win.documents.first().map(|d| d.id.clone());
                }
            }
        }
        candidate.session = match window_id {
            Some(wid) => close_session_window(candidate.session, wid),
            None => finish_session(candidate.session),
        };
        self.commit_state_inner(candidate, ended)?;
        Ok(true)
    }

    fn commit_state_inner(
        &mut self,
        candidate: ApplicationState,
        ended: Vec<RecoveryRecord>,
    ) -> Result<(), String> {
        let prev = self.state.clone();
        let live_ids: HashSet<String> = candidate
            .session
            .windows
            .iter()
            .map(|w| w.id.clone())
            .collect();
        self.persist(&candidate, &ended)?;
        let context_keys: Vec<String> = self.contexts.keys().cloned().collect();
        for id in context_keys {
            if self.state.session.lifecycle == "closed" || !live_ids.contains(&id) {
                self.documents.release_window(&id);
                self.contexts.remove(&id);
            } else {
                let prev_ws = prev
                    .session
                    .windows
                    .iter()
                    .find(|w| w.id == id)
                    .and_then(|w| w.workspace.as_ref());
                let cur_ws = self
                    .state
                    .session
                    .windows
                    .iter()
                    .find(|w| w.id == id)
                    .and_then(|w| w.workspace.as_ref());
                if self.state.session.id != prev.session.id || prev_ws != cur_ws {
                    self.rotate_context(&id);
                }
            }
        }
        Ok(())
    }

    fn persist_result(&mut self, window_id: &str) -> PersistResult {
        let cand = self.state.clone();
        match self.persist(&cand, &[]) {
            Ok(_) => self.receipt(window_id),
            Err(_) => PersistResult::Failed {
                reason: "storage-unavailable".to_string(),
            },
        }
    }

    fn receipt(&self, window_id: &str) -> PersistResult {
        PersistResult::Persisted {
            receipt: PersistReceipt {
                metadata_revision: self.state.revision,
                documents: Some(
                    self.get_window(window_id)
                        .map(|w| w.documents)
                        .unwrap_or_default(),
                ),
            },
        }
    }

    fn persist(
        &mut self,
        candidate: &ApplicationState,
        ended: &[RecoveryRecord],
    ) -> Result<(), String> {
        let now = now_ms();
        let mut by_id: HashMap<String, RecoveryRecord> = self
            .documents
            .pending_records(now)
            .into_iter()
            .map(|r| (r.document_id().to_string(), r))
            .collect();
        for rec in ended {
            by_id.insert(rec.document_id().to_string(), rec.clone());
        }
        let records: Vec<RecoveryRecord> = by_id.into_values().collect();
        for rec in &records {
            self.recovery.write(rec)?;
        }

        let saved_docs = self.documents.saved_documents();
        let mut remembered = candidate.clone();
        for win in &self.state.session.windows {
            if !candidate.session.windows.iter().any(|w| w.id == win.id) {
                remembered = remember_window_context(remembered, win, &saved_docs);
            }
        }
        let mut ordered = candidate.session.windows.clone();
        ordered.sort_by_key(|w| {
            if Some(w.id.as_str()) == candidate.session.active_window_id.as_deref() {
                1
            } else {
                0
            }
        });
        for win in &ordered {
            remembered = remember_window_context(remembered, win, &saved_docs);
        }
        if let Some(last) = &candidate.session.last_window {
            let mut temp = remembered.clone();
            temp.session.active_window_id = Some(last.id.clone());
            temp = remember_window_context(temp, last, &saved_docs);
            remembered.recent_workspaces = temp.recent_workspaces;
            remembered.last_active_workspace_id = temp.last_active_workspace_id;
            remembered.recent_empty_window_layout = temp.recent_empty_window_layout;
        }
        remembered.session = candidate.session.clone();
        remembered.revision = self.state.revision + 1;
        remembered.updated_at_ms = now;

        self.metadata.write(&remembered)?;
        for rec in &records {
            if !matches!(rec, RecoveryRecord::Dirty { .. }) {
                let _ = self
                    .recovery
                    .remove(rec.owner_window_id(), rec.document_id());
            }
        }
        self.state = remembered;
        for rec in ended {
            self.documents.discard(rec.document_id());
        }
        for rec in &records {
            self.documents.settle(rec);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::FileEncoding;

    fn sample_save_format() -> SaveFormatState {
        SaveFormatState {
            encoding: FileEncoding::default(),
            line_ending: "lf".into(),
            adjust_line_ending_on_save: false,
            trim_trailing_newline: 2,
        }
    }

    fn sample_layout() -> WindowLayoutState {
        create_default_layout(&Map::new())
    }

    fn sample_window(id: &str, docs: Vec<DocumentSnapshot>, active_id: Option<&str>) -> WindowSnapshot {
        WindowSnapshot {
            id: id.into(),
            updated_at_ms: 100,
            last_activated_at_ms: 100,
            workspace: None,
            geometry: WindowGeometryState {
                normal_bounds: Bounds {
                    x: 10,
                    y: 20,
                    width: 1000,
                    height: 700,
                },
                maximized: false,
                display_id: None,
            },
            layout: sample_layout(),
            project_view: ProjectViewState::default(),
            documents: docs,
            active_document_id: active_id.map(str::to_string),
        }
    }

    fn sample_untitled_doc(id: &str, content: DocumentContentState) -> DocumentSnapshot {
        DocumentSnapshot {
            id: id.into(),
            title: "Untitled-1".into(),
            resource: DocumentResource::Untitled,
            content,
            read_only: false,
            save_format: sample_save_format(),
            view: None,
        }
    }

    #[test]
    fn workspace_descriptor_is_order_independent_and_deduplicated() {
        let temp = tempfile::tempdir().unwrap();
        let dir_a = temp.path().join("a");
        let dir_b = temp.path().join("b");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();

        let a = dir_a.to_string_lossy().into_owned();
        let b = dir_b.to_string_lossy().into_owned();

        assert!(create_workspace_descriptor(&[]).is_none());
        assert!(create_file_location("").is_err());

        let ws1 = create_workspace_descriptor(&[a.clone(), b.clone(), a.clone()]).unwrap();
        let ws2 = create_workspace_descriptor(&[b, a]).unwrap();
        assert_eq!(ws1.roots.len(), 2);
        assert_eq!(ws1.id, ws2.id);
    }

    #[test]
    fn window_geometry_selects_display_and_clamps_bounds() {
        let displays = vec![
            DisplayArea {
                id: "d1".into(),
                work_area: Bounds {
                    x: 0,
                    y: 0,
                    width: 1280,
                    height: 720,
                },
            },
            DisplayArea {
                id: "d2".into(),
                work_area: Bounds {
                    x: 1280,
                    y: 0,
                    width: 1920,
                    height: 1080,
                },
            },
        ];

        let state = WindowGeometryState {
            normal_bounds: Bounds {
                x: 2800,
                y: -100,
                width: 900,
                height: 200,
            },
            maximized: true,
            display_id: Some("missing".into()),
        };
        let fitted = fit_window_geometry(&state, &displays, "d1");
        assert_eq!(fitted.display_id.as_deref(), Some("d2"));
        assert_eq!(fitted.normal_bounds.width, 900);
        assert_eq!(fitted.normal_bounds.height, 350);
        assert_eq!(fitted.normal_bounds.x, 2300);
        assert_eq!(fitted.normal_bounds.y, 0);
        assert!(fitted.maximized);
    }

    #[test]
    fn session_window_activation_and_closing_maintains_last_window() {
        let w1_id = create_state_id();
        let w2_id = create_state_id();
        let mut session = SessionState {
            id: create_state_id(),
            lifecycle: "running".into(),
            windows: vec![
                sample_window(&w1_id, vec![], None),
                sample_window(&w2_id, vec![], None),
            ],
            active_window_id: Some(w1_id.clone()),
            last_window: None,
        };

        session = activate_session_window(session, &w2_id, 500);
        assert_eq!(session.active_window_id.as_deref(), Some(w2_id.as_str()));

        session = close_session_window(session, &w2_id);
        assert_eq!(session.windows.len(), 1);
        assert_eq!(session.active_window_id.as_deref(), Some(w1_id.as_str()));
        assert!(session.last_window.is_none());

        session = close_session_window(session, &w1_id);
        assert!(session.windows.is_empty());
        assert!(session.active_window_id.is_none());
        assert_eq!(session.last_window.as_ref().map(|w| w.id.as_str()), Some(w1_id.as_str()));
    }

    #[test]
    fn sanitize_collapsed_paths_filters_traversal_and_absolute_paths() {
        let out = sanitize_collapsed_paths(
            &[
                "docs".into(),
                "docs".into(),
                "/etc".into(),
                r"C:\Windows".into(),
                "../secret".into(),
                "a/../b".into(),
                "sub/folder".into(),
            ],
            2,
        );
        assert_eq!(out, vec!["docs".to_string(), "sub/folder".to_string()]);
    }

    #[test]
    fn merge_recovery_and_startup_planning() {
        let win_id = create_state_id();
        let doc1 = create_state_id();
        let doc2 = create_state_id();
        let win = sample_window(
            &win_id,
            vec![
                sample_untitled_doc(&doc1, DocumentContentState::Empty),
                sample_untitled_doc(&doc2, DocumentContentState::Recovery { content_revision: 3 }),
            ],
            Some(&doc1),
        );

        let recs = vec![
            RecoveryRecord::Discarded {
                schema_version: 1,
                owner_window_id: win_id.clone(),
                document_id: doc1.clone(),
                content_revision: 1,
                updated_at_ms: 200,
            },
            RecoveryRecord::Dirty {
                schema_version: 1,
                owner_window_id: win_id.clone(),
                document_id: doc2.clone(),
                content_revision: 2, // Stale compared to window's rev 3; ignored.
                updated_at_ms: 200,
                document: sample_untitled_doc(&doc2, DocumentContentState::Recovery { content_revision: 2 }),
                markdown: "old".into(),
                content_sha256: content_sha256_str("old"),
                baseline: None,
            },
        ];

        let merged = merge_recovery(&win, &recs);
        assert_eq!(merged.documents.len(), 1);
        assert_eq!(merged.documents[0].id, doc2);
        assert_eq!(merged.active_document_id.as_deref(), Some(doc2.as_str()));

        let mut state = create_empty_application_state(create_state_id(), 100);
        state.session.windows.push(win);

        let mut prefs = Map::new();
        prefs.insert("startUpAction".into(), Value::String("blank".into()));
        let blank_plans = build_startup_plan(&state, &prefs, None, None, &HashMap::new());
        assert!(matches!(blank_plans.as_slice(), [StartupWindowPlan::Empty { .. }]));

        prefs.insert("startUpAction".into(), Value::String("restoreAll".into()));
        let mut rec_map = HashMap::new();
        rec_map.insert(win_id.clone(), recs);
        let restored = build_startup_plan(&state, &prefs, None, None, &rec_map);
        assert_eq!(restored.len(), 1);
        match &restored[0] {
            StartupWindowPlan::Restore { snapshot, .. } => {
                assert_eq!(snapshot.documents.len(), 1);
                assert_eq!(snapshot.documents[0].id, doc2);
            }
            _ => panic!("expected Restore plan"),
        }
    }

    #[test]
    fn checkpoint_service_full_lifecycle_persists_saves_and_closes() {
        let temp = tempfile::tempdir().unwrap();
        let udp = temp.path().to_string_lossy().into_owned();
        let meta_store = ApplicationStateStore::new(&udp);
        let rec_store = RecoveryStore::new(&udp);
        let initial = create_empty_application_state(create_state_id(), 100);
        let mut svc = CheckpointService::new(initial, meta_store, rec_store);

        let win_id = create_state_id();
        let doc_id = create_state_id();
        let doc = sample_untitled_doc(&doc_id, DocumentContentState::Empty);
        let win = sample_window(&win_id, vec![doc.clone()], Some(&doc_id));
        let content = RegisteredDocumentContent {
            document_id: doc_id.clone(),
            markdown: String::new(),
            content_revision: None,
            baseline: None,
            saved: None,
        };

        let ctx = svc.attach_window(win, &[content]).unwrap();
        assert!(svc.context_matches(&win_id, &ctx.context_token));

        let (ctx2, _snap, _bodies) = svc.initialize_renderer(&win_id).unwrap();
        assert_ne!(ctx.context_token, ctx2.context_token);

        let req = WindowCheckpointRequest {
            context_token: ctx2.context_token.clone(),
            sequence: 1,
            close_transaction_id: None,
            layout: sample_layout(),
            project_view: ProjectViewState::default(),
            documents: vec![RendererDocumentCheckpoint {
                id: doc_id.clone(),
                accepted_disk_sha256: None,
                content: DocumentContentState::Recovery { content_revision: 1 },
                read_only: false,
                save_format: sample_save_format(),
                view: None,
            }],
            active_document_id: Some(doc_id.clone()),
            dirty_contents: vec![DirtyContentUpdate {
                document_id: doc_id.clone(),
                content_revision: 1,
                markdown: "# Draft".into(),
            }],
            preview_document_id: None,
        };
        assert!(matches!(
            svc.checkpoint(&win_id, &req),
            PersistResult::Persisted { .. }
        ));
        // Idempotent retry with identical sequence & digest succeeds; mutated body with same sequence fails.
        assert!(matches!(
            svc.checkpoint(&win_id, &req),
            PersistResult::Persisted { .. }
        ));
        let mut mutated_req = req.clone();
        mutated_req.dirty_contents[0].markdown = "# Mutated".into();
        assert!(matches!(
            svc.checkpoint(&win_id, &mutated_req),
            PersistResult::Failed { ref reason } if reason == "stale-sequence"
        ));

        let saved_file = temp.path().join("saved.md");
        fs::write(&saved_file, b"# Draft").unwrap();
        let loc = create_file_location(&saved_file.to_string_lossy()).unwrap();
        let saved_snap = DocumentSnapshot {
            id: doc_id.clone(),
            title: "saved.md".into(),
            resource: DocumentResource::File {
                location: loc,
                pending_creation: false,
            },
            content: DocumentContentState::Disk {
                baseline: DiskBaseline::Present {
                    exists: true,
                    size_bytes: 7,
                    mtime_ms: 1.0,
                    raw_sha256: content_sha256_str("# Draft"),
                },
            },
            read_only: false,
            save_format: sample_save_format(),
            view: None,
        };
        assert!(matches!(
            svc.finish_document_save(&win_id, &doc_id, 1, saved_snap, "# Draft"),
            PersistResult::Persisted { .. }
        ));

        let final_win = svc.get_window(&win_id).unwrap();
        assert!(svc.close_windows(&[final_win], Some(&win_id)).unwrap());
        assert_eq!(svc.get_state().revision, 3);

        let (reloaded_state, ok) = ApplicationStateStore::new(&udp).load();
        assert!(ok);
        assert_eq!(reloaded_state.revision, 3);
        assert!(reloaded_state.session.last_window.is_some());
    }
}
