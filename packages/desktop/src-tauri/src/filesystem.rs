use crate::config::{
    BLACK_LIST, DANGEROUS_EXECUTABLE_EXTENSIONS, IMAGE_EXTENSIONS, MARKDOWN_EXTENSIONS,
};
use crate::i18n::{t, t_with};
use crate::lock_unpoisoned;
use globset::{Glob, GlobSet, GlobSetBuilder};
use percent_encoding::percent_decode_str;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::future::Future;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::WebviewWindow;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tempfile::NamedTempFile;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SerializedStat {
    pub size: u64,
    pub birthtime_ms: f64,
    pub mtime_ms: f64,
    pub ctime_ms: f64,
    pub is_file: bool,
    pub is_directory: bool,
    pub is_symbolic_link: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct DirOrImageEntry {
    pub file: String,
    #[serde(rename = "type")]
    pub kind: String,
}

pub fn content_sha256_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hex::encode(hasher.finalize())
}

pub fn content_sha256_str(text: &str) -> String {
    content_sha256_bytes(text.as_bytes())
}

pub fn system_time_ms(time: std::io::Result<SystemTime>) -> f64 {
    match time {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(dur) => dur.as_secs_f64() * 1000.0,
            Err(_) => 0.0,
        },
        Err(_) => 0.0,
    }
}

pub fn stat_path(pathname: &str) -> Result<SerializedStat, String> {
    let meta = fs::metadata(pathname).map_err(|e| e.to_string())?;
    let sym = fs::symlink_metadata(pathname)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false);
    Ok(SerializedStat {
        size: meta.len(),
        birthtime_ms: system_time_ms(meta.created()),
        mtime_ms: system_time_ms(meta.modified()),
        ctime_ms: system_time_ms(meta.modified()),
        is_file: meta.is_file(),
        is_directory: meta.is_dir(),
        is_symbolic_link: sym,
    })
}

pub fn is_file(p: &str) -> bool {
    fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

pub fn is_directory(p: &str) -> bool {
    fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

pub fn is_symbolic_link(p: &str) -> bool {
    fs::symlink_metadata(p)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

pub fn is_executable_file(p: &str) -> bool {
    if !is_file(p) {
        return false;
    }
    #[cfg(windows)]
    {
        let _ = p;
        true
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p)
            .map(|m| (m.permissions().mode() & 0o111) != 0)
            .unwrap_or(false)
    }
}

pub fn has_markdown_extension(filename: &str) -> bool {
    let lower = filename.to_lowercase();
    MARKDOWN_EXTENSIONS
        .iter()
        .any(|ext| lower.ends_with(&format!(".{ext}")))
}

pub fn is_markdown_file(p: &str) -> bool {
    if !is_file(p) {
        return false;
    }
    if is_symbolic_link(p) {
        if let Ok(resolved) = fs::canonicalize(p) {
            return resolved.is_file()
                && has_markdown_extension(&resolved.to_string_lossy());
        }
        return false;
    }
    has_markdown_extension(p)
}

pub fn is_image_file(p: &str) -> bool {
    let ext = Path::new(p)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    !ext.is_empty() && IMAGE_EXTENSIONS.contains(&ext.as_str()) && is_file(p)
}

pub fn is_dangerous_executable_file(filepath: &str) -> bool {
    let stripped = filepath.trim_end_matches([' ', '.']);
    let ext = Path::new(stripped)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    !ext.is_empty() && DANGEROUS_EXECUTABLE_EXTENSIONS.contains(&ext.as_str())
}

pub fn clean_path_string(p: &Path) -> String {
    let s = p.to_string_lossy().to_string();
    #[cfg(windows)]
    {
        if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{stripped}");
        }
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return stripped.to_string();
        }
    }
    s
}

pub fn normalize_lexical_path(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(out.components().next_back(), Some(Component::RootDir | Component::Prefix(_)))
                {
                    out.pop();
                }
            }
            Component::Normal(seg) => out.push(seg),
        }
    }
    out
}

pub fn resolve_absolute_path(raw: &str) -> PathBuf {
    let p = Path::new(raw);
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(p)
    };
    normalize_lexical_path(&abs)
}

pub fn normalize_and_resolve_path(raw: &str) -> String {
    if is_symbolic_link(raw) {
        if let Ok(target) = fs::canonicalize(raw) {
            return clean_path_string(&target);
        }
        return String::new();
    }
    clean_path_string(&resolve_absolute_path(raw))
}

pub fn contains_path(directory: &str, pathname: &str) -> bool {
    let dir = normalize_lexical_path(Path::new(directory));
    let target = normalize_lexical_path(Path::new(pathname));
    if cfg!(windows) {
        let dir_str = dir.to_string_lossy().to_lowercase();
        let target_str = target.to_string_lossy().to_lowercase();
        if dir_str == target_str {
            return true;
        }
        let prefix = if dir_str.ends_with('\\') {
            dir_str
        } else {
            format!("{dir_str}\\")
        };
        target_str.starts_with(&prefix)
    } else {
        target.starts_with(&dir)
    }
}

pub fn is_same_path(a: &str, b: &str) -> bool {
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let na = normalize_lexical_path(Path::new(a));
    let nb = normalize_lexical_path(Path::new(b));
    if na == nb {
        return true;
    }
    if na.to_string_lossy().to_lowercase() == nb.to_string_lossy().to_lowercase() {
        if let Ok(same) = same_file::is_same_file(&na, &nb) {
            return same;
        }
        #[cfg(windows)]
        return true;
    }
    false
}

/// Relocates `candidate` from under `old_base` to the corresponding path under `new_base`.
/// Uses case- and separator-insensitive component prefix matching on Windows.
pub fn relocate_path(candidate: &str, old_base: &str, new_base: &str) -> Option<String> {
    relocate_path_inner(candidate, old_base, new_base, cfg!(windows))
}

pub(crate) fn relocate_path_inner(
    candidate: &str,
    old_base: &str,
    new_base: &str,
    case_insensitive: bool,
) -> Option<String> {
    if candidate.is_empty() || old_base.is_empty() || new_base.is_empty() {
        return None;
    }
    if is_same_path(candidate, old_base) {
        return Some(clean_path_string(&normalize_lexical_path(Path::new(new_base))));
    }
    let norm_sep = |s: &str| -> String {
        if case_insensitive {
            s.replace('/', "\\")
        } else {
            s.to_string()
        }
    };
    let cand_norm = normalize_lexical_path(Path::new(&norm_sep(candidate)));
    let old_norm = normalize_lexical_path(Path::new(&norm_sep(old_base)));
    let new_norm = normalize_lexical_path(Path::new(&norm_sep(new_base)));

    let cand_comps: Vec<Component<'_>> = cand_norm.components().collect();
    let old_comps: Vec<Component<'_>> = old_norm.components().collect();
    if old_comps.is_empty() || cand_comps.len() < old_comps.len() {
        return None;
    }

    let matches = old_comps.iter().zip(cand_comps.iter()).all(|(o, c)| {
        if case_insensitive {
            o.as_os_str()
                .to_string_lossy()
                .to_lowercase()
                == c.as_os_str().to_string_lossy().to_lowercase()
        } else {
            o == c
        }
    });
    if !matches {
        return None;
    }

    let mut out = new_norm;
    for comp in &cand_comps[old_comps.len()..] {
        out.push(comp.as_os_str());
    }
    Some(clean_path_string(&out))
}

pub fn resolve_local_link_target(link: &str, dirname: &str) -> (String, String) {
    let to_pathname = |target: &str| -> String {
        let decoded = percent_decode_str(target)
            .decode_utf8()
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| target.to_string());
        let joined = if !dirname.is_empty() && !Path::new(target).is_absolute() {
            Path::new(dirname).join(decoded)
        } else {
            PathBuf::from(decoded)
        };
        clean_path_string(&normalize_lexical_path(&joined))
    };

    let pathname = to_pathname(link);
    if let Some(hash_idx) = link.find('#') {
        if hash_idx > 0 && !is_file(&pathname) {
            return (
                to_pathname(&link[..hash_idx]),
                link[hash_idx + 1..].to_string(),
            );
        }
    }
    (pathname, String::new())
}

pub fn build_exclude_globset(patterns: &[String]) -> Option<GlobSet> {
    let mut builder = GlobSetBuilder::new();
    let mut count = 0usize;
    for raw in patterns {
        let pat = raw.trim();
        if pat.is_empty() {
            continue;
        }
        let normalized = pat.replace('\\', "/");
        for cand in [normalized.clone(), format!("**/{normalized}")] {
            if let Ok(glob) = Glob::new(&cand) {
                builder.add(glob);
                count += 1;
            }
        }
    }
    if count == 0 {
        None
    } else {
        builder.build().ok()
    }
}

pub fn is_path_excluded(pathname: &str, globset: Option<&GlobSet>) -> bool {
    let norm = pathname.replace('\\', "/");
    if norm.contains("/node_modules/")
        || norm.ends_with("/node_modules")
        || norm.contains(".asar/")
        || norm.ends_with(".asar")
    {
        return true;
    }
    let Some(gs) = globset else {
        return false;
    };
    let name = Path::new(pathname)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    gs.is_match(&norm) || (!name.is_empty() && gs.is_match(name))
}

pub fn atomic_write_bytes(pathname: &str, content: &[u8]) -> Result<(), String> {
    if pathname.is_empty() {
        return Err("[ERROR] Cannot save file without path.".to_string());
    }
    let target = Path::new(pathname);
    if let Some(dir) = target.parent() {
        if !dir.as_os_str().is_empty() && !dir.is_dir() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
    }
    let dir = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp = NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    use std::io::Write;
    temp.write_all(content).map_err(|e| e.to_string())?;
    temp.as_file().sync_all().map_err(|e| e.to_string())?;
    let delays = [50u64, 75, 50];
    let mut tmp_path = temp.into_temp_path();
    for (idx, delay) in delays.iter().enumerate() {
        match tmp_path.persist(target) {
            Ok(_) => return Ok(()),
            Err(err) if idx < delays.len() => {
                tmp_path = err.path;
                std::thread::sleep(std::time::Duration::from_millis(*delay));
            }
            Err(err) => return Err(err.error.to_string()),
        }
    }
    tmp_path
        .persist(target)
        .map(|_| ())
        .map_err(|e| e.error.to_string())
}

pub fn copy_recursive(src: &str, dest: &str) -> Result<(), String> {
    let s = Path::new(src);
    let d = Path::new(dest);
    if s.is_dir() {
        fs::create_dir_all(d).map_err(|e| e.to_string())?;
        for entry in fs::read_dir(s).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            let child_dest = d.join(entry.file_name());
            copy_recursive(&entry.path().to_string_lossy(), &child_dest.to_string_lossy())?;
        }
        Ok(())
    } else {
        if let Some(parent) = d.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        fs::copy(s, d).map(|_| ()).map_err(|e| e.to_string())
    }
}

pub fn move_path_no_overwrite(src: &str, dest: &str) -> Result<(), String> {
    if Path::new(dest).exists() {
        return Err("Destination already exists".to_string());
    }
    if let Some(parent) = Path::new(dest).parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    if fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    copy_recursive(src, dest)?;
    if Path::new(src).is_dir() {
        fs::remove_dir_all(src).map_err(|e| e.to_string())
    } else {
        fs::remove_file(src).map_err(|e| e.to_string())
    }
}

pub fn copy_with_content_hash(src: &str, output_dir: &str) -> Result<String, String> {
    fs::create_dir_all(output_dir).map_err(|e| e.to_string())?;
    let mut reader = fs::File::open(src).map_err(|e| e.to_string())?;
    // Match Node's sha1 filename convention.
    let mut temp = NamedTempFile::new_in(output_dir).map_err(|e| e.to_string())?;
    let mut hasher = sha1_smol_hasher();
    let mut buf = [0u8; 32768];
    use std::io::Write;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        temp.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    let hex_digest = hasher.digest();
    let ext = Path::new(src)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let dest = Path::new(output_dir).join(format!("{hex_digest}{ext}"));
    if dest.exists() {
        drop(temp);
    } else {
        temp.persist(&dest).map_err(|e| e.error.to_string())?;
    }
    Ok(clean_path_string(&dest))
}

struct Sha1Hasher {
    state: [u32; 5],
    len_bits: u64,
    buf: [u8; 64],
    buf_len: usize,
}

fn sha1_smol_hasher() -> Sha1Hasher {
    Sha1Hasher {
        state: [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0],
        len_bits: 0,
        buf: [0u8; 64],
        buf_len: 0,
    }
}

impl Sha1Hasher {
    fn compress_block(state: &mut [u32; 5], block: &[u8]) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = *state;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDC),
                _ => (b ^ c ^ d, 0xCA62C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.len_bits = self.len_bits.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress_block(&mut self.state, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            Self::compress_block(&mut self.state, &data[..64]);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn digest(mut self) -> String {
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..64].fill(0);
            let block = self.buf;
            Self::compress_block(&mut self.state, &block);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&self.len_bits.to_be_bytes());
        let block = self.buf;
        Self::compress_block(&mut self.state, &block);
        format!(
            "{:08x}{:08x}{:08x}{:08x}{:08x}",
            self.state[0], self.state[1], self.state[2], self.state[3], self.state[4]
        )
    }
}

#[derive(Default)]
struct DocWriteState {
    read_only: bool,
    barriers: usize,
    epoch: u64,
}

#[derive(Default)]
pub struct DocumentWriteCoordinator {
    states: Mutex<HashMap<(u64, String), DocWriteState>>,
    write_locks: Mutex<HashMap<(u64, String), std::sync::Arc<tokio::sync::Mutex<()>>>>,
}

impl DocumentWriteCoordinator {
    fn lock_for(&self, owner: u64, tab_id: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
        let mut locks = lock_unpoisoned(&self.write_locks);
        locks
            .entry((owner, tab_id.to_string()))
            .or_insert_with(|| std::sync::Arc::new(tokio::sync::Mutex::new(())))
            .clone()
    }

    pub fn capture(&self, owner: u64, tab_id: &str) -> Option<u64> {
        let mut map = lock_unpoisoned(&self.states);
        let st = map.entry((owner, tab_id.to_string())).or_default();
        if st.read_only || st.barriers > 0 {
            None
        } else {
            Some(st.epoch)
        }
    }

    pub async fn set_read_only(&self, owner: u64, tab_id: &str, read_only: bool) {
        {
            let mut map = lock_unpoisoned(&self.states);
            let st = map.entry((owner, tab_id.to_string())).or_default();
            st.read_only = read_only;
            st.epoch += 1;
        }
        let lock = self.lock_for(owner, tab_id);
        let _guard = lock.lock().await;
    }

    pub fn forget(&self, owner: u64, tab_id: &str) {
        let mut map = lock_unpoisoned(&self.states);
        let st = map.entry((owner, tab_id.to_string())).or_default();
        st.read_only = true;
        st.epoch += 1;
    }

    pub fn clear_owner(&self, owner: u64) {
        lock_unpoisoned(&self.states).retain(|k, _| k.0 != owner);
        lock_unpoisoned(&self.write_locks).retain(|k, _| k.0 != owner);
    }

    pub async fn with_blocked_writes<F, Fut, T>(
        &self,
        owner: u64,
        tab_ids: &[String],
        op: F,
    ) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let unique: Vec<String> = tab_ids
            .iter()
            .cloned()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        {
            let mut map = lock_unpoisoned(&self.states);
            for id in &unique {
                let st = map.entry((owner, id.clone())).or_default();
                st.barriers += 1;
                st.epoch += 1;
            }
        }
        let mut guards = Vec::new();
        for id in &unique {
            let lock = self.lock_for(owner, id);
            guards.push(lock.lock_owned().await);
        }
        let res = op().await;
        drop(guards);
        let mut map = lock_unpoisoned(&self.states);
        for id in &unique {
            if let Some(st) = map.get_mut(&(owner, id.clone())) {
                st.barriers = st.barriers.saturating_sub(1);
            }
        }
        res
    }

    pub async fn write<F, Fut, T>(
        &self,
        owner: u64,
        tab_id: &str,
        epoch: u64,
        op: F,
    ) -> Option<T>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let lock = self.lock_for(owner, tab_id);
        let _guard = lock.lock().await;
        {
            let map = lock_unpoisoned(&self.states);
            if let Some(st) = map.get(&(owner, tab_id.to_string())) {
                if st.read_only || st.barriers > 0 || st.epoch != epoch {
                    return None;
                }
            } else if epoch != 0 {
                return None;
            }
        }
        Some(op().await)
    }
}

pub fn confirm_and_trash_item(win: Option<&WebviewWindow>, full_path: &str) -> Result<bool, String> {
    let name = Path::new(full_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(full_path);
    let msg = t_with("dialog.moveToTrash", &[("name", name)]);
    let confirm_label = t("contextMenu.sideBar.moveToTrash");
    let cancel_label = t("dialog.cancel");
    let confirmed = if let Some(w) = win {
        w.dialog()
            .message(msg)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(
                confirm_label,
                cancel_label,
            ))
            .blocking_show()
    } else {
        true
    };
    if !confirmed {
        return Ok(false);
    }
    trash::delete(full_path).map_err(|e| e.to_string())?;
    Ok(true)
}

struct CachedDirImages {
    mtime: Option<SystemTime>,
    entries: Vec<DirOrImageEntry>,
}

static IMAGE_PATH_CACHE: LazyLock<RwLock<HashMap<String, CachedDirImages>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

pub fn invalidate_image_path_cache_for(dir: &str) {
    if let Ok(mut guard) = IMAGE_PATH_CACHE.write() {
        guard.remove(dir);
    }
}

pub fn search_files_and_dir(directory: &str, key: &str) -> Result<Vec<DirOrImageEntry>, String> {
    let dir_path = Path::new(directory);
    let dir_mtime = fs::metadata(dir_path).ok().and_then(|m| m.modified().ok());
    let cached = IMAGE_PATH_CACHE.read().ok().and_then(|guard| {
        guard.get(directory).and_then(|entry| {
            if entry.mtime.is_some() && entry.mtime == dir_mtime {
                Some(entry.entries.clone())
            } else {
                None
            }
        })
    });

    let entries = match cached {
        Some(list) => list,
        None => {
            let mut scanned = Vec::new();
            for entry in fs::read_dir(dir_path).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let name = entry.file_name().to_string_lossy().to_string();
                if BLACK_LIST.contains(&name.as_str()) {
                    continue;
                }
                let full = entry.path();
                let kind = if full.is_dir() {
                    "directory"
                } else if full.is_file() && is_image_file(&full.to_string_lossy()) {
                    "image"
                } else {
                    continue;
                };
                scanned.push(DirOrImageEntry {
                    file: name,
                    kind: kind.to_string(),
                });
            }
            if let Ok(mut guard) = IMAGE_PATH_CACHE.write() {
                guard.insert(
                    directory.to_string(),
                    CachedDirImages {
                        mtime: dir_mtime,
                        entries: scanned.clone(),
                    },
                );
            }
            scanned
        }
    };
    let key_lower = key.to_lowercase();
    let filtered: Vec<DirOrImageEntry> = if key_lower.is_empty() {
        entries
    } else {
        entries
            .into_iter()
            .filter(|e| fuzzy_subsequence(&e.file.to_lowercase(), &key_lower))
            .collect()
    };
    Ok(filtered)
}

fn fuzzy_subsequence(haystack: &str, needle: &str) -> bool {
    let mut n_chars = needle.chars();
    let Some(mut cur) = n_chars.next() else {
        return true;
    };
    for h in haystack.chars() {
        if h == cur {
            if let Some(next) = n_chars.next() {
                cur = next;
            } else {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_extension_helpers() {
        assert_eq!(
            content_sha256_str(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            content_sha256_bytes(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );

        assert!(has_markdown_extension("README.md"));
        assert!(has_markdown_extension("notes.MARKDOWN"));
        assert!(has_markdown_extension("doc.mdx"));
        assert!(!has_markdown_extension("image.png"));
        assert!(!has_markdown_extension("markdown"));

        assert!(is_dangerous_executable_file("payload.exe"));
        assert!(is_dangerous_executable_file("run.bat ."));
        assert!(is_dangerous_executable_file("script.PS1"));
        assert!(!is_dangerous_executable_file("notes.md"));
        assert!(!is_dangerous_executable_file("noext"));
    }

    #[test]
    fn path_normalization_containment_and_same_path() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("workspace");
        let child = root.join("sub").join("file.md");
        let sibling = temp.path().join("workspace2").join("file.md");
        fs::create_dir_all(child.parent().unwrap()).unwrap();
        fs::write(&child, b"# hi").unwrap();

        let root_s = clean_path_string(&root);
        let child_s = clean_path_string(&child);
        let sibling_s = clean_path_string(&sibling);

        assert!(contains_path(&root_s, &root_s));
        assert!(contains_path(&root_s, &child_s));
        assert!(!contains_path(&root_s, &sibling_s));

        let unnormalized = root.join("sub").join(".").join("..").join("sub").join("file.md");
        assert_eq!(normalize_lexical_path(&unnormalized), child);
        assert!(is_same_path(&child_s, &unnormalized.to_string_lossy()));
        assert!(!is_same_path("", &child_s));
        assert!(!is_same_path(&root_s, &child_s));
    }

    #[test]
    fn resolve_local_link_target_decodes_and_splits_anchor() {
        let temp = tempfile::tempdir().unwrap();
        let dir = clean_path_string(temp.path());
        let (path, anchor) = resolve_local_link_target("sub/My%20Doc.md#section-1", &dir);
        assert_eq!(
            PathBuf::from(path),
            normalize_lexical_path(&temp.path().join("sub/My Doc.md"))
        );
        assert_eq!(anchor, "section-1");

        let exact_with_hash = temp.path().join("file#name.md");
        fs::write(&exact_with_hash, b"x").unwrap();
        let (p2, a2) = resolve_local_link_target("file#name.md", &dir);
        assert_eq!(PathBuf::from(p2), exact_with_hash);
        assert!(a2.is_empty());
    }

    #[test]
    fn exclude_globset_and_fuzzy_match() {
        assert!(build_exclude_globset(&["   ".into(), "".into()]).is_none());
        let gs = build_exclude_globset(&["*.tmp".into(), "dist/**".into()]).unwrap();
        assert!(is_path_excluded("/proj/node_modules/pkg/a.js", None));
        assert!(is_path_excluded("/proj/app.asar/index.js", None));
        assert!(!is_path_excluded("/proj/src/main.md", None));
        assert!(is_path_excluded("/proj/notes.tmp", Some(&gs)));
        assert!(is_path_excluded("/proj/dist/out.js", Some(&gs)));
        assert!(!is_path_excluded("/proj/docs/readme.md", Some(&gs)));

        assert!(fuzzy_subsequence("readme.md", ""));
        assert!(fuzzy_subsequence("readme.md", "rmd"));
        assert!(!fuzzy_subsequence("readme.md", "xyz"));
    }

    #[test]
    fn atomic_write_stat_copy_move_and_content_hash() {
        let temp = tempfile::tempdir().unwrap();
        assert!(atomic_write_bytes("", b"x").is_err());

        let nested = temp.path().join("a").join("b.txt");
        atomic_write_bytes(&nested.to_string_lossy(), b"abc").unwrap();
        let st = stat_path(&nested.to_string_lossy()).unwrap();
        assert_eq!(st.size, 3);
        assert!(st.is_file);
        assert!(!st.is_directory);

        let out_dir = temp.path().join("hashed");
        let hashed = copy_with_content_hash(&nested.to_string_lossy(), &out_dir.to_string_lossy()).unwrap();
        // SHA-1("abc") = a9993e364706816aba3e25717850c26c9cd0d89d
        assert!(hashed.ends_with("a9993e364706816aba3e25717850c26c9cd0d89d.txt"));
        assert_eq!(fs::read(&hashed).unwrap(), b"abc");
        let hashed_again = copy_with_content_hash(&nested.to_string_lossy(), &out_dir.to_string_lossy()).unwrap();
        assert_eq!(hashed, hashed_again);

        let moved = temp.path().join("moved.txt");
        assert!(move_path_no_overwrite(&nested.to_string_lossy(), &hashed).is_err());
        move_path_no_overwrite(&nested.to_string_lossy(), &moved.to_string_lossy()).unwrap();
        assert!(!nested.exists());
        assert_eq!(fs::read(&moved).unwrap(), b"abc");
    }

    #[tokio::test]
    async fn document_write_coordinator_guards_read_only_and_barriers() {
        let coord = DocumentWriteCoordinator::default();
        let epoch0 = coord.capture(1, "doc-1").unwrap();
        assert_eq!(epoch0, 0);

        let ok = coord.write(1, "doc-1", epoch0, || async { 42 }).await;
        assert_eq!(ok, Some(42));

        coord.set_read_only(1, "doc-1", true).await;
        assert!(coord.capture(1, "doc-1").is_none());
        assert!(coord.write(1, "doc-1", epoch0, || async { 1 }).await.is_none());

        coord.set_read_only(1, "doc-1", false).await;
        let epoch2 = coord.capture(1, "doc-1").unwrap();
        assert!(epoch2 > epoch0);

        let blocked_capture = coord
            .with_blocked_writes(1, &["doc-1".into()], || async {
                coord.capture(1, "doc-1")
            })
            .await;
        assert!(blocked_capture.is_none());
        // Pre-barrier epoch must be invalidated by the barrier.
        assert!(coord.write(1, "doc-1", epoch2, || async { 9 }).await.is_none());

        let epoch3 = coord.capture(1, "doc-1").unwrap();
        coord.forget(1, "doc-1");
        assert!(coord.capture(1, "doc-1").is_none());
        assert!(coord.write(1, "doc-1", epoch3, || async { 9 }).await.is_none());
    }
}
