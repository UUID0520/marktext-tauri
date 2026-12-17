use crate::filesystem::{clean_path_string, contains_path, content_sha256_str, resolve_absolute_path};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRoot {
    pub key: String,
    pub pathname: String,
    pub watch_token: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRootsSnapshot {
    pub revision: u64,
    pub roots: Vec<ProjectRoot>,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_key: Option<String>,
}

pub fn resolve_existing_path(pathname: &str) -> String {
    match fs::canonicalize(pathname) {
        Ok(p) => clean_path_string(&p),
        Err(_) => clean_path_string(&resolve_absolute_path(pathname)),
    }
}

fn resolve_unavailable_root(pathname: &str) -> String {
    let mut parts: Vec<std::ffi::OsString> = Vec::new();
    let mut current = resolve_absolute_path(pathname);
    loop {
        if let Ok(real) = fs::canonicalize(&current) {
            let mut out = real;
            for part in parts {
                out.push(part);
            }
            return clean_path_string(&out);
        }
        let Some(parent) = current.parent().map(|p| p.to_path_buf()) else {
            return clean_path_string(&resolve_absolute_path(pathname));
        };
        if parent == current {
            return clean_path_string(&resolve_absolute_path(pathname));
        }
        if let Some(name) = current.file_name() {
            parts.insert(0, name.to_os_string());
        }
        current = parent;
    }
}

pub fn resolve_root(pathname: &str) -> Result<String, String> {
    let resolved = fs::canonicalize(pathname).map_err(|e| e.to_string())?;
    let meta = fs::metadata(&resolved).map_err(|e| e.to_string())?;
    if !meta.is_dir() {
        return Err("Not a directory".to_string());
    }
    fs::read_dir(&resolved).map_err(|e| e.to_string())?;
    Ok(clean_path_string(&resolved))
}

#[derive(Default)]
pub struct ProjectRoots {
    pub roots: Vec<ProjectRoot>,
    revision: u64,
    restored_tokens: HashSet<String>,
}

impl ProjectRoots {
    pub fn snapshot(&self) -> ProjectRootsSnapshot {
        ProjectRootsSnapshot {
            revision: self.revision,
            roots: self.roots.clone(),
            reason: "restore".to_string(),
            target_key: None,
        }
    }

    fn build_event(&mut self, reason: &str, target_key: Option<&str>) -> ProjectRootsSnapshot {
        self.revision += 1;
        ProjectRootsSnapshot {
            revision: self.revision,
            roots: self.roots.clone(),
            reason: reason.to_string(),
            target_key: target_key.map(|s| s.to_string()),
        }
    }

    pub fn add(&mut self, pathname: &str, replace: bool) -> Result<(ProjectRootsSnapshot, Option<ProjectRoot>, Vec<String>), String> {
        let resolved = resolve_root(pathname)?;
        if !replace {
            if let Some(dup) = self.roots.iter().find(|r| r.key == resolved) {
                let key = dup.key.clone();
                let snap = self.build_event("reveal", Some(&key));
                return Ok((snap, None, Vec::new()));
            }
            if self
                .roots
                .iter()
                .any(|r| contains_path(&r.key, &resolved) || contains_path(&resolved, &r.key))
            {
                return Err("overlap".to_string());
            }
        }
        let prev_paths: Vec<String> = if replace {
            let p = self.roots.iter().map(|r| r.pathname.clone()).collect();
            self.roots.clear();
            self.restored_tokens.clear();
            p
        } else {
            Vec::new()
        };
        let root = ProjectRoot {
            key: resolved.clone(),
            pathname: clean_path_string(&resolve_absolute_path(pathname)),
            watch_token: Uuid::new_v4().to_string(),
            status: "loading".to_string(),
            error: None,
        };
        self.roots.push(root.clone());
        let reason = if replace { "replace" } else { "add" };
        let snap = self.build_event(reason, Some(&resolved));
        Ok((snap, Some(root), prev_paths))
    }

    pub fn remove(&mut self, key: &str) -> Option<(ProjectRootsSnapshot, ProjectRoot)> {
        let idx = self.roots.iter().position(|r| r.key == key)?;
        let removed = self.roots.remove(idx);
        self.restored_tokens.remove(&removed.watch_token);
        let snap = self.build_event("remove", Some(key));
        Some((snap, removed))
    }

    pub fn retry(&mut self, key: &str) -> Option<(ProjectRootsSnapshot, Option<ProjectRoot>, String)> {
        let idx = self.roots.iter().position(|r| r.key == key)?;
        let old_pathname = self.roots[idx].pathname.clone();
        let new_token = Uuid::new_v4().to_string();
        self.roots[idx].watch_token = new_token.clone();
        match resolve_root(&old_pathname) {
            Ok(resolved) if resolved == self.roots[idx].key => {
                self.roots[idx].status = "loading".to_string();
                self.roots[idx].error = None;
                let watch_root = self.roots[idx].clone();
                let snap = self.build_event("status", Some(key));
                Some((snap, Some(watch_root), old_pathname))
            }
            Ok(_) => {
                self.roots[idx].status = "unavailable".to_string();
                self.roots[idx].error = Some("Folder location changed".to_string());
                let snap = self.build_event("status", Some(key));
                Some((snap, None, old_pathname))
            }
            Err(err) => {
                self.roots[idx].status = "unavailable".to_string();
                self.roots[idx].error = Some(err);
                let snap = self.build_event("status", Some(key));
                Some((snap, None, old_pathname))
            }
        }
    }

    pub fn set_status(
        &mut self,
        key: &str,
        token: &str,
        status: &str,
        error: Option<String>,
    ) -> Option<ProjectRootsSnapshot> {
        let root = self
            .roots
            .iter_mut()
            .find(|r| r.key == key && r.watch_token == token)?;
        root.status = status.to_string();
        root.error = error;
        Some(self.build_event("status", Some(key)))
    }

    pub fn restore(&mut self, pathnames: &[String]) -> ProjectRootsSnapshot {
        self.roots.clear();
        self.restored_tokens.clear();
        for raw in pathnames {
            let pathname = clean_path_string(&resolve_absolute_path(raw));
            let (key, error) = match resolve_root(&pathname) {
                Ok(k) => (k, None),
                Err(err) => (resolve_unavailable_root(&pathname), Some(err)),
            };
            if self
                .roots
                .iter()
                .any(|r| contains_path(&r.key, &key) || contains_path(&key, &r.key))
            {
                continue;
            }
            let watch_token = Uuid::new_v4().to_string();
            let status = if error.is_some() {
                "unavailable"
            } else {
                "loading"
            };
            if status == "loading" {
                self.restored_tokens.insert(watch_token.clone());
            }
            self.roots.push(ProjectRoot {
                key,
                pathname,
                watch_token,
                status: status.to_string(),
                error,
            });
        }
        self.build_event("restore", None)
    }

    pub fn take_restored_to_watch(&mut self) -> Vec<ProjectRoot> {
        let mut to_watch = Vec::new();
        for root in &self.roots {
            if self.restored_tokens.remove(&root.watch_token) {
                to_watch.push(root.clone());
            }
        }
        to_watch
    }
}

pub fn file_location_key(canonical_path: &str) -> String {
    content_sha256_str(canonical_path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_reveal_overlap_replace_status_remove_and_retry() {
        let temp = tempfile::tempdir().unwrap();
        let root_a = temp.path().join("rootA");
        let child_a = root_a.join("nested");
        let root_b = temp.path().join("rootB");
        let file_a = temp.path().join("note.md");
        fs::create_dir_all(&child_a).unwrap();
        fs::create_dir_all(&root_b).unwrap();
        fs::write(&file_a, b"hi").unwrap();

        let mut pr = ProjectRoots::default();
        assert!(pr.add(&file_a.to_string_lossy(), false).is_err());

        let (snap1, added1, prev1) = pr.add(&root_a.to_string_lossy(), false).unwrap();
        assert_eq!(snap1.reason, "add");
        assert!(prev1.is_empty());
        let r1 = added1.unwrap();
        assert_eq!(r1.status, "loading");

        // Adding the same folder reveals it without spawning a duplicate watch.
        let (snap_dup, added_dup, _) = pr.add(&root_a.to_string_lossy(), false).unwrap();
        assert_eq!(snap_dup.reason, "reveal");
        assert!(added_dup.is_none());

        // Overlapping child or parent must fail when replace = false.
        assert_eq!(
            pr.add(&child_a.to_string_lossy(), false).unwrap_err(),
            "overlap"
        );
        assert_eq!(
            pr.add(&temp.path().to_string_lossy(), false).unwrap_err(),
            "overlap"
        );

        // set_status ignores mismatched watch tokens and accepts matching ones.
        assert!(pr.set_status(&r1.key, "wrong-token", "ready", None).is_none());
        let ready_snap = pr.set_status(&r1.key, &r1.watch_token, "ready", None).unwrap();
        assert_eq!(ready_snap.roots[0].status, "ready");

        // Replace clears previous roots and returns their paths.
        let (snap_rep, added_rep, prev_paths) = pr.add(&root_b.to_string_lossy(), true).unwrap();
        assert_eq!(snap_rep.reason, "replace");
        assert_eq!(prev_paths.len(), 1);
        let r2 = added_rep.unwrap();

        let (retry_snap, watch_root, _) = pr.retry(&r2.key).unwrap();
        assert_eq!(retry_snap.reason, "status");
        assert!(watch_root.is_some());

        let (rem_snap, removed) = pr.remove(&r2.key).unwrap();
        assert_eq!(rem_snap.reason, "remove");
        assert!(rem_snap.roots.is_empty());
        assert_eq!(removed.key, r2.key);
    }

    #[test]
    fn restore_deduplicates_marks_missing_unavailable_and_yields_watch_tokens_once() {
        let temp = tempfile::tempdir().unwrap();
        let dir1 = temp.path().join("ok");
        let sub1 = dir1.join("sub");
        let missing = temp.path().join("missing");
        fs::create_dir_all(&sub1).unwrap();

        let mut pr = ProjectRoots::default();
        let snap = pr.restore(&[
            dir1.to_string_lossy().into_owned(),
            sub1.to_string_lossy().into_owned(),
            missing.to_string_lossy().into_owned(),
        ]);
        assert_eq!(snap.reason, "restore");
        assert_eq!(snap.roots.len(), 2);
        assert_eq!(snap.roots[0].status, "loading");
        assert_eq!(snap.roots[1].status, "unavailable");

        let to_watch = pr.take_restored_to_watch();
        assert_eq!(to_watch.len(), 1);
        assert_eq!(to_watch[0].key, snap.roots[0].key);
        assert!(pr.take_restored_to_watch().is_empty());
    }
}
