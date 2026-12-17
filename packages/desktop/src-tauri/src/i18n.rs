use std::sync::{LazyLock, OnceLock, RwLock};
use serde_json::Value;

pub const SUPPORTED_LANGUAGES: &[&str] = &["en", "zh-CN"];

const EN_LOCALE_RAW: &str = include_str!("../../static/locales/en.json");
const ZH_CN_LOCALE_RAW: &str = include_str!("../../static/locales/zh-CN.json");

static EN_LOCALE: OnceLock<Value> = OnceLock::new();
static ZH_CN_LOCALE: OnceLock<Value> = OnceLock::new();

static CURRENT_LANGUAGE: LazyLock<RwLock<String>> =
    LazyLock::new(|| RwLock::new("en".to_string()));

fn locale_root(language: &str) -> Option<&'static Value> {
    match language {
        "en" => Some(EN_LOCALE.get_or_init(|| {
            serde_json::from_str(EN_LOCALE_RAW)
                .unwrap_or_else(|_| Value::Object(serde_json::Map::new()))
        })),
        "zh-CN" => Some(ZH_CN_LOCALE.get_or_init(|| {
            serde_json::from_str(ZH_CN_LOCALE_RAW)
                .unwrap_or_else(|_| Value::Object(serde_json::Map::new()))
        })),
        _ => None,
    }
}

fn lookup_key<'a>(root: &'a Value, key: &str) -> Option<&'a str> {
    let mut probe = root;
    for segment in key.split('.') {
        probe = probe.as_object()?.get(segment)?;
    }
    probe.as_str()
}

pub fn get_supported_languages() -> Vec<String> {
    SUPPORTED_LANGUAGES.iter().map(|s| (*s).to_string()).collect()
}

pub fn is_language_supported(language: &str) -> bool {
    SUPPORTED_LANGUAGES.contains(&language)
}

pub fn match_supported_language(locale: &str) -> Option<String> {
    let trimmed = locale.trim();
    if trimmed.is_empty() {
        return None;
    }
    if is_language_supported(trimmed) {
        return Some(trimmed.to_string());
    }
    let normalized = trimmed.replace('_', "-");
    if is_language_supported(&normalized) {
        return Some(normalized);
    }
    let primary = normalized.split('-').next()?.to_lowercase();
    if primary == "zh" {
        return Some("zh-CN".to_string());
    }
    if primary == "en" {
        return Some("en".to_string());
    }
    None
}

pub fn load_translations(language: &str) -> Value {
    if let Some(val) = locale_root(language) {
        return val.clone();
    }
    if let Some(matched) = match_supported_language(language) {
        if let Some(val) = locale_root(&matched) {
            return val.clone();
        }
    }
    locale_root("en")
        .cloned()
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()))
}

pub fn set_language(language: &str) {
    let target = if is_language_supported(language) {
        language.to_string()
    } else {
        match_supported_language(language).unwrap_or_else(|| "en".to_string())
    };
    let mut guard = CURRENT_LANGUAGE
        .write()
        .unwrap_or_else(|e| e.into_inner());
    *guard = target;
}

pub fn get_current_language() -> String {
    CURRENT_LANGUAGE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

pub fn t(key: &str) -> String {
    t_with(key, &[])
}

pub fn t_with(key: &str, params: &[(&str, &str)]) -> String {
    let lang = get_current_language();
    t_for_language(&lang, key, params)
}

fn t_for_language(lang: &str, key: &str, params: &[(&str, &str)]) -> String {
    let template = locale_root(lang)
        .and_then(|root| lookup_key(root, key))
        .or_else(|| {
            if lang != "en" {
                locale_root("en").and_then(|root| lookup_key(root, key))
            } else {
                None
            }
        });
    let Some(template) = template else {
        return key.to_string();
    };
    let mut out = template.to_string();
    for (param, value) in params {
        out = out.replace(&format!("{{{param}}}"), value);
    }
    out
}

pub fn get_system_locale() -> String {
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::GetUserDefaultLocaleName;
        let mut buf = [0u16; 85];
        let len = unsafe { GetUserDefaultLocaleName(&mut buf) };
        if len > 1 {
            return String::from_utf16_lossy(&buf[..(len as usize - 1)]);
        }
    }
    std::env::var("LANG").unwrap_or_else(|_| "en".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_languages_are_en_and_zh_cn_only() {
        assert_eq!(SUPPORTED_LANGUAGES, &["en", "zh-CN"]);
        assert!(is_language_supported("en"));
        assert!(is_language_supported("zh-CN"));
        assert!(!is_language_supported("zh-TW"));
        assert!(!is_language_supported("de"));
        assert!(!is_language_supported("ja"));
    }

    #[test]
    fn match_supported_language_maps_all_zh_variants_to_zh_cn() {
        for tag in ["zh", "zh-CN", "zh-TW", "zh_HK", "zh-MO", "zh-Hant", "zh-SG", "zh-Hans"] {
            assert_eq!(
                match_supported_language(tag).as_deref(),
                Some("zh-CN"),
                "failed for {tag}"
            );
        }
        assert_eq!(match_supported_language("en-US").as_deref(), Some("en"));
        assert_eq!(match_supported_language("en_GB").as_deref(), Some("en"));
        assert_eq!(match_supported_language("de-DE"), None);
        assert_eq!(match_supported_language("fr"), None);
        assert_eq!(match_supported_language("   "), None);
    }

    #[test]
    fn missing_key_in_zh_cn_falls_back_to_en_then_raw_key() {
        // Verify a real key resolves in both locales and unknown keys return raw key.
        let en_save = t_for_language("en", "dialog.save", &[]);
        assert_ne!(en_save, "dialog.save");
        let zh_save = t_for_language("zh-CN", "dialog.save", &[]);
        assert_ne!(zh_save, "dialog.save");

        // Any key present in en but missing in zh-CN must fall back to en;
        // verify helper behavior directly on synthetic trees too.
        let en_val = serde_json::json!({ "a": { "onlyEn": "English {x}" } });
        let zh_val = serde_json::json!({ "a": {} });
        assert_eq!(lookup_key(&zh_val, "a.onlyEn"), None);
        assert_eq!(lookup_key(&en_val, "a.onlyEn"), Some("English {x}"));

        // If en has any key missing from zh-CN, t_for_language("zh-CN", ...) must equal en.
        fn find_missing_key(en: &Value, zh: &Value, prefix: String) -> Option<String> {
            let en_obj = en.as_object()?;
            let zh_obj = zh.as_object();
            for (k, v) in en_obj {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                match v {
                    Value::String(_) => {
                        if zh_obj.and_then(|o| o.get(k)).and_then(|v| v.as_str()).is_none() {
                            return Some(path);
                        }
                    }
                    Value::Object(_) => {
                        let sub_zh = zh_obj
                            .and_then(|o| o.get(k))
                            .unwrap_or(&Value::Null);
                        if let Some(found) = find_missing_key(v, sub_zh, path) {
                            return Some(found);
                        }
                    }
                    _ => {}
                }
            }
            None
        }
        if let Some(missing_key) = find_missing_key(
            locale_root("en").unwrap(),
            locale_root("zh-CN").unwrap(),
            String::new(),
        ) {
            assert_eq!(
                t_for_language("zh-CN", &missing_key, &[]),
                t_for_language("en", &missing_key, &[])
            );
        }

        assert_eq!(
            t_for_language("zh-CN", "nonexistent.translation.key", &[]),
            "nonexistent.translation.key"
        );
    }
}
