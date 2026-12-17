use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use serde::{Deserialize, Serialize};
use crate::filesystem::{is_directory, is_file, relocate_path};
use crate::lock_unpoisoned;
use crate::preferences::atomic_write_string;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentDocument {
    pub pathname: String,
    pub is_directory: bool,
}

const VOLUME_CONTAINERS: &[&str] = &["/Volumes", "/media", "/run/media", "/mnt"];

fn is_volume_root_path(pathname: &str) -> bool {
    let p = Path::new(pathname);
    if let Some(parent) = p.parent() {
        let ps = parent.to_string_lossy();
        if VOLUME_CONTAINERS.iter().any(|c| *c == ps) {
            return true;
        }
        if let Some(gp) = parent.parent() {
            let gps = gp.to_string_lossy();
            if VOLUME_CONTAINERS.iter().any(|c| *c == gps) {
                return true;
            }
        }
    }
    false
}

pub struct RecentDocumentsStore {
    storage_path: PathBuf,
    cache: Mutex<Option<Vec<RecentDocument>>>,
}

impl RecentDocumentsStore {
    pub fn new(user_data_path: &str) -> Self {
        Self {
            storage_path: Path::new(user_data_path).join("recently-used-documents.json"),
            cache: Mutex::new(None),
        }
    }

    fn read_paths(&self) -> Vec<String> {
        if !self.storage_path.is_file() {
            return Vec::new();
        }
        fs::read_to_string(&self.storage_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default()
    }

    fn write_paths(&self, paths: &[String]) {
        if let Ok(json) = serde_json::to_string(paths) {
            let _ = atomic_write_string(&self.storage_path, &json);
        }
    }

    fn prune(&self) -> (Vec<RecentDocument>, Vec<String>, bool) {
        let paths = self.read_paths();
        let mut documents = Vec::new();
        let mut kept_paths = Vec::new();
        let mut seen = HashSet::new();
        let mut changed = false;

        for pathname in paths {
            if pathname.is_empty() || !seen.insert(pathname.clone()) {
                changed = true;
                continue;
            }
            let p = Path::new(&pathname);
            if is_file(&pathname) {
                documents.push(RecentDocument {
                    pathname: pathname.clone(),
                    is_directory: false,
                });
                kept_paths.push(pathname);
            } else if is_directory(&pathname) {
                documents.push(RecentDocument {
                    pathname: pathname.clone(),
                    is_directory: true,
                });
                kept_paths.push(pathname);
            } else if p
                .parent()
                .map(|par| !is_directory(&par.to_string_lossy()))
                .unwrap_or(true)
                || is_volume_root_path(&pathname)
            {
                kept_paths.push(pathname);
            } else {
                changed = true;
            }
        }

        (documents, kept_paths, changed)
    }

    pub fn read(&self) -> Vec<RecentDocument> {
        if let Some(cached) = lock_unpoisoned(&self.cache).as_ref() {
            return cached.clone();
        }
        let (documents, kept_paths, changed) = self.prune();
        if changed {
            self.write_paths(&kept_paths);
        }
        *lock_unpoisoned(&self.cache) = Some(documents.clone());
        documents
    }

    pub fn add(&self, pathname: &str) -> Vec<RecentDocument> {
        let (documents, kept_paths, _) = self.prune();
        if kept_paths.first().map(|s| s.as_str()) != Some(pathname) {
            let mut next = vec![pathname.to_string()];
            for p in kept_paths {
                if p != pathname {
                    next.push(p);
                }
            }
            self.write_paths(&next);
        }

        let result = if is_file(pathname) || is_directory(pathname) {
            let is_dir = is_directory(pathname);
            let mut out = vec![RecentDocument {
                pathname: pathname.to_string(),
                is_directory: is_dir,
            }];
            for doc in documents {
                if doc.pathname != pathname {
                    out.push(doc);
                }
            }
            out
        } else {
            documents
        };
        *lock_unpoisoned(&self.cache) = Some(result.clone());
        result
    }

    pub fn remove(&self, pathname: &str) -> Vec<RecentDocument> {
        let (documents, kept_paths, _) = self.prune();
        let next: Vec<String> = kept_paths.into_iter().filter(|p| p != pathname).collect();
        self.write_paths(&next);
        let result: Vec<RecentDocument> = documents
            .into_iter()
            .filter(|d| d.pathname != pathname)
            .collect();
        *lock_unpoisoned(&self.cache) = Some(result.clone());
        result
    }

    pub fn relocate(&self, old_path: &str, new_path: &str) -> Vec<RecentDocument> {
        let paths: Vec<String> = self
            .read_paths()
            .into_iter()
            .map(|p| relocate_path(&p, old_path, new_path).unwrap_or(p))
            .collect();
        self.write_paths(&paths);
        *lock_unpoisoned(&self.cache) = None;
        self.read()
    }

    pub fn clear(&self) {
        self.write_paths(&[]);
        *lock_unpoisoned(&self.cache) = Some(Vec::new());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filesystem::relocate_path_inner;

    #[test]
    fn relocate_handles_windows_case_and_separator_differences() {
        let relocated = relocate_path_inner(
            r"c:\Users\Alice\Docs\sub\Note.md",
            "C:/users/alice/docs",
            r"D:\Archive",
            true,
        );
        assert_eq!(
            relocated.as_deref().map(|s| s.replace('\\', "/")),
            Some("D:/Archive/sub/Note.md".to_string())
        );

        let unrelated = relocate_path_inner(
            r"C:\Users\Alice\Docs2\Note.md",
            r"C:\Users\Alice\Docs",
            r"D:\Archive",
            true,
        );
        assert!(unrelated.is_none());
    }

    #[test]
    fn recent_documents_relocate_updates_disk_and_invalidates_cache() {
        let temp = tempfile::tempdir().unwrap();
        let old_dir = temp.path().join("OldDir");
        let new_dir = temp.path().join("NewDir");
        let old_file = old_dir.join("note.md");
        let new_file = new_dir.join("note.md");
        fs::create_dir_all(&old_dir).unwrap();
        fs::write(&old_file, b"# hi").unwrap();

        let store = RecentDocumentsStore::new(&temp.path().to_string_lossy());
        let old_str = old_file.to_string_lossy().into_owned();
        store.add(&old_str);
        assert_eq!(store.read().len(), 1);

        // Move folder on disk, then relocate with mixed slashes / case on Windows.
        fs::rename(&old_dir, &new_dir).unwrap();
        let old_query = old_dir.to_string_lossy().replace('\\', "/");
        let old_query = if cfg!(windows) {
            old_query.to_lowercase()
        } else {
            old_query
        };
        let relocated = store.relocate(&old_query, &new_dir.to_string_lossy());
        assert_eq!(relocated.len(), 1);
        assert!(crate::filesystem::is_same_path(
            &relocated[0].pathname,
            &new_file.to_string_lossy()
        ));
    }
}
