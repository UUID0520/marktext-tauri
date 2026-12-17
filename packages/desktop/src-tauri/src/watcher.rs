use crate::encoding::FileEncoding;
use crate::filesystem::{
    build_exclude_globset, clean_path_string, has_markdown_extension, is_path_excluded,
    is_same_path, normalize_lexical_path, system_time_ms,
};
use crate::lock_unpoisoned;
use crate::markdown::{load_markdown_file, DiskBaseline, MarkdownDocumentRaw};
use crate::preferences::PreferencesStore;
use crate::project_roots::ProjectRoot;
use globset::GlobSet;
use notify::event::{CreateKind, ModifyKind, RemoveKind, RenameMode};
use notify::{
    Config, Event, EventKind, PollWatcher, RecommendedWatcher, RecursiveMode,
    Watcher as NotifyWatcher,
};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use walkdir::WalkDir;

pub const WATCHER_STABILITY_THRESHOLD_MS: u64 = 1000;
pub const WATCHER_STABILITY_POLL_INTERVAL_MS: u64 = 150;
pub const TREE_BATCH_CHUNK_SIZE: usize = 250;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeFileNode {
    pub pathname: String,
    pub name: String,
    pub is_file: bool,
    pub is_directory: bool,
    pub is_markdown: bool,
    pub birth_time: f64,
    pub mtime_ms: f64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeDirNode {
    pub pathname: String,
    pub name: String,
    pub is_collapsed: bool,
    pub is_directory: bool,
    pub is_file: bool,
    pub is_markdown: bool,
    pub folders: Vec<serde_json::Value>,
    pub files: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TreeBatchEntry {
    #[serde(rename = "type")]
    pub event_type: String,
    pub change: serde_json::Value,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkdownFileDataPayload {
    pub markdown: String,
    pub filename: String,
    pub pathname: String,
    pub encoding: FileEncoding,
    pub line_ending: String,
    pub adjust_line_ending_on_save: bool,
    pub trim_trailing_newline: i64,
    pub is_mixed_line_endings: bool,
    #[serde(rename = "rawBaseline")]
    pub raw_baseline: DiskBaseline,
}

impl From<&MarkdownDocumentRaw> for MarkdownFileDataPayload {
    fn from(raw: &MarkdownDocumentRaw) -> Self {
        Self {
            markdown: raw.markdown.clone(),
            filename: raw.filename.clone(),
            pathname: raw.pathname.clone(),
            encoding: raw.encoding.clone(),
            line_ending: raw.line_ending.clone(),
            adjust_line_ending_on_save: raw.adjust_line_ending_on_save,
            trim_trailing_newline: raw.trim_trailing_newline,
            is_mixed_line_endings: raw.is_mixed_line_endings,
            raw_baseline: raw.raw_baseline.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChangeDetailPayload {
    pub pathname: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mtime_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<MarkdownFileDataPayload>,
}

#[derive(Debug, Clone)]
pub enum WatchSinkEvent {
    TreeEvent {
        window_id: u64,
        root_key: String,
        watch_token: String,
        event_type: String,
        change: serde_json::Value,
    },
    TreeBatch {
        window_id: u64,
        root_key: String,
        watch_token: String,
        entries: Vec<TreeBatchEntry>,
    },
    FileEvent {
        window_id: u64,
        event_type: String,
        pathname: String,
        raw: Option<MarkdownDocumentRaw>,
    },
    RootStatus {
        window_id: u64,
        root_key: String,
        watch_token: String,
        status: String,
        error: Option<String>,
    },
    Notification {
        window_id: u64,
        title: String,
        kind: String,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchKind {
    Dir,
    File,
}

#[derive(Clone)]
struct IgnoreEntry {
    window_id: u64,
    pathname: String,
    deadline: Instant,
}

#[allow(dead_code)]
enum WatcherHandle {
    Recommended(RecommendedWatcher),
    Poll(PollWatcher),
}

type NotifyPayload = Result<Event, String>;

struct SharedParentWatcher {
    _handle: WatcherHandle,
    subscribers: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<NotifyPayload>>>>,
}

struct WatchEntry {
    window_id: u64,
    pathname: String,
    kind: WatchKind,
    disposed: Arc<AtomicBool>,
    _handle: Option<WatcherHandle>,
    parent_key: Option<(String, bool)>,
}

pub fn is_unc_path(pathname: &str) -> bool {
    let normalized = pathname.replace('/', "\\");
    normalized.starts_with(r"\\")
}

fn parent_watcher_key(dir: &Path, use_polling: bool) -> (String, bool) {
    let norm = clean_path_string(&normalize_lexical_path(dir));
    let key = if cfg!(windows) {
        norm.to_lowercase()
    } else {
        norm
    };
    (key, use_polling)
}

fn create_watcher_handle<F>(
    target: &Path,
    mode: RecursiveMode,
    use_polling: bool,
    handler: F,
) -> Result<WatcherHandle, String>
where
    F: FnMut(notify::Result<Event>) + Send + 'static,
{
    if use_polling {
        let config = Config::default().with_poll_interval(Duration::from_millis(
            WATCHER_STABILITY_POLL_INTERVAL_MS,
        ));
        PollWatcher::new(handler, config)
            .and_then(|mut w| {
                w.watch(target, mode)?;
                Ok(WatcherHandle::Poll(w))
            })
            .map_err(|e| e.to_string())
    } else {
        RecommendedWatcher::new(handler, Config::default())
            .and_then(|mut w| {
                w.watch(target, mode)?;
                Ok(WatcherHandle::Recommended(w))
            })
            .map_err(|e| e.to_string())
    }
}

pub struct FileWatcherManager {
    preferences: Arc<PreferencesStore>,
    sink: mpsc::UnboundedSender<WatchSinkEvent>,
    entries: Mutex<HashMap<String, WatchEntry>>,
    parent_watchers: Mutex<HashMap<(String, bool), SharedParentWatcher>>,
    ignored_changes: Mutex<Vec<IgnoreEntry>>,
    deletion_barriers: Mutex<Vec<(u64, Vec<String>)>>,
}

impl FileWatcherManager {
    pub fn new(
        preferences: Arc<PreferencesStore>,
        sink: mpsc::UnboundedSender<WatchSinkEvent>,
    ) -> Arc<Self> {
        Arc::new(Self {
            preferences,
            sink,
            entries: Mutex::new(HashMap::new()),
            parent_watchers: Mutex::new(HashMap::new()),
            ignored_changes: Mutex::new(Vec::new()),
            deletion_barriers: Mutex::new(Vec::new()),
        })
    }

    pub fn ignore_changed_event(&self, window_id: u64, pathname: &str, duration_ms: Option<u64>) {
        let dur = Duration::from_millis(
            duration_ms.unwrap_or(WATCHER_STABILITY_THRESHOLD_MS + WATCHER_STABILITY_POLL_INTERVAL_MS * 2),
        );
        let entry = IgnoreEntry {
            window_id,
            pathname: pathname.to_string(),
            deadline: Instant::now() + dur,
        };
        lock_unpoisoned(&self.ignored_changes).push(entry);
    }

    /// Sweeps expired entries and suppresses matching events without consuming
    /// active entries until their deadline passes (atomic saves emit multiple OS events).
    fn should_ignore_file_event(&self, window_id: u64, pathname: &str) -> bool {
        let mut list = lock_unpoisoned(&self.ignored_changes);
        let now = Instant::now();
        list.retain(|entry| entry.deadline > now);
        list.iter()
            .any(|entry| entry.window_id == window_id && is_same_path(&entry.pathname, pathname))
    }

    pub fn push_deletion_barrier(&self, window_id: u64, pathnames: Vec<String>) -> usize {
        let mut guard = lock_unpoisoned(&self.deletion_barriers);
        guard.push((window_id, pathnames));
        guard.len()
    }

    pub fn pop_deletion_barrier(&self, window_id: u64, pathnames: &[String], failed: bool) {
        {
            let mut guard = lock_unpoisoned(&self.deletion_barriers);
            if let Some(pos) = guard
                .iter()
                .rposition(|(wid, paths)| *wid == window_id && paths == pathnames)
            {
                guard.remove(pos);
            }
        }
        if failed {
            let watch_files: Vec<String> = {
                let entries = lock_unpoisoned(&self.entries);
                entries
                    .values()
                    .filter(|e| {
                        e.window_id == window_id
                            && e.kind == WatchKind::File
                            && pathnames.iter().any(|p| is_same_path(p, &e.pathname))
                    })
                    .map(|e| e.pathname.clone())
                    .collect()
            };
            for file in watch_files {
                if !Path::new(&file).exists() {
                    let _ = self.sink.send(WatchSinkEvent::FileEvent {
                        window_id,
                        event_type: "unlink".to_string(),
                        pathname: file,
                        raw: None,
                    });
                }
            }
        }
    }

    fn is_deletion_suppressed(&self, window_id: u64, pathname: &str) -> bool {
        let guard = lock_unpoisoned(&self.deletion_barriers);
        guard.iter().any(|(wid, paths)| {
            *wid == window_id && paths.iter().any(|p| is_same_path(p, pathname))
        })
    }

    fn attach_shared_parent_watcher(
        &self,
        parent_dir: &Path,
        use_polling: bool,
        sub_id: &str,
        tx_raw: mpsc::UnboundedSender<NotifyPayload>,
    ) -> Result<(String, bool), String> {
        let key = parent_watcher_key(parent_dir, use_polling);
        let mut map = lock_unpoisoned(&self.parent_watchers);
        if let Some(shared) = map.get(&key) {
            lock_unpoisoned(&shared.subscribers).insert(sub_id.to_string(), tx_raw);
            return Ok(key);
        }
        let subscribers: Arc<Mutex<HashMap<String, mpsc::UnboundedSender<NotifyPayload>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        lock_unpoisoned(&subscribers).insert(sub_id.to_string(), tx_raw);

        let subs_for_cb = subscribers.clone();
        let handler = move |res: notify::Result<Event>| {
            let payload: NotifyPayload = res.map_err(|e| e.to_string());
            let mut guard = lock_unpoisoned(&subs_for_cb);
            guard.retain(|_, tx| tx.send(payload.clone()).is_ok());
        };

        let handle = create_watcher_handle(
            parent_dir,
            RecursiveMode::NonRecursive,
            use_polling,
            handler,
        )?;
        map.insert(
            key.clone(),
            SharedParentWatcher {
                _handle: handle,
                subscribers,
            },
        );
        Ok(key)
    }

    fn detach_shared_parent_watcher(&self, key: &(String, bool), sub_id: &str) {
        let mut map = lock_unpoisoned(&self.parent_watchers);
        let remove_watcher = if let Some(shared) = map.get(key) {
            let mut subs = lock_unpoisoned(&shared.subscribers);
            subs.remove(sub_id);
            subs.is_empty()
        } else {
            false
        };
        if remove_watcher {
            map.remove(key);
        }
    }

    pub fn watch(
        self: &Arc<Self>,
        window_id: u64,
        watch_path: &str,
        kind: WatchKind,
        context: Option<ProjectRoot>,
    ) {
        let id = format!("{}:{:?}:{}", window_id, kind, watch_path);
        let use_polling = is_unc_path(watch_path)
            || self.preferences.get_bool("watcherUsePolling", false);
        let exclude_patterns = self.preferences.get_string_vec("treePathExcludePatterns");
        let globset = build_exclude_globset(&exclude_patterns);

        let disposed = Arc::new(AtomicBool::new(false));
        let watch_target = PathBuf::from(watch_path);
        let (tx_raw, mut rx_raw) = mpsc::unbounded_channel::<NotifyPayload>();

        // Dispose any previous entry under the same key before attaching to shared parent watcher.
        let prev_entry = lock_unpoisoned(&self.entries).remove(&id);
        if let Some(old) = prev_entry {
            old.disposed.store(true, Ordering::SeqCst);
            if let Some(pk) = &old.parent_key {
                self.detach_shared_parent_watcher(pk, &id);
            }
        }

        let (handle, parent_key) = if kind == WatchKind::File {
            let parent_dir = watch_target
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| watch_target.clone());
            match self.attach_shared_parent_watcher(&parent_dir, use_polling, &id, tx_raw) {
                Ok(pk) => (None, Some(pk)),
                Err(err) => {
                    log::warn!("Failed to watch file {}: {}", watch_path, err);
                    (None, None)
                }
            }
        } else {
            let tx = tx_raw;
            let handler = move |res: notify::Result<Event>| {
                let _ = tx.send(res.map_err(|e| e.to_string()));
            };
            match create_watcher_handle(&watch_target, RecursiveMode::Recursive, use_polling, handler)
            {
                Ok(h) => (Some(h), None),
                Err(err) => {
                    if let Some(ctx) = &context {
                        let _ = self.sink.send(WatchSinkEvent::RootStatus {
                            window_id,
                            root_key: ctx.key.clone(),
                            watch_token: ctx.watch_token.clone(),
                            status: "unavailable".to_string(),
                            error: Some(err),
                        });
                    }
                    (None, None)
                }
            }
        };

        lock_unpoisoned(&self.entries).insert(
            id,
            WatchEntry {
                window_id,
                pathname: watch_path.to_string(),
                kind,
                disposed: disposed.clone(),
                _handle: handle,
                parent_key,
            },
        );

        // Perform initial directory scan asynchronously for dir watches, then mark root ready.
        if kind == WatchKind::Dir {
            if let Some(ctx) = context.clone() {
                let this = self.clone();
                let wp = watch_path.to_string();
                let gs = globset.clone();
                let disp = disposed.clone();
                tauri::async_runtime::spawn(async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        scan_initial_directory(&this, window_id, &wp, &ctx, gs.as_ref(), &disp, true);
                    })
                    .await;
                });
            }
        }

        // Event loop processing fs notifications.
        let this = self.clone();
        let wp = watch_path.to_string();
        let ctx_opt = context;
        let disp = disposed;
        let gs = globset;
        let file_event_gen = Arc::new(AtomicU64::new(0));
        tauri::async_runtime::spawn(async move {
            let mut seen_files: HashSet<String> = HashSet::new();
            while let Some(res) = rx_raw.recv().await {
                if disp.load(Ordering::SeqCst) {
                    break;
                }
                match res {
                    Ok(ev) => {
                        process_notify_event(
                            &this,
                            window_id,
                            &wp,
                            kind,
                            ctx_opt.as_ref(),
                            gs.as_ref(),
                            &ev,
                            &mut seen_files,
                            &disp,
                            &file_event_gen,
                        );
                    }
                    Err(err) => {
                        if let Some(ctx) = &ctx_opt {
                            let _ = this.sink.send(WatchSinkEvent::RootStatus {
                                window_id,
                                root_key: ctx.key.clone(),
                                watch_token: ctx.watch_token.clone(),
                                status: "unavailable".to_string(),
                                error: Some(err),
                            });
                        }
                    }
                }
            }
        });
    }

    pub fn unwatch(&self, window_id: u64, watch_path: &str, kind: WatchKind) {
        let removed: Vec<(String, WatchEntry)> = {
            let mut entries = lock_unpoisoned(&self.entries);
            let keys: Vec<String> = entries
                .iter()
                .filter(|(_, e)| {
                    e.window_id == window_id && e.kind == kind && is_same_path(&e.pathname, watch_path)
                })
                .map(|(k, _)| k.clone())
                .collect();
            keys.into_iter()
                .filter_map(|k| entries.remove(&k).map(|e| (k, e)))
                .collect()
        };
        for (k, e) in removed {
            e.disposed.store(true, Ordering::SeqCst);
            if let Some(pk) = &e.parent_key {
                self.detach_shared_parent_watcher(pk, &k);
            }
        }
    }

    pub fn unwatch_by_window_id(&self, window_id: u64) {
        let removed: Vec<(String, WatchEntry)> = {
            let mut entries = lock_unpoisoned(&self.entries);
            let keys: Vec<String> = entries
                .iter()
                .filter(|(_, e)| e.window_id == window_id)
                .map(|(k, _)| k.clone())
                .collect();
            keys.into_iter()
                .filter_map(|k| entries.remove(&k).map(|e| (k, e)))
                .collect()
        };
        for (k, e) in removed {
            e.disposed.store(true, Ordering::SeqCst);
            if let Some(pk) = &e.parent_key {
                self.detach_shared_parent_watcher(pk, &k);
            }
        }
    }

    pub fn close_all(&self) {
        let drained: Vec<(String, WatchEntry)> = lock_unpoisoned(&self.entries).drain().collect();
        for (_, e) in drained {
            e.disposed.store(true, Ordering::SeqCst);
        }
        lock_unpoisoned(&self.parent_watchers).clear();
    }
}

fn scan_initial_directory(
    mgr: &FileWatcherManager,
    window_id: u64,
    watch_path: &str,
    ctx: &ProjectRoot,
    globset: Option<&GlobSet>,
    disposed: &AtomicBool,
    emit_ready: bool,
) {
    let walker = WalkDir::new(watch_path)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            let p = entry.path().to_string_lossy().to_string();
            if p == watch_path {
                return true;
            }
            !is_path_excluded(&p, globset)
        });

    let mut batch: Vec<TreeBatchEntry> = Vec::with_capacity(TREE_BATCH_CHUNK_SIZE);
    let flush_batch = |entries: &mut Vec<TreeBatchEntry>| {
        if entries.is_empty() {
            return;
        }
        let chunk = std::mem::replace(entries, Vec::with_capacity(TREE_BATCH_CHUNK_SIZE));
        let _ = mgr.sink.send(WatchSinkEvent::TreeBatch {
            window_id,
            root_key: ctx.key.clone(),
            watch_token: ctx.watch_token.clone(),
            entries: chunk,
        });
    };

    for entry in walker {
        if disposed.load(Ordering::SeqCst) {
            return;
        }
        let Ok(entry) = entry else {
            continue;
        };
        let path_str = clean_path_string(entry.path());
        if is_same_path(&path_str, watch_path) {
            continue;
        }
        if entry.file_type().is_dir() {
            let dir_node = TreeDirNode {
                pathname: path_str,
                name: entry.file_name().to_string_lossy().to_string(),
                is_collapsed: true,
                is_directory: true,
                is_file: false,
                is_markdown: false,
                folders: Vec::new(),
                files: Vec::new(),
            };
            if let Ok(change) = serde_json::to_value(dir_node) {
                batch.push(TreeBatchEntry {
                    event_type: "addDir".to_string(),
                    change,
                });
                if batch.len() >= TREE_BATCH_CHUNK_SIZE {
                    flush_batch(&mut batch);
                }
            }
        } else if entry.file_type().is_file() && has_markdown_extension(&path_str) {
            if let Ok(meta) = entry.metadata() {
                let node = TreeFileNode {
                    pathname: path_str,
                    name: entry.file_name().to_string_lossy().to_string(),
                    is_file: true,
                    is_directory: false,
                    is_markdown: true,
                    birth_time: system_time_ms(meta.created()),
                    mtime_ms: system_time_ms(meta.modified()),
                };
                if let Ok(change) = serde_json::to_value(node) {
                    batch.push(TreeBatchEntry {
                        event_type: "add".to_string(),
                        change,
                    });
                    if batch.len() >= TREE_BATCH_CHUNK_SIZE {
                        flush_batch(&mut batch);
                    }
                }
            }
        }
    }

    if !disposed.load(Ordering::SeqCst) {
        flush_batch(&mut batch);
        if emit_ready {
            let _ = mgr.sink.send(WatchSinkEvent::RootStatus {
                window_id,
                root_key: ctx.key.clone(),
                watch_token: ctx.watch_token.clone(),
                status: "ready".to_string(),
                error: None,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn process_notify_event(
    mgr: &Arc<FileWatcherManager>,
    window_id: u64,
    watch_path: &str,
    kind: WatchKind,
    ctx: Option<&ProjectRoot>,
    globset: Option<&GlobSet>,
    ev: &Event,
    seen_files: &mut HashSet<String>,
    disposed: &Arc<AtomicBool>,
    file_event_gen: &Arc<AtomicU64>,
) {
    for raw_path in &ev.paths {
        if disposed.load(Ordering::SeqCst) {
            return;
        }
        let path_str = clean_path_string(raw_path);
        if kind == WatchKind::File && !is_same_path(&path_str, watch_path) {
            continue;
        }
        if is_path_excluded(&path_str, globset) {
            continue;
        }

        if kind == WatchKind::Dir {
            let Some(root_ctx) = ctx else {
                continue;
            };
            match &ev.kind {
                EventKind::Create(CreateKind::Folder) => {
                    emit_dir_tree_event(mgr, window_id, root_ctx, "addDir", &path_str);
                }
                EventKind::Remove(RemoveKind::Folder) => {
                    emit_dir_unlink_event(mgr, window_id, root_ctx, "unlinkDir", &path_str);
                    if is_same_path(&path_str, watch_path) {
                        let _ = mgr.sink.send(WatchSinkEvent::RootStatus {
                            window_id,
                            root_key: root_ctx.key.clone(),
                            watch_token: root_ctx.watch_token.clone(),
                            status: "unavailable".to_string(),
                            error: None,
                        });
                    }
                }
                EventKind::Remove(_) => {
                    if is_same_path(&path_str, watch_path) {
                        let _ = mgr.sink.send(WatchSinkEvent::RootStatus {
                            window_id,
                            root_key: root_ctx.key.clone(),
                            watch_token: root_ctx.watch_token.clone(),
                            status: "unavailable".to_string(),
                            error: None,
                        });
                    } else if raw_path.exists() {
                        // Still present -> ignore spurious remove
                    } else if has_markdown_extension(&path_str) {
                        emit_dir_unlink_event(mgr, window_id, root_ctx, "unlink", &path_str);
                    } else {
                        emit_dir_unlink_event(mgr, window_id, root_ctx, "unlinkDir", &path_str);
                    }
                }
                EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_)) => {
                    if raw_path.is_dir() {
                        emit_dir_tree_event(mgr, window_id, root_ctx, "addDir", &path_str);
                        let mgr_c = mgr.clone();
                        let sub_path = path_str.clone();
                        let ctx_c = root_ctx.clone();
                        let gs_c = globset.cloned();
                        let disp_c = disposed.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = tokio::task::spawn_blocking(move || {
                                scan_initial_directory(
                                    &mgr_c,
                                    window_id,
                                    &sub_path,
                                    &ctx_c,
                                    gs_c.as_ref(),
                                    &disp_c,
                                    false,
                                );
                            })
                            .await;
                        });
                    } else if raw_path.is_file() && has_markdown_extension(&path_str) {
                        emit_dir_file_event(mgr, window_id, root_ctx, "add", &path_str);
                        seen_files.insert(path_str);
                    } else if !raw_path.exists() {
                        if has_markdown_extension(&path_str) {
                            emit_dir_unlink_event(mgr, window_id, root_ctx, "unlink", &path_str);
                        } else {
                            emit_dir_unlink_event(mgr, window_id, root_ctx, "unlinkDir", &path_str);
                        }
                    }
                }
                EventKind::Modify(_) => {
                    if raw_path.is_file() && has_markdown_extension(&path_str) {
                        if let Ok(meta) = fs::metadata(raw_path) {
                            let val = serde_json::json!({
                                "pathname": path_str,
                                "mtimeMs": system_time_ms(meta.modified()),
                            });
                            let _ = mgr.sink.send(WatchSinkEvent::TreeEvent {
                                window_id,
                                root_key: root_ctx.key.clone(),
                                watch_token: root_ctx.watch_token.clone(),
                                event_type: "change".to_string(),
                                change: val,
                            });
                        }
                    }
                }
                _ => {}
            }
            continue;
        }

        // Single-file watcher (`kind == WatchKind::File`): spawn per-event task so stability
        // sleeps never block `rx_raw.recv().await` across concurrent edits.
        let is_remove = matches!(
            &ev.kind,
            EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(RenameMode::From))
        );
        let is_modify_or_create = matches!(&ev.kind, EventKind::Create(_) | EventKind::Modify(_));
        if !is_remove && !is_modify_or_create {
            continue;
        }

        let gen = file_event_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let mgr_c = mgr.clone();
        let disp_c = disposed.clone();
        let gen_c = file_event_gen.clone();
        let path_c = path_str;
        tauri::async_runtime::spawn(async move {
            if is_remove {
                // Brief wait in case atomic rename immediately replaces the file.
                tokio::time::sleep(Duration::from_millis(80)).await;
                if disp_c.load(Ordering::SeqCst) || gen_c.load(Ordering::SeqCst) != gen {
                    return;
                }
                if !Path::new(&path_c).exists() {
                    if !mgr_c.is_deletion_suppressed(window_id, &path_c) {
                        let _ = mgr_c.sink.send(WatchSinkEvent::FileEvent {
                            window_id,
                            event_type: "unlink".to_string(),
                            pathname: path_c,
                            raw: None,
                        });
                    }
                } else {
                    handle_watched_file_change(&mgr_c, window_id, &path_c, &disp_c, &gen_c, gen)
                        .await;
                }
            } else if Path::new(&path_c).is_file() {
                handle_watched_file_change(&mgr_c, window_id, &path_c, &disp_c, &gen_c, gen).await;
            } else if !Path::new(&path_c).exists()
                && !mgr_c.is_deletion_suppressed(window_id, &path_c)
            {
                let _ = mgr_c.sink.send(WatchSinkEvent::FileEvent {
                    window_id,
                    event_type: "unlink".to_string(),
                    pathname: path_c,
                    raw: None,
                });
            }
        });
    }
}

async fn handle_watched_file_change(
    mgr: &Arc<FileWatcherManager>,
    window_id: u64,
    pathname: &str,
    disposed: &AtomicBool,
    gen_counter: &AtomicU64,
    my_gen: u64,
) {
    if mgr.should_ignore_file_event(window_id, pathname) {
        return;
    }
    // Wait until file size & mtime stabilize (matching awaitWriteFinish).
    let mut prev_meta = fs::metadata(pathname)
        .ok()
        .map(|m| (m.len(), m.modified().ok()));
    let mut stable_elapsed = 0u64;
    while stable_elapsed < WATCHER_STABILITY_THRESHOLD_MS {
        tokio::time::sleep(Duration::from_millis(WATCHER_STABILITY_POLL_INTERVAL_MS)).await;
        if disposed.load(Ordering::SeqCst) || gen_counter.load(Ordering::SeqCst) != my_gen {
            return;
        }
        let cur = fs::metadata(pathname)
            .ok()
            .map(|m| (m.len(), m.modified().ok()));
        if cur == prev_meta && cur.is_some() {
            stable_elapsed += WATCHER_STABILITY_POLL_INTERVAL_MS;
        } else {
            prev_meta = cur;
            stable_elapsed = 0;
        }
        if prev_meta.is_none() {
            return;
        }
    }

    if disposed.load(Ordering::SeqCst)
        || gen_counter.load(Ordering::SeqCst) != my_gen
        || mgr.should_ignore_file_event(window_id, pathname)
    {
        return;
    }
    let eol = mgr.preferences.get_preferred_eol();
    let auto_guess = mgr.preferences.get_bool("autoGuessEncoding", true);
    let trim_tnl = mgr.preferences.get_i64("trimTrailingNewline", 2);
    let auto_norm = mgr.preferences.get_bool("autoNormalizeLineEndings", false);
    let path_owned = pathname.to_string();
    let loaded = tokio::task::spawn_blocking(move || {
        load_markdown_file(&path_owned, eol, auto_guess, trim_tnl, auto_norm)
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);

    if disposed.load(Ordering::SeqCst) || gen_counter.load(Ordering::SeqCst) != my_gen {
        return;
    }
    match loaded {
        Ok(raw) => {
            let _ = mgr.sink.send(WatchSinkEvent::FileEvent {
                window_id,
                event_type: "change".to_string(),
                pathname: pathname.to_string(),
                raw: Some(raw),
            });
        }
        Err(err) => {
            let _ = mgr.sink.send(WatchSinkEvent::Notification {
                window_id,
                title: "Watcher I/O error".to_string(),
                kind: "error".to_string(),
                message: err,
            });
        }
    }
}

fn emit_dir_tree_event(
    mgr: &FileWatcherManager,
    window_id: u64,
    ctx: &ProjectRoot,
    event_type: &str,
    pathname: &str,
) {
    let name = Path::new(pathname)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let node = TreeDirNode {
        pathname: pathname.to_string(),
        name,
        is_collapsed: true,
        is_directory: true,
        is_file: false,
        is_markdown: false,
        folders: Vec::new(),
        files: Vec::new(),
    };
    if let Ok(change) = serde_json::to_value(node) {
        let _ = mgr.sink.send(WatchSinkEvent::TreeEvent {
            window_id,
            root_key: ctx.key.clone(),
            watch_token: ctx.watch_token.clone(),
            event_type: event_type.to_string(),
            change,
        });
    }
}

fn emit_dir_file_event(
    mgr: &FileWatcherManager,
    window_id: u64,
    ctx: &ProjectRoot,
    event_type: &str,
    pathname: &str,
) {
    let Ok(meta) = fs::metadata(pathname) else {
        return;
    };
    let name = Path::new(pathname)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let node = TreeFileNode {
        pathname: pathname.to_string(),
        name,
        is_file: true,
        is_directory: false,
        is_markdown: has_markdown_extension(pathname),
        birth_time: system_time_ms(meta.created()),
        mtime_ms: system_time_ms(meta.modified()),
    };
    if let Ok(change) = serde_json::to_value(node) {
        let _ = mgr.sink.send(WatchSinkEvent::TreeEvent {
            window_id,
            root_key: ctx.key.clone(),
            watch_token: ctx.watch_token.clone(),
            event_type: event_type.to_string(),
            change,
        });
    }
}

fn emit_dir_unlink_event(
    mgr: &FileWatcherManager,
    window_id: u64,
    ctx: &ProjectRoot,
    event_type: &str,
    pathname: &str,
) {
    let _ = mgr.sink.send(WatchSinkEvent::TreeEvent {
        window_id,
        root_key: ctx.key.clone(),
        watch_token: ctx.watch_token.clone(),
        event_type: event_type.to_string(),
        change: serde_json::json!({ "pathname": pathname }),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignore_entry_retains_suppression_across_multiple_events_until_deadline() {
        let temp = tempfile::tempdir().unwrap();
        let prefs = Arc::new(PreferencesStore::new(&temp.path().to_string_lossy()));
        let (tx, _rx) = mpsc::unbounded_channel();
        let mgr = FileWatcherManager::new(prefs, tx);

        let path = temp.path().join("doc.md");
        let path_str = path.to_string_lossy().into_owned();
        mgr.ignore_changed_event(1, &path_str, Some(120));

        // Multiple rapid events from an atomic save must all be suppressed before deadline.
        assert!(mgr.should_ignore_file_event(1, &path_str));
        assert!(mgr.should_ignore_file_event(1, &path_str));
        assert!(mgr.should_ignore_file_event(1, &path_str));
        // Unrelated window id is not suppressed.
        assert!(!mgr.should_ignore_file_event(2, &path_str));

        std::thread::sleep(Duration::from_millis(160));
        assert!(!mgr.should_ignore_file_event(1, &path_str));
    }

    #[test]
    fn markdown_file_data_payload_serializes_raw_baseline() {
        let raw = MarkdownDocumentRaw {
            raw_baseline: DiskBaseline::Present {
                exists: true,
                size_bytes: 5,
                mtime_ms: 1234.0,
                raw_sha256: "deadbeef".into(),
            },
            is_pending_creation: false,
            markdown: "hello".into(),
            filename: "doc.md".into(),
            pathname: "/tmp/doc.md".into(),
            encoding: FileEncoding::default(),
            line_ending: "lf".into(),
            adjust_line_ending_on_save: false,
            trim_trailing_newline: 0,
            is_mixed_line_endings: false,
        };
        let payload = MarkdownFileDataPayload::from(&raw);
        let val = serde_json::to_value(&payload).unwrap();
        assert_eq!(val["rawBaseline"]["exists"], true);
        assert_eq!(val["rawBaseline"]["rawSha256"], "deadbeef");
    }
}
