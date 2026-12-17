use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, RwLock};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tempfile::NamedTempFile;

const PREF_SCHEMA_JSON: &str = include_str!("../../src/shared/preferences/schema.json");
const BUNDLED_PREFS_JSON: &str = include_str!("../../static/preference.json");

static PATTERN_CACHE: LazyLock<RwLock<HashMap<String, Option<Regex>>>> =
    LazyLock::new(|| RwLock::new(HashMap::new()));

fn matches_cached_pattern(pat: &str, text: &str) -> bool {
    if let Ok(guard) = PATTERN_CACHE.read() {
        if let Some(cached) = guard.get(pat) {
            return cached.as_ref().is_none_or(|re| re.is_match(text));
        }
    }
    let compiled = Regex::new(pat).ok();
    let matched = compiled.as_ref().is_none_or(|re| re.is_match(text));
    if let Ok(mut guard) = PATTERN_CACHE.write() {
        guard.insert(pat.to_string(), compiled);
    }
    matched
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum PreferenceUpdateResult {
    Persisted {
        preferences: Map<String, Value>,
    },
    Failed {
        reason: String,
    },
}

#[derive(Debug, Clone, Deserialize)]
struct SchemaRule {
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(rename = "enum")]
    enum_values: Option<Vec<Value>>,
    #[serde(rename = "const")]
    const_value: Option<Value>,
    minimum: Option<f64>,
    maximum: Option<f64>,
    pattern: Option<String>,
    items: Option<Box<SchemaRule>>,
    #[serde(rename = "anyOf")]
    any_of: Option<Vec<SchemaRule>>,
    default: Option<Value>,
}

fn accepts(value: &Value, rule: &SchemaRule) -> bool {
    if let Some(options) = &rule.any_of {
        return options.iter().any(|sub| accepts(value, sub));
    }
    if let Some(expected) = &rule.const_value {
        return value == expected;
    }
    if let Some(allowed) = &rule.enum_values {
        if !allowed.iter().any(|item| item == value) {
            return false;
        }
    }
    if let Some(kind) = &rule.kind {
        let type_ok = match kind.as_str() {
            "boolean" => value.is_boolean(),
            "number" | "integer" => value.is_number(),
            "string" => value.is_string(),
            "array" => value.is_array(),
            "object" => value.is_object(),
            _ => true,
        };
        if !type_ok {
            return false;
        }
    }
    if let Some(num) = value.as_f64() {
        if !num.is_finite() {
            return false;
        }
        if let Some(min) = rule.minimum {
            if num < min {
                return false;
            }
        }
        if let Some(max) = rule.maximum {
            if num > max {
                return false;
            }
        }
    }
    if let (Some(text), Some(pat)) = (value.as_str(), &rule.pattern) {
        if !matches_cached_pattern(pat, text) {
            return false;
        }
    }
    if let (Some(arr), Some(item_rule)) = (value.as_array(), &rule.items) {
        if !arr.iter().all(|item| accepts(item, item_rule)) {
            return false;
        }
    }
    true
}

fn build_defaults(rules: &HashMap<String, SchemaRule>, system_dark: bool) -> Map<String, Value> {
    let mut defaults = Map::new();
    for (key, rule) in rules {
        if let Some(def) = &rule.default {
            defaults.insert(key.clone(), def.clone());
        }
    }
    if let Ok(Value::Object(bundled)) = serde_json::from_str::<Value>(BUNDLED_PREFS_JSON) {
        for (k, v) in bundled {
            defaults.insert(k, v);
        }
    }
    defaults.insert("startUpAction".into(), Value::String("restoreAll".into()));
    defaults.insert("defaultDirectoryToOpen".into(), Value::String(String::new()));
    defaults.insert("restoreLayoutState".into(), Value::Bool(true));
    defaults.insert("restoreEditors".into(), Value::Bool(true));
    defaults.insert("restoreViewState".into(), Value::Bool(true));
    defaults.insert("language".into(), Value::String(String::new()));
    if system_dark {
        defaults.insert("theme".into(), Value::String("dark".into()));
    }
    defaults
}

pub fn should_use_dark_colors() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
        use windows::core::w;
        let mut data: u32 = 1;
        let mut size: u32 = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some(&mut data as *mut u32 as *mut std::ffi::c_void),
                Some(&mut size),
            )
        };
        if status.is_ok() {
            return data == 0;
        }
    }
    false
}

pub struct PreferencesStore {
    pathname: PathBuf,
    rules: HashMap<String, SchemaRule>,
    inner: RwLock<PreferencesInner>,
    pub has_preferences_file: bool,
    pub read_only: bool,
}

struct PreferencesInner {
    value: Map<String, Value>,
    raw: Map<String, Value>,
}

impl PreferencesStore {
    pub fn new(preferences_dir: &str) -> Self {
        let pathname = Path::new(preferences_dir).join("preferences.json");
        let rules: HashMap<String, SchemaRule> =
            serde_json::from_str(PREF_SCHEMA_JSON).unwrap_or_default();
        let has_preferences_file = pathname.exists();
        let mut value = build_defaults(&rules, should_use_dark_colors());
        let mut raw = Map::new();
        let mut read_only = false;

        match fs::read_to_string(&pathname) {
            Ok(content) => match serde_json::from_str::<Value>(&content) {
                Ok(Value::Object(obj)) => {
                    raw = obj.clone();
                    for (key, rule) in &rules {
                        if let Some(entry) = obj.get(key) {
                            if !entry.is_null() && accepts(entry, rule) {
                                value.insert(key.clone(), entry.clone());
                            }
                        }
                    }
                }
                _ => {
                    read_only = true;
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => {
                read_only = true;
            }
        }

        Self {
            pathname,
            rules,
            inner: RwLock::new(PreferencesInner { value, raw }),
            has_preferences_file,
            read_only,
        }
    }

    pub fn get_all(&self) -> Map<String, Value> {
        self.inner
            .read()
            .map(|g| g.value.clone())
            .unwrap_or_default()
    }

    pub fn get_item(&self, key: &str) -> Option<Value> {
        self.inner
            .read()
            .ok()
            .and_then(|g| g.value.get(key).cloned())
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        self.get_item(key)
            .and_then(|v| v.as_bool())
            .unwrap_or(default)
    }

    pub fn get_string(&self, key: &str, default: &str) -> String {
        self.get_item(key)
            .and_then(|v| v.as_str().map(|s| s.to_string()))
            .unwrap_or_else(|| default.to_string())
    }

    pub fn get_i64(&self, key: &str, default: i64) -> i64 {
        self.get_item(key)
            .and_then(|v| v.as_i64())
            .unwrap_or(default)
    }

    pub fn get_string_vec(&self, key: &str) -> Vec<String> {
        self.get_item(key)
            .and_then(|v| {
                v.as_array().map(|arr| {
                    arr.iter()
                        .filter_map(|item| item.as_str().map(|s| s.to_string()))
                        .collect()
                })
            })
            .unwrap_or_default()
    }

    pub fn get_preferred_eol(&self) -> &'static str {
        match self.get_string("endOfLine", "default").as_str() {
            "lf" => "lf",
            "crlf" => "crlf",
            _ if cfg!(windows) => "crlf",
            _ => "lf",
        }
    }

    pub fn update_patch(&self, patch: &Value) -> PreferenceUpdateResult {
        let Some(patch_obj) = patch.as_object() else {
            return PreferenceUpdateResult::Failed {
                reason: "invalid-data".into(),
            };
        };
        for (key, val) in patch_obj {
            let Some(rule) = self.rules.get(key) else {
                return PreferenceUpdateResult::Failed {
                    reason: "invalid-data".into(),
                };
            };
            if !accepts(val, rule) {
                return PreferenceUpdateResult::Failed {
                    reason: "invalid-data".into(),
                };
            }
        }
        if self.read_only {
            return PreferenceUpdateResult::Failed {
                reason: "storage-unavailable".into(),
            };
        }

        let mut guard = match self.inner.write() {
            Ok(g) => g,
            Err(_) => {
                return PreferenceUpdateResult::Failed {
                    reason: "storage-unavailable".into(),
                };
            }
        };

        let mut next = guard.value.clone();
        for (k, v) in patch_obj {
            next.insert(k.clone(), v.clone());
        }

        let mut disk_obj = guard.raw.clone();
        for (k, v) in &next {
            disk_obj.insert(k.clone(), v.clone());
        }

        if let Some(parent) = self.pathname.parent() {
            if fs::create_dir_all(parent).is_err() {
                return PreferenceUpdateResult::Failed {
                    reason: "storage-unavailable".into(),
                };
            }
        }

        let Ok(json_text) = serde_json::to_string_pretty(&Value::Object(disk_obj.clone())) else {
            return PreferenceUpdateResult::Failed {
                reason: "invalid-data".into(),
            };
        };

        if atomic_write_string(&self.pathname, &json_text).is_err() {
            return PreferenceUpdateResult::Failed {
                reason: "storage-unavailable".into(),
            };
        }

        guard.value = next.clone();
        guard.raw = disk_obj;
        PreferenceUpdateResult::Persisted { preferences: next }
    }
}

pub fn atomic_write_string(pathname: &Path, content: &str) -> std::io::Result<()> {
    let dir = pathname.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let mut temp = NamedTempFile::new_in(dir)?;
    use std::io::Write;
    temp.write_all(content.as_bytes())?;
    temp.as_file().sync_all()?;
    let delays = [50u64, 75, 50];
    let mut current = temp.into_temp_path();
    for (idx, delay) in delays.iter().enumerate() {
        match current.persist(pathname) {
            Ok(_) => return Ok(()),
            Err(err) if idx < delays.len() => {
                current = err.path;
                let _ = idx;
                std::thread::sleep(std::time::Duration::from_millis(*delay));
            }
            Err(err) => return Err(err.error),
        }
    }
    current.persist(pathname).map(|_| ()).map_err(|e| e.error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn schema_accepts_enforces_types_ranges_enums_patterns_and_any_of() {
        let num_rule = SchemaRule {
            kind: Some("number".into()),
            enum_values: None,
            const_value: None,
            minimum: Some(0.5),
            maximum: Some(2.0),
            pattern: None,
            items: None,
            any_of: None,
            default: None,
        };
        assert!(accepts(&json!(1.25), &num_rule));
        assert!(!accepts(&json!(0.4), &num_rule));
        assert!(!accepts(&json!(2.5), &num_rule));
        assert!(!accepts(&json!("1.0"), &num_rule));

        let arr_rule = SchemaRule {
            kind: Some("array".into()),
            enum_values: None,
            const_value: None,
            minimum: None,
            maximum: None,
            pattern: None,
            items: Some(Box::new(SchemaRule {
                kind: Some("string".into()),
                enum_values: None,
                const_value: None,
                minimum: None,
                maximum: None,
                pattern: Some("^a".into()),
                items: None,
                any_of: None,
                default: None,
            })),
            any_of: None,
            default: None,
        };
        assert!(accepts(&json!(["alpha", "arc"]), &arr_rule));
        assert!(!accepts(&json!(["alpha", "beta"]), &arr_rule));
        assert!(!accepts(&json!([1]), &arr_rule));

        let any_rule = SchemaRule {
            kind: None,
            enum_values: None,
            const_value: None,
            minimum: None,
            maximum: None,
            pattern: None,
            items: None,
            any_of: Some(vec![
                SchemaRule {
                    kind: None,
                    enum_values: None,
                    const_value: Some(json!("auto")),
                    minimum: None,
                    maximum: None,
                    pattern: None,
                    items: None,
                    any_of: None,
                    default: None,
                },
                SchemaRule {
                    kind: Some("integer".into()),
                    enum_values: None,
                    const_value: None,
                    minimum: Some(1.0),
                    maximum: Some(10.0),
                    pattern: None,
                    items: None,
                    any_of: None,
                    default: None,
                },
            ]),
            default: None,
        };
        assert!(accepts(&json!("auto"), &any_rule));
        assert!(accepts(&json!(5), &any_rule));
        assert!(!accepts(&json!(20), &any_rule));
    }

    #[test]
    fn preferences_store_validates_persists_and_preserves_unknown_keys() {
        let temp = tempfile::tempdir().unwrap();
        let pref_dir = temp.path().to_string_lossy().into_owned();

        let store = PreferencesStore::new(&pref_dir);
        assert!(!store.has_preferences_file);
        assert!(!store.read_only);
        assert!(!store.get_bool("autoSave", true));

        assert!(matches!(
            store.update_patch(&json!({ "unknownKey": 1 })),
            PreferenceUpdateResult::Failed { ref reason } if reason == "invalid-data"
        ));
        assert!(matches!(
            store.update_patch(&json!({ "zoom": 9.0 })),
            PreferenceUpdateResult::Failed { ref reason } if reason == "invalid-data"
        ));

        let res = store.update_patch(&json!({
            "autoSave": true,
            "zoom": 1.25,
            "endOfLine": "lf",
            "treePathExcludePatterns": ["*.log"]
        }));
        assert!(matches!(res, PreferenceUpdateResult::Persisted { .. }));
        assert_eq!(store.get_preferred_eol(), "lf");
        assert_eq!(store.get_string_vec("treePathExcludePatterns"), vec!["*.log"]);

        let reloaded = PreferencesStore::new(&pref_dir);
        assert!(reloaded.has_preferences_file);
        assert!(reloaded.get_bool("autoSave", false));
        assert_eq!(reloaded.get_preferred_eol(), "lf");

        // Invalid JSON on disk must make the store read-only and block writes.
        fs::write(temp.path().join("preferences.json"), "{invalid json").unwrap();
        let corrupt = PreferencesStore::new(&pref_dir);
        assert!(corrupt.read_only);
        assert!(matches!(
            corrupt.update_patch(&json!({ "autoSave": false })),
            PreferenceUpdateResult::Failed { ref reason } if reason == "storage-unavailable"
        ));
    }
}
