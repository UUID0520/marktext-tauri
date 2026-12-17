use std::collections::BTreeSet;

pub fn get_system_font_families() -> Result<Vec<String>, String> {
    #[cfg(windows)]
    {
        list_directwrite_fonts()
    }
    #[cfg(not(windows))]
    {
        Ok(vec![
            "Arial".into(),
            "Consolas".into(),
            "DejaVu Sans".into(),
            "Liberation Sans".into(),
            "monospace".into(),
            "sans-serif".into(),
            "serif".into(),
        ])
    }
}

#[cfg(windows)]
fn list_directwrite_fonts() -> Result<Vec<String>, String> {
    use windows::Win32::Graphics::DirectWrite::{
        DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection, DWRITE_FACTORY_TYPE_SHARED,
    };

    let factory: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
        .map_err(|e| format!("DirectWrite init failed: {}", e))?;

    let mut collection: Option<IDWriteFontCollection> = None;
    unsafe { factory.GetSystemFontCollection(&mut collection, false) }
        .map_err(|e| format!("GetSystemFontCollection failed: {}", e))?;

    let collection = collection.ok_or_else(|| "Missing font collection".to_string())?;
    let count = unsafe { collection.GetFontFamilyCount() };
    let mut families = BTreeSet::new();

    for i in 0..count {
        let Ok(family) = (unsafe { collection.GetFontFamily(i) }) else {
            continue;
        };
        let Ok(names) = (unsafe { family.GetFamilyNames() }) else {
            continue;
        };
        let mut idx = 0u32;
        let mut exists = windows::core::BOOL(0);
        let en = windows::core::w!("en-US");
        let _ = unsafe { names.FindLocaleName(en, &mut idx, &mut exists) };
        if !exists.as_bool() {
            idx = 0;
        }
        let Ok(len) = (unsafe { names.GetStringLength(idx) }) else {
            continue;
        };
        if len == 0 {
            continue;
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        if unsafe { names.GetString(idx, &mut buf) }.is_ok() {
            let s = String::from_utf16_lossy(&buf[..(len as usize)]);
            if !s.is_empty() {
                families.insert(s);
            }
        }
    }

    Ok(families.into_iter().collect())
}
