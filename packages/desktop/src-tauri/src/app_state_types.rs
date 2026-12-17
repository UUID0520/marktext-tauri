use crate::markdown::{DiskBaseline, SaveFormatState};
use crate::project_roots::ProjectRootsSnapshot;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FileLocation {
    pub path: String,
    pub canonical_path: String,
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRootEntry {
    pub id: String,
    pub location: FileLocation,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDescriptor {
    pub id: String,
    pub roots: Vec<WorkspaceRootEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WindowGeometryState {
    pub normal_bounds: Bounds,
    pub maximized: bool,
    pub display_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OpenedFilesLayout {
    pub expanded: bool,
    pub preferred_height_px: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SidebarLayout {
    pub visible: bool,
    pub active_view: String,
    pub preferred_width_px: f64,
    pub opened_files: OpenedFilesLayout,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OutlineLayout {
    pub visible: bool,
    pub position: String,
    pub preferred_width_px: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TabBarLayout {
    pub visible: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ModesLayout {
    pub source_code: bool,
    pub focus: bool,
    pub typewriter: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WindowLayoutState {
    pub sidebar: SidebarLayout,
    pub outline: OutlineLayout,
    pub tab_bar: TabBarLayout,
    pub modes: ModesLayout,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RootViewState {
    pub root_id: String,
    pub collapsed_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProjectViewState {
    pub roots: Vec<RootViewState>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DocumentResource {
    Untitled,
    #[serde(rename_all = "camelCase")]
    File {
        location: FileLocation,
        pending_creation: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum DocumentContentState {
    Disk {
        baseline: DiskBaseline,
    },
    Empty,
    #[serde(rename_all = "camelCase")]
    Recovery {
        content_revision: i64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSnapshot {
    pub id: String,
    pub title: String,
    pub resource: DocumentResource,
    pub content: DocumentContentState,
    pub read_only: bool,
    pub save_format: SaveFormatState,
    pub view: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowSnapshot {
    pub id: String,
    pub updated_at_ms: i64,
    pub last_activated_at_ms: i64,
    pub workspace: Option<WorkspaceDescriptor>,
    pub geometry: WindowGeometryState,
    pub layout: WindowLayoutState,
    pub project_view: ProjectViewState,
    pub documents: Vec<DocumentSnapshot>,
    pub active_document_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionState {
    pub id: String,
    pub lifecycle: String,
    pub windows: Vec<WindowSnapshot>,
    pub active_window_id: Option<String>,
    pub last_window: Option<WindowSnapshot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileState {
    pub location: FileLocation,
    pub read_only: bool,
    pub save_format: SaveFormatState,
    pub view: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRecentState {
    pub workspace: WorkspaceDescriptor,
    pub updated_at_ms: i64,
    pub source_window_id: String,
    pub layout: WindowLayoutState,
    pub project_view: ProjectViewState,
    pub files: Vec<WorkspaceFileState>,
    pub active_file_key: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmptyWindowLayoutEntry {
    pub updated_at_ms: i64,
    pub layout: WindowLayoutState,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplicationState {
    pub schema_version: u32,
    pub revision: u64,
    pub updated_at_ms: i64,
    pub session: SessionState,
    pub last_active_workspace_id: Option<String>,
    pub recent_workspaces: Vec<WorkspaceRecentState>,
    pub recent_empty_window_layout: Option<EmptyWindowLayoutEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum RecoveryRecord {
    #[serde(rename_all = "camelCase")]
    Dirty {
        schema_version: u32,
        owner_window_id: String,
        document_id: String,
        content_revision: i64,
        updated_at_ms: i64,
        document: DocumentSnapshot,
        markdown: String,
        content_sha256: String,
        baseline: Option<DiskBaseline>,
    },
    #[serde(rename_all = "camelCase")]
    Saved {
        schema_version: u32,
        owner_window_id: String,
        document_id: String,
        content_revision: i64,
        updated_at_ms: i64,
        document: DocumentSnapshot,
    },
    #[serde(rename_all = "camelCase")]
    Discarded {
        schema_version: u32,
        owner_window_id: String,
        document_id: String,
        content_revision: i64,
        updated_at_ms: i64,
    },
}

impl RecoveryRecord {
    pub fn owner_window_id(&self) -> &str {
        match self {
            RecoveryRecord::Dirty { owner_window_id, .. }
            | RecoveryRecord::Saved { owner_window_id, .. }
            | RecoveryRecord::Discarded { owner_window_id, .. } => owner_window_id,
        }
    }

    pub fn document_id(&self) -> &str {
        match self {
            RecoveryRecord::Dirty { document_id, .. }
            | RecoveryRecord::Saved { document_id, .. }
            | RecoveryRecord::Discarded { document_id, .. } => document_id,
        }
    }

    pub fn content_revision(&self) -> i64 {
        match self {
            RecoveryRecord::Dirty { content_revision, .. }
            | RecoveryRecord::Saved { content_revision, .. }
            | RecoveryRecord::Discarded { content_revision, .. } => *content_revision,
        }
    }

    pub fn status_str(&self) -> &'static str {
        match self {
            RecoveryRecord::Dirty { .. } => "dirty",
            RecoveryRecord::Saved { .. } => "saved",
            RecoveryRecord::Discarded { .. } => "discarded",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeWindowContext {
    pub context_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RendererDocumentCheckpoint {
    pub id: String,
    #[serde(default)]
    pub accepted_disk_sha256: Option<String>,
    pub content: DocumentContentState,
    pub read_only: bool,
    pub save_format: SaveFormatState,
    pub view: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DirtyContentUpdate {
    pub document_id: String,
    pub content_revision: i64,
    pub markdown: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowCheckpointRequest {
    pub context_token: String,
    pub sequence: u64,
    pub close_transaction_id: Option<String>,
    pub layout: WindowLayoutState,
    pub project_view: ProjectViewState,
    pub documents: Vec<RendererDocumentCheckpoint>,
    pub active_document_id: Option<String>,
    pub dirty_contents: Vec<DirtyContentUpdate>,
    #[serde(default)]
    pub preview_document_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistReceipt {
    pub metadata_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub documents: Option<Vec<DocumentSnapshot>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum PersistResult {
    Persisted { receipt: PersistReceipt },
    Failed { reason: String },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentStatusEntry {
    pub document_id: String,
    pub disk_missing: bool,
    pub disk_conflict: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowInitialization {
    pub context: RuntimeWindowContext,
    pub preferences: Map<String, Value>,
    pub snapshot: WindowSnapshot,
    pub document_contents: Vec<DirtyContentUpdate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project_roots: Option<ProjectRootsSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub persistence_available: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub startup_warning: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub document_statuses: Option<Vec<DocumentStatusEntry>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagedDocumentPayload {
    pub document: DocumentSnapshot,
    pub markdown: String,
    pub content_revision: i64,
    pub selected: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_document_ids: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum ManagedSaveResult {
    #[serde(rename_all = "camelCase")]
    Saved {
        document: DocumentSnapshot,
        saved_markdown: String,
        saved_format: SaveFormatState,
        metadata_revision: u64,
    },
    Canceled,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum RegisterUntitledResult {
    Registered { document: DocumentSnapshot },
    Failed { reason: String },
}
