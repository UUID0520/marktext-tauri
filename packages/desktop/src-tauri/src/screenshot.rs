use std::io::Cursor;
use image::{DynamicImage, ImageFormat, RgbaImage};
use tauri::WebviewWindow;
use crate::session_host::emit_to_window;

#[cfg(windows)]
fn save_screenshot_temp_file(png: &[u8]) -> Option<String> {
    let filename = format!(
        "marktext-screenshot-{}.png",
        chrono::Local::now().format("%Y%m%d-%H%M%S-%3f")
    );
    let path = std::env::temp_dir().join(filename);
    std::fs::write(&path, png).ok()?;
    Some(crate::filesystem::clean_path_string(&path))
}

pub fn capture_screenshot_and_notify(window: &WebviewWindow) {
    #[cfg(target_os = "macos")]
    {
        let win = window.clone();
        std::thread::spawn(move || {
            let status = std::process::Command::new("/usr/sbin/screencapture")
                .args(["-i", "-c"])
                .status();
            if status.map(|s| s.success()).unwrap_or(false) {
                emit_to_window(&win, "mt::screenshot-captured", ());
            }
        });
    }

    #[cfg(windows)]
    {
        let win = window.clone();
        let _ = win.hide();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(220));
            let captured = capture_primary_screen_png();
            let _ = win.show();
            let _ = win.set_focus();
            if let Ok((png, img)) = captured {
                let _ = crate::clipboard::ClipboardManager::new().write_decoded_image(
                    "screenshot",
                    &png,
                    &img,
                    None,
                );
                let saved_path = save_screenshot_temp_file(&png).unwrap_or_default();
                emit_to_window(&win, "mt::screenshot-captured", saved_path);
            }
        });
    }
}

#[cfg(windows)]
fn capture_primary_screen_png() -> Result<(Vec<u8>, DynamicImage), String> {
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject,
        GetDIBits, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetDesktopWindow, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN,
    };
    use windows::Win32::Graphics::Gdi::{GetDC, ReleaseDC};

    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    if width <= 0 || height <= 0 {
        return Err("Invalid screen dimensions".into());
    }

    unsafe {
        let desktop = GetDesktopWindow();
        let hdc_screen = GetDC(Some(desktop));
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        let hbm = CreateCompatibleBitmap(hdc_screen, width, height);
        let old = SelectObject(hdc_mem, hbm.into());
        let ok = BitBlt(hdc_mem, 0, 0, width, height, Some(hdc_screen), 0, 0, SRCCOPY);
        let _ = SelectObject(hdc_mem, old);

        if ok.is_err() {
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(hdc_mem);
            let _ = ReleaseDC(Some(desktop), hdc_screen);
            return Err("BitBlt failed".into());
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // negative => top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
        let lines = GetDIBits(
            hdc_mem,
            hbm,
            0,
            height as u32,
            Some(bgra.as_mut_ptr() as *mut _),
            &mut bmi,
            DIB_RGB_COLORS,
        );

        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(hdc_mem);
        let _ = ReleaseDC(Some(desktop), hdc_screen);

        if lines == 0 {
            return Err("GetDIBits failed".into());
        }

        for chunk in bgra.chunks_exact_mut(4) {
            chunk.swap(0, 2); // BGRA -> RGBA
            chunk[3] = 255;
        }
        let img = RgbaImage::from_raw(width as u32, height as u32, bgra)
            .ok_or_else(|| "Invalid RGBA image buffer".to_string())?;
        let dyn_img = DynamicImage::ImageRgba8(img);
        let mut out = Vec::new();
        dyn_img
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .map_err(|e| e.to_string())?;
        Ok((out, dyn_img))
    }
}
