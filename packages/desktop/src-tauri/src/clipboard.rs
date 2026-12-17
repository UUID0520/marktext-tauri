use std::fs;
use std::path::Path;
use std::sync::Mutex;
use base64::Engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use url::Url;
use crate::lock_unpoisoned;
use crate::net_fetch::{fetch_image, MAX_IMAGE_BYTES};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardImageWriteOptions {
    pub text: Option<String>,
    pub html: Option<String>,
    pub ticket: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageFetchResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// Serialized as byte array / base64 friendly payload for the frontend bridge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
struct ImageCopyRequest {
    ticket: u64,
    owner: String,
    fingerprint: Option<String>,
}

pub struct ClipboardManager {
    inner: Mutex<ClipboardInner>,
    write_lock: Mutex<()>,
}

struct ClipboardInner {
    next_ticket: u64,
    active: Option<ImageCopyRequest>,
}

impl ClipboardManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(ClipboardInner {
                next_ticket: 0,
                active: None,
            }),
            write_lock: Mutex::new(()),
        }
    }

    pub fn begin_image_copy(&self, owner: &str, marker: Option<&str>) -> Option<u64> {
        let ticket = {
            let mut guard = lock_unpoisoned(&self.inner);
            guard.next_ticket += 1;
            let ticket = guard.next_ticket;
            guard.active = Some(ImageCopyRequest {
                ticket,
                owner: owner.to_string(),
                fingerprint: None,
            });
            ticket
        };

        let _write_guard = lock_unpoisoned(&self.write_lock);
        {
            let guard = lock_unpoisoned(&self.inner);
            if guard.active.as_ref().map(|r| r.ticket) != Some(ticket) {
                return None;
            }
        }

        if let Some(m) = marker {
            let html = read_clipboard_html().unwrap_or_default();
            if !html.contains(&format!("data-marktext-copy=\"{}\"", m)) {
                let mut guard = lock_unpoisoned(&self.inner);
                if guard.active.as_ref().map(|r| r.ticket) == Some(ticket) {
                    guard.active = None;
                }
                return None;
            }
        }

        let fp = clipboard_fingerprint();
        let mut guard = lock_unpoisoned(&self.inner);
        if let Some(req) = guard.active.as_mut() {
            if req.ticket == ticket {
                req.fingerprint = Some(fp);
                return Some(ticket);
            }
        }
        None
    }

    pub fn cancel_image_copy(&self, owner: &str, ticket: u64) {
        let mut guard = lock_unpoisoned(&self.inner);
        if let Some(req) = &guard.active {
            if req.ticket == ticket && req.owner == owner {
                guard.active = None;
            }
        }
    }

    pub fn write_decoded_image(
        &self,
        owner: &str,
        png: &[u8],
        img: &image::DynamicImage,
        options: Option<ClipboardImageWriteOptions>,
    ) -> bool {
        if img.width() == 0 || img.height() == 0 {
            return false;
        }

        let ticket = if let Some(t) = options.as_ref().and_then(|o| o.ticket) {
            let guard = lock_unpoisoned(&self.inner);
            let Some(req) = guard.active.as_ref() else {
                return false;
            };
            if req.ticket != t || req.owner != owner || req.fingerprint.is_none() {
                return false;
            }
            let expected_fp = req.fingerprint.clone().unwrap_or_default();
            drop(guard);

            let _write_guard = lock_unpoisoned(&self.write_lock);
            {
                let guard = lock_unpoisoned(&self.inner);
                if guard.active.as_ref().map(|r| r.ticket) != Some(t) {
                    return false;
                }
            }
            if clipboard_fingerprint() != expected_fp {
                return false;
            }
            let ok = write_native_image_payload(
                png,
                img,
                options.as_ref().and_then(|o| o.text.as_deref()),
                options.as_ref().and_then(|o| o.html.as_deref()),
            );
            let mut guard = lock_unpoisoned(&self.inner);
            if guard.active.as_ref().map(|r| r.ticket) == Some(t) {
                guard.active = None;
            }
            return ok;
        } else {
            let mut guard = lock_unpoisoned(&self.inner);
            guard.next_ticket += 1;
            let ticket = guard.next_ticket;
            guard.active = Some(ImageCopyRequest {
                ticket,
                owner: owner.to_string(),
                fingerprint: None,
            });
            ticket
        };

        let _write_guard = lock_unpoisoned(&self.write_lock);
        {
            let guard = lock_unpoisoned(&self.inner);
            if guard.active.as_ref().map(|r| r.ticket) != Some(ticket) {
                return false;
            }
        }
        let ok = write_native_image_payload(
            png,
            img,
            options.as_ref().and_then(|o| o.text.as_deref()),
            options.as_ref().and_then(|o| o.html.as_deref()),
        );
        let mut guard = lock_unpoisoned(&self.inner);
        if guard.active.as_ref().map(|r| r.ticket) == Some(ticket) {
            guard.active = None;
        }
        ok
    }

    pub fn write_image(
        &self,
        owner: &str,
        png: &[u8],
        options: Option<ClipboardImageWriteOptions>,
    ) -> bool {
        let Ok(img) = image::load_from_memory(png) else {
            return false;
        };
        self.write_decoded_image(owner, png, &img, options)
    }
}

pub fn read_text() -> String {
    #[cfg(windows)]
    {
        win_clip::read_unicode_text().unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

pub fn read_html() -> String {
    read_clipboard_html()
        .map(|raw| extract_cf_html_fragment(&raw))
        .unwrap_or_default()
}

pub fn read_image_png() -> Option<Vec<u8>> {
    #[cfg(windows)]
    {
        win_clip::read_image_png()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

pub(crate) fn extract_cf_html_fragment(raw: &str) -> String {
    if let (Some(start), Some(end)) = (
        raw.find("<!--StartFragment-->"),
        raw.find("<!--EndFragment-->"),
    ) {
        let body_start = start + "<!--StartFragment-->".len();
        if body_start <= end {
            return raw[body_start..end].to_string();
        }
    }
    let mut start_off: Option<usize> = None;
    let mut end_off: Option<usize> = None;
    for line in raw.lines().take(12) {
        if let Some(val) = line.strip_prefix("StartFragment:") {
            start_off = val.trim().parse::<usize>().ok();
        } else if let Some(val) = line.strip_prefix("EndFragment:") {
            end_off = val.trim().parse::<usize>().ok();
        }
    }
    if let (Some(s), Some(e)) = (start_off, end_off) {
        let bytes = raw.as_bytes();
        if s <= e && e <= bytes.len() {
            return String::from_utf8_lossy(&bytes[s..e]).into_owned();
        }
    }
    raw.to_string()
}

pub(crate) fn dib_to_bmp_bytes(dib: &[u8]) -> Option<Vec<u8>> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize;
    if header_size < 40 || header_size > dib.len() {
        return None;
    }
    let bit_count = u16::from_le_bytes([dib[14], dib[15]]);
    let compression = u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]);
    let clr_used = u32::from_le_bytes([dib[32], dib[33], dib[34], dib[35]]) as usize;
    let palette_entries = if clr_used > 0 {
        clr_used
    } else if bit_count <= 8 {
        1usize << (bit_count as usize)
    } else {
        0
    };
    let mask_bytes = if header_size == 40 && compression == 3 {
        12
    } else {
        0
    };
    let pixel_offset = 14usize
        .checked_add(header_size)?
        .checked_add(mask_bytes)?
        .checked_add(palette_entries.checked_mul(4)?)?;
    let file_size = 14usize.checked_add(dib.len())?;
    let mut bmp = Vec::with_capacity(file_size);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(file_size as u32).to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&(pixel_offset as u32).to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

pub fn write_text(text: &str) -> bool {
    #[cfg(windows)]
    {
        win_clip::write_unicode_text(text)
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        false
    }
}

pub fn guess_file_path() -> String {
    #[cfg(windows)]
    {
        if let Some(path) = win_clip::read_hdrop_first() {
            return path;
        }
        if let Some(uri_list) = win_clip::read_registered_utf8("text/uri-list") {
            if let Some(line) = uri_list.lines().find(|l| l.trim_start().starts_with("file://")) {
                if let Ok(url) = Url::parse(line.trim()) {
                    if let Ok(p) = url.to_file_path() {
                        return p.to_string_lossy().into_owned();
                    }
                }
            }
        }
        String::new()
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

fn read_clipboard_html() -> Option<String> {
    #[cfg(windows)]
    {
        win_clip::read_html_format()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn clipboard_fingerprint() -> String {
    let mut hasher = Sha256::new();
    #[cfg(windows)]
    {
        for (tag, bytes) in win_clip::snapshot_formats() {
            hasher.update(tag.as_bytes());
            hasher.update(&bytes);
        }
    }
    hex::encode(hasher.finalize())
}

fn write_native_image_payload(
    png: &[u8],
    img: &image::DynamicImage,
    text: Option<&str>,
    html: Option<&str>,
) -> bool {
    #[cfg(windows)]
    {
        win_clip::write_multi(png, img, text, html)
    }
    #[cfg(not(windows))]
    {
        let _ = (png, img, text, html);
        false
    }
}

pub async fn read_image_source(src: &str) -> ImageFetchResult {
    if src.starts_with("data:") {
        if !src.starts_with("data:image/") || src.len() > (MAX_IMAGE_BYTES * 3) / 2 {
            return ImageFetchResult {
                ok: false,
                error: Some("Unsupported image source".into()),
                mime: None,
                data: None,
            };
        }
        if let Some((meta, body)) = src.split_once(',') {
            let mime = meta
                .trim_start_matches("data:")
                .split(';')
                .next()
                .unwrap_or("application/octet-stream")
                .to_string();
            let decoded = if meta.ends_with(";base64") {
                base64::engine::general_purpose::STANDARD.decode(body).ok()
            } else {
                Some(
                    percent_encoding::percent_decode_str(body)
                        .collect::<Vec<u8>>(),
                )
            };
            return match decoded {
                Some(bytes) if bytes.len() <= MAX_IMAGE_BYTES => ImageFetchResult {
                    ok: true,
                    error: None,
                    mime: Some(mime),
                    data: Some(bytes),
                },
                Some(_) => ImageFetchResult {
                    ok: false,
                    error: Some("Image too large".into()),
                    mime: None,
                    data: None,
                },
                None => ImageFetchResult {
                    ok: false,
                    error: Some("Invalid data URL".into()),
                    mime: None,
                    data: None,
                },
            };
        }
    }

    let Ok(url) = Url::parse(src) else {
        return ImageFetchResult {
            ok: false,
            error: Some("Invalid image URL".into()),
            mime: None,
            data: None,
        };
    };

    if url.scheme() == "file" {
        let Ok(path) = url.to_file_path() else {
            return ImageFetchResult {
                ok: false,
                error: Some("Invalid file URL".into()),
                mime: None,
                data: None,
            };
        };
        return tokio::task::spawn_blocking(move || {
            let Ok(meta) = fs::metadata(&path) else {
                return ImageFetchResult {
                    ok: false,
                    error: Some("File not found".into()),
                    mime: None,
                    data: None,
                };
            };
            if meta.len() as usize > MAX_IMAGE_BYTES {
                return ImageFetchResult {
                    ok: false,
                    error: Some("Image too large".into()),
                    mime: None,
                    data: None,
                };
            }
            match fs::read(&path) {
                Ok(bytes) if bytes.len() <= MAX_IMAGE_BYTES => {
                    let is_svg = Path::new(&path)
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|e| e.eq_ignore_ascii_case("svg"))
                        .unwrap_or(false);
                    ImageFetchResult {
                        ok: true,
                        error: None,
                        mime: Some(if is_svg {
                            "image/svg+xml".into()
                        } else {
                            "application/octet-stream".into()
                        }),
                        data: Some(bytes),
                    }
                }
                Ok(_) => ImageFetchResult {
                    ok: false,
                    error: Some("Image too large".into()),
                    mime: None,
                    data: None,
                },
                Err(e) => ImageFetchResult {
                    ok: false,
                    error: Some(e.to_string()),
                    mime: None,
                    data: None,
                },
            }
        })
        .await
        .unwrap_or_else(|e| ImageFetchResult {
            ok: false,
            error: Some(e.to_string()),
            mime: None,
            data: None,
        });
    }

    if url.scheme() != "http" && url.scheme() != "https" {
        return ImageFetchResult {
            ok: false,
            error: Some("Unsupported image source".into()),
            mime: None,
            data: None,
        };
    }

    fetch_image(src, true, true).await
}

#[cfg(windows)]
mod win_clip {
    use std::ptr::copy_nonoverlapping;
    use windows::core::w;
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::Graphics::Gdi::{BITMAPINFOHEADER, BI_RGB};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard,
        RegisterClipboardFormatW, SetClipboardData,
    };
    use windows::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
    };
    use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT};
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};

    struct ClipboardLock;
    impl ClipboardLock {
        fn acquire() -> Option<Self> {
            for _ in 0..5 {
                if unsafe { OpenClipboard(None) }.is_ok() {
                    return Some(Self);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            None
        }
    }
    impl Drop for ClipboardLock {
        fn drop(&mut self) {
            let _ = unsafe { CloseClipboard() };
        }
    }

    unsafe fn set_global_bytes(format: u32, bytes: &[u8]) -> bool {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else {
            return false;
        };
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        let _ = GlobalUnlock(hmem);
        if SetClipboardData(format, Some(HANDLE(hmem.0))).is_ok() {
            true
        } else {
            // Caller retains ownership when SetClipboardData fails.
            let _ = GlobalFree(Some(hmem));
            false
        }
    }

    unsafe fn read_global_bytes(handle: HANDLE) -> Option<Vec<u8>> {
        let hglobal = HGLOBAL(handle.0);
        let size = GlobalSize(hglobal);
        if size == 0 {
            return None;
        }
        let ptr = GlobalLock(hglobal);
        if ptr.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(ptr as *const u8, size);
        let out = slice.to_vec();
        let _ = GlobalUnlock(hglobal);
        Some(out)
    }

    fn build_cf_html(fragment: &str) -> Vec<u8> {
        let prefix = "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n<html><body>\r\n<!--StartFragment-->";
        let suffix = "<!--EndFragment-->\r\n</body></html>";
        let start_html = prefix.find("<html>").unwrap_or(0);
        let start_frag = prefix.len();
        let end_frag = start_frag + fragment.len();
        let end_html = end_frag + suffix.len();
        let header = format!(
            "Version:0.9\r\nStartHTML:{:010}\r\nEndHTML:{:010}\r\nStartFragment:{:010}\r\nEndFragment:{:010}\r\n<html><body>\r\n<!--StartFragment-->",
            start_html, end_html, start_frag, end_frag
        );
        let mut out = header.into_bytes();
        out.extend_from_slice(fragment.as_bytes());
        out.extend_from_slice(suffix.as_bytes());
        out.push(0);
        out
    }

    fn build_cf_dib(img: &image::DynamicImage) -> Vec<u8> {
        let rgba = img.to_rgba8();
        let (w, h) = rgba.dimensions();
        let hdr_size = std::mem::size_of::<BITMAPINFOHEADER>();
        let pixel_bytes = (w as usize) * (h as usize) * 4;
        let mut out = Vec::with_capacity(hdr_size + pixel_bytes);
        let hdr = BITMAPINFOHEADER {
            biSize: hdr_size as u32,
            biWidth: w as i32,
            biHeight: h as i32, // Positive height => bottom-up DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            biSizeImage: pixel_bytes as u32,
            biXPelsPerMeter: 0,
            biYPelsPerMeter: 0,
            biClrUsed: 0,
            biClrImportant: 0,
        };
        let hdr_slice = unsafe {
            std::slice::from_raw_parts(&hdr as *const BITMAPINFOHEADER as *const u8, hdr_size)
        };
        out.extend_from_slice(hdr_slice);
        for y in (0..h).rev() {
            for x in 0..w {
                let p = rgba.get_pixel(x, y);
                out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
            }
        }
        out
    }

    pub fn read_unicode_text() -> Option<String> {
        let _lock = ClipboardLock::acquire()?;
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT.0 as u32) }.ok()?;
        let bytes = unsafe { read_global_bytes(handle)? };
        let u16s: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|&c| c != 0)
            .collect();
        Some(String::from_utf16_lossy(&u16s))
    }

    pub fn write_unicode_text(text: &str) -> bool {
        let Some(_lock) = ClipboardLock::acquire() else {
            return false;
        };
        if unsafe { EmptyClipboard() }.is_err() {
            return false;
        }
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        wide.push(0);
        let bytes: &[u8] =
            unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
        unsafe { set_global_bytes(CF_UNICODETEXT.0 as u32, bytes) }
    }

    pub fn read_hdrop_first() -> Option<String> {
        let _lock = ClipboardLock::acquire()?;
        let handle = unsafe { GetClipboardData(CF_HDROP.0 as u32) }.ok()?;
        let hdrop = HDROP(handle.0);
        let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, None) };
        if count == 0 {
            return None;
        }
        let len = unsafe { DragQueryFileW(hdrop, 0, None) } as usize;
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u16; len + 1];
        let copied = unsafe { DragQueryFileW(hdrop, 0, Some(&mut buf)) } as usize;
        Some(String::from_utf16_lossy(&buf[..copied]))
    }

    pub fn read_registered_utf8(name: &str) -> Option<String> {
        let _lock = ClipboardLock::acquire()?;
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let fmt = unsafe { RegisterClipboardFormatW(windows::core::PCWSTR(wide.as_ptr())) };
        if fmt == 0 {
            return None;
        }
        let handle = unsafe { GetClipboardData(fmt) }.ok()?;
        let bytes = unsafe { read_global_bytes(handle)? };
        let trimmed = bytes.split(|&b| b == 0).next().unwrap_or(&bytes);
        Some(String::from_utf8_lossy(trimmed).into_owned())
    }

    pub fn read_html_format() -> Option<String> {
        let _lock = ClipboardLock::acquire()?;
        let fmt = unsafe { RegisterClipboardFormatW(w!("HTML Format")) };
        if fmt == 0 {
            return None;
        }
        let handle = unsafe { GetClipboardData(fmt) }.ok()?;
        let bytes = unsafe { read_global_bytes(handle)? };
        let trimmed = bytes.split(|&b| b == 0).next().unwrap_or(&bytes);
        Some(String::from_utf8_lossy(trimmed).into_owned())
    }

    pub fn read_image_png() -> Option<Vec<u8>> {
        let _lock = ClipboardLock::acquire()?;
        let png_fmt = unsafe { RegisterClipboardFormatW(w!("PNG")) };
        if png_fmt != 0 {
            if let Ok(handle) = unsafe { GetClipboardData(png_fmt) } {
                if let Some(bytes) = unsafe { read_global_bytes(handle) } {
                    if !bytes.is_empty() {
                        return Some(bytes);
                    }
                }
            }
        }
        let handle = unsafe { GetClipboardData(CF_DIB.0 as u32) }.ok()?;
        let dib = unsafe { read_global_bytes(handle)? };
        let bmp = super::dib_to_bmp_bytes(&dib)?;
        let img = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp).ok()?;
        let mut png_out = Vec::new();
        let mut cursor = std::io::Cursor::new(&mut png_out);
        img.write_to(&mut cursor, image::ImageFormat::Png).ok()?;
        Some(png_out)
    }

    pub fn snapshot_formats() -> Vec<(&'static str, Vec<u8>)> {
        let Some(_lock) = ClipboardLock::acquire() else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Ok(h) = unsafe { GetClipboardData(CF_UNICODETEXT.0 as u32) } {
            if let Some(b) = unsafe { read_global_bytes(h) } {
                out.push(("text/plain", b));
            }
        }
        let html_fmt = unsafe { RegisterClipboardFormatW(w!("HTML Format")) };
        if html_fmt != 0 {
            if let Ok(h) = unsafe { GetClipboardData(html_fmt) } {
                if let Some(b) = unsafe { read_global_bytes(h) } {
                    out.push(("text/html", b));
                }
            }
        }
        let png_fmt = unsafe { RegisterClipboardFormatW(w!("PNG")) };
        let mut got_png = false;
        if png_fmt != 0 {
            if let Ok(h) = unsafe { GetClipboardData(png_fmt) } {
                if let Some(b) = unsafe { read_global_bytes(h) } {
                    out.push(("image/png", b));
                    got_png = true;
                }
            }
        }
        if !got_png {
            if let Ok(h) = unsafe { GetClipboardData(CF_DIB.0 as u32) } {
                if let Some(b) = unsafe { read_global_bytes(h) } {
                    out.push(("image/dib", b));
                }
            }
        }
        out
    }

    pub fn write_multi(
        png: &[u8],
        img: &image::DynamicImage,
        text: Option<&str>,
        html: Option<&str>,
    ) -> bool {
        let Some(_lock) = ClipboardLock::acquire() else {
            return false;
        };
        if unsafe { EmptyClipboard() }.is_err() {
            return false;
        }
        let png_fmt = unsafe { RegisterClipboardFormatW(w!("PNG")) };
        if png_fmt != 0 {
            unsafe { set_global_bytes(png_fmt, png) };
        }
        let dib = build_cf_dib(img);
        unsafe { set_global_bytes(CF_DIB.0 as u32, &dib) };

        if let Some(t) = text {
            let mut wide: Vec<u16> = t.encode_utf16().collect();
            wide.push(0);
            let bytes: &[u8] = unsafe {
                std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2)
            };
            unsafe { set_global_bytes(CF_UNICODETEXT.0 as u32, bytes) };
        }
        if let Some(h) = html {
            let html_fmt = unsafe { RegisterClipboardFormatW(w!("HTML Format")) };
            if html_fmt != 0 {
                let cf_html = build_cf_html(h);
                unsafe { set_global_bytes(html_fmt, &cf_html) };
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_cf_html_fragment_strips_envelope() {
        let cf = "Version:0.9\r\nStartHTML:00000000\r\nEndHTML:00000000\r\nStartFragment:00000000\r\nEndFragment:00000000\r\n<html><body><!--StartFragment--><p>Hello <b>World</b></p><!--EndFragment--></body></html>";
        assert_eq!(extract_cf_html_fragment(cf), "<p>Hello <b>World</b></p>");
    }

    #[test]
    fn dib_to_bmp_bytes_wraps_dib_for_image_decoder() {
        // Minimal 1x1 32-bit BI_RGB DIB header (40 bytes) + 1 BGRA pixel (4 bytes).
        let mut dib = vec![0u8; 44];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&1i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib[40..44].copy_from_slice(&[0x10, 0x20, 0x30, 0xff]);
        let bmp = dib_to_bmp_bytes(&dib).expect("bmp wrapper");
        assert_eq!(&bmp[0..2], b"BM");
        let img = image::load_from_memory_with_format(&bmp, image::ImageFormat::Bmp)
            .expect("valid bmp");
        assert_eq!(img.width(), 1);
        assert_eq!(img.height(), 1);
    }
}
