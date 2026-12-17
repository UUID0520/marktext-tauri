use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use crate::lock_unpoisoned;
use crate::preferences::atomic_write_string;

struct SpellcheckState {
    enabled: bool,
    language: String,
    custom_words: Vec<String>,
    dictionary_path: PathBuf,
}

pub struct SpellcheckerManager {
    state: Mutex<SpellcheckState>,
}

impl SpellcheckerManager {
    pub fn new(user_data_path: &str, enabled: bool, language: String) -> Self {
        let dictionary_path = Path::new(user_data_path).join("custom-dictionary.json");
        let custom_words = fs::read_to_string(&dictionary_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default();
        Self {
            state: Mutex::new(SpellcheckState {
                enabled,
                language,
                custom_words,
                dictionary_path,
            }),
        }
    }

    pub fn is_enabled(&self) -> bool {
        lock_unpoisoned(&self.state).enabled
    }

    pub fn set_enabled(&self, enabled: bool) {
        lock_unpoisoned(&self.state).enabled = enabled;
    }

    pub fn current_language(&self) -> String {
        lock_unpoisoned(&self.state).language.clone()
    }

    pub fn switch_language(&self, lang: &str) -> Result<bool, String> {
        let trimmed = lang.trim();
        if trimmed.is_empty() {
            return Err("Expected non-empty language for spell checker.".into());
        }
        #[cfg(windows)]
        {
            if !is_language_supported_windows(trimmed) {
                return Err(format!("Spellcheck dictionary not available for {}", trimmed));
            }
        }
        lock_unpoisoned(&self.state).language = trimmed.to_string();
        Ok(true)
    }

    pub fn get_available_dictionaries(&self) -> Vec<String> {
        #[cfg(windows)]
        {
            list_windows_dictionaries()
        }
        #[cfg(not(windows))]
        {
            vec!["en-US".to_string()]
        }
    }

    pub fn get_custom_dictionary_words(&self) -> Vec<String> {
        lock_unpoisoned(&self.state).custom_words.clone()
    }

    pub fn add_word(&self, word: &str) -> Result<bool, String> {
        let trimmed = word.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        let lang = {
            let mut guard = lock_unpoisoned(&self.state);
            if !guard.custom_words.iter().any(|w| w == trimmed) {
                guard.custom_words.push(trimmed.to_string());
                let json = serde_json::to_string_pretty(&guard.custom_words)
                    .map_err(|e| e.to_string())?;
                atomic_write_string(&guard.dictionary_path, &json).map_err(|e| e.to_string())?;
            }
            guard.language.clone()
        };
        #[cfg(windows)]
        {
            let _ = add_word_windows(&lang, trimmed);
        }
        #[cfg(not(windows))]
        let _ = lang;
        Ok(true)
    }

    pub fn remove_word(&self, word: &str) -> Result<bool, String> {
        let mut guard = lock_unpoisoned(&self.state);
        let before = guard.custom_words.len();
        guard.custom_words.retain(|w| w != word);
        if guard.custom_words.len() != before {
            let json = serde_json::to_string_pretty(&guard.custom_words)
                .map_err(|e| e.to_string())?;
            atomic_write_string(&guard.dictionary_path, &json).map_err(|e| e.to_string())?;
        }
        Ok(true)
    }

    /// Returns `(is_misspelled, suggestions)` for the queried word.
    pub fn check_word(&self, word: &str) -> (bool, Vec<String>) {
        let trimmed = word.trim();
        if trimmed.is_empty() {
            return (false, Vec::new());
        }
        let (enabled, language, custom_words) = {
            let guard = lock_unpoisoned(&self.state);
            (guard.enabled, guard.language.clone(), guard.custom_words.clone())
        };
        if !enabled {
            return (false, Vec::new());
        }
        let custom_set: HashSet<&str> = custom_words.iter().map(|s| s.as_str()).collect();
        if custom_set.contains(trimmed) {
            return (false, Vec::new());
        }
        #[cfg(windows)]
        {
            let lang = if language.is_empty() {
                "en-US"
            } else {
                &language
            };
            check_word_windows(lang, trimmed, &custom_words)
        }
        #[cfg(not(windows))]
        {
            let _ = language;
            (false, Vec::new())
        }
    }
}

#[cfg(windows)]
mod win_spell {
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Globalization::{
        ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IEnumString,
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };

    struct ComGuard(bool);
    impl ComGuard {
        fn new() -> Self {
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            Self(hr.is_ok())
        }
    }
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    unsafe fn collect_enum_strings(enum_str: &IEnumString) -> Vec<String> {
        let mut items = Vec::new();
        loop {
            let mut ptr = [PWSTR::null(); 1];
            let mut fetched = 0u32;
            let hr = enum_str.Next(&mut ptr, Some(&mut fetched));
            if hr.is_err() || fetched == 0 || ptr[0].is_null() {
                break;
            }
            if let Ok(text) = ptr[0].to_string() {
                if !text.is_empty() {
                    items.push(text);
                }
            }
            CoTaskMemFree(Some(ptr[0].0 as *const std::ffi::c_void));
        }
        items
    }

    fn create_factory() -> Option<(ComGuard, ISpellCheckerFactory)> {
        let guard = ComGuard::new();
        let factory: ISpellCheckerFactory =
            unsafe { CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) }.ok()?;
        Some((guard, factory))
    }

    pub fn list_dictionaries() -> Vec<String> {
        let Some((_guard, factory)) = create_factory() else {
            return Vec::new();
        };
        let Ok(enum_langs) = (unsafe { factory.SupportedLanguages() }) else {
            return Vec::new();
        };
        unsafe { collect_enum_strings(&enum_langs) }
    }

    pub fn is_supported(lang: &str) -> bool {
        let Some((_guard, factory)) = create_factory() else {
            return false;
        };
        let h = HSTRING::from(lang);
        unsafe { factory.IsSupported(&h) }.map(|b| b.as_bool()).unwrap_or(false)
    }

    pub fn add_word(lang: &str, word: &str) -> bool {
        let Some((_guard, factory)) = create_factory() else {
            return false;
        };
        let lang_h = HSTRING::from(lang);
        let Ok(checker) = (unsafe { factory.CreateSpellChecker(&lang_h) }) else {
            return false;
        };
        let word_h = HSTRING::from(word);
        unsafe { checker.Add(&word_h) }.is_ok()
    }

    pub fn check_word(lang: &str, word: &str, custom_words: &[String]) -> (bool, Vec<String>) {
        let Some((_guard, factory)) = create_factory() else {
            return (false, Vec::new());
        };
        let lang_h = HSTRING::from(lang);
        let Ok(checker): Result<ISpellChecker, _> = (unsafe { factory.CreateSpellChecker(&lang_h) }) else {
            return (false, Vec::new());
        };
        for cw in custom_words {
            let _ = unsafe { checker.Ignore(&HSTRING::from(cw.as_str())) };
        }
        let word_h = HSTRING::from(word);
        let Ok(errors) = (unsafe { checker.Check(&word_h) }) else {
            return (false, Vec::new());
        };
        let mut err = None;
        let hr = unsafe { errors.Next(&mut err) };
        if hr != windows::Win32::Foundation::S_OK || err.is_none() {
            return (false, Vec::new());
        }
        let Ok(sugg_enum) = (unsafe { checker.Suggest(&word_h) }) else {
            return (true, Vec::new());
        };
        let suggestions = unsafe { collect_enum_strings(&sugg_enum) }
            .into_iter()
            .take(8)
            .collect();
        (true, suggestions)
    }
}

#[cfg(windows)]
fn list_windows_dictionaries() -> Vec<String> {
    win_spell::list_dictionaries()
}

#[cfg(windows)]
fn is_language_supported_windows(lang: &str) -> bool {
    win_spell::is_supported(lang)
}

#[cfg(windows)]
fn add_word_windows(lang: &str, word: &str) -> bool {
    win_spell::add_word(lang, word)
}

#[cfg(windows)]
fn check_word_windows(lang: &str, word: &str, custom_words: &[String]) -> (bool, Vec<String>) {
    win_spell::check_word(lang, word, custom_words)
}
