use std::fs;
use std::path::{Path, PathBuf};
use std::sync::RwLock;
use chrono::Utc;
use serde_json::{Map, Value};
use crate::preferences::atomic_write_string;

pub struct DataCenterStore {
    pathname: PathBuf,
    read_only: bool,
    inner: RwLock<Map<String, Value>>,
}

impl DataCenterStore {
    pub fn new(data_center_dir: &str, user_data_dir: &str) -> Self {
        let pathname = Path::new(data_center_dir).join("dataCenter.json");
        let screenshot_dir = Path::new(user_data_dir).join("screenshot");
        let image_dir = Path::new(user_data_dir).join("images");

        let mut defaults = Map::new();
        defaults.insert(
            "imageFolderPath".into(),
            Value::String(image_dir.to_string_lossy().to_string()),
        );
        defaults.insert(
            "screenshotFolderPath".into(),
            Value::String(screenshot_dir.to_string_lossy().to_string()),
        );
        defaults.insert("webImages".into(), Value::Array(Vec::new()));
        defaults.insert("cloudImages".into(), Value::Array(Vec::new()));
        defaults.insert("currentUploader".into(), Value::String("picgo".into()));

        let exists = pathname.exists();
        let mut read_only = false;

        if exists {
            match fs::read_to_string(&pathname) {
                Ok(text) => match serde_json::from_str::<Value>(&text) {
                    Ok(Value::Object(obj)) => {
                        for (k, v) in obj {
                            defaults.insert(k, v);
                        }
                        if matches!(
                            defaults.get("currentUploader").and_then(|v| v.as_str()),
                            Some("none" | "github")
                        ) {
                            defaults.insert("currentUploader".into(), Value::String("picgo".into()));
                        }
                    }
                    _ => read_only = true,
                },
                Err(_) => read_only = true,
            }
        } else {
            let _ = fs::create_dir_all(&screenshot_dir);
            if let Ok(json_text) = serde_json::to_string_pretty(&Value::Object(defaults.clone())) {
                let _ = atomic_write_string(&pathname, &json_text);
            }
        }

        Self {
            pathname,
            read_only,
            inner: RwLock::new(defaults),
        }
    }

    pub fn get_all(&self) -> Map<String, Value> {
        self.inner.read().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn get_item(&self, key: &str) -> Option<Value> {
        self.inner.read().ok().and_then(|g| g.get(key).cloned())
    }

    pub fn set_items(&self, patch: &Map<String, Value>) -> Map<String, Value> {
        if self.read_only {
            return Map::new();
        }
        let mut guard = match self.inner.write() {
            Ok(g) => g,
            Err(_) => return Map::new(),
        };
        let mut changed = Map::new();
        for (k, v) in patch {
            if k == "screenshotFolderPath" {
                if let Some(dir) = v.as_str() {
                    let _ = fs::create_dir_all(dir);
                }
            }
            guard.insert(k.clone(), v.clone());
            changed.insert(k.clone(), v.clone());
        }
        if let Ok(json_text) = serde_json::to_string_pretty(&Value::Object(guard.clone())) {
            let _ = atomic_write_string(&self.pathname, &json_text);
        }
        changed
    }

    pub fn add_image(&self, key: &str, url: &str) {
        if self.read_only {
            return;
        }
        let mut guard = match self.inner.write() {
            Ok(g) => g,
            Err(_) => return,
        };
        let now = Utc::now().timestamp_millis();
        let list = guard
            .entry(key.to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Some(arr) = list.as_array_mut() {
            if let Some(existing) = arr
                .iter_mut()
                .find(|entry| entry.get("url").and_then(|u| u.as_str()) == Some(url))
            {
                if let Some(obj) = existing.as_object_mut() {
                    obj.insert("timeStamp".into(), Value::Number(now.into()));
                }
            } else {
                let mut item = Map::new();
                item.insert("url".into(), Value::String(url.to_string()));
                item.insert("timeStamp".into(), Value::Number(now.into()));
                arr.push(Value::Object(item));
            }
        }
        if let Ok(json_text) = serde_json::to_string_pretty(&Value::Object(guard.clone())) {
            let _ = atomic_write_string(&self.pathname, &json_text);
        }
    }
}
