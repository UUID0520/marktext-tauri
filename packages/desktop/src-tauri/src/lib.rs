pub mod app_state_types;
pub mod application_state;
pub mod cli;
pub mod clipboard;
pub mod config;
pub mod context_menu;
pub mod data_center;
pub mod encoding;
pub mod filesystem;
pub mod fonts;
pub mod i18n;
pub mod keyboard;
pub mod markdown;
pub mod menu;
pub mod net_fetch;
pub mod pandoc;
pub mod paths;
pub mod pdf_export;
pub mod preferences;
pub mod project_roots;
pub mod recent_documents;
pub mod ripgrep;
pub mod screenshot;
pub mod session_host;
pub mod shell_ops;
pub mod sidebar_move;
pub mod spellchecker;
pub mod uploader;
pub mod watcher;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::UNIX_EPOCH;

use base64::Engine;
use percent_encoding::percent_decode_str;
use serde_json::Value;
use tauri::http::{header, Method, Request, Response, StatusCode};
use tauri::ipc::{InvokeBody, Request as IpcRequest, Response as IpcResponse};
use tauri::{AppHandle, Manager, State, WebviewWindow, Wry};

use crate::cli::parse_process_args;
use crate::clipboard::ClipboardImageWriteOptions;
use crate::context_menu::{show_editor_context_menu, EditorContextMenuParams};
use crate::net_fetch::{build_plantuml_url, fetch_image};
use crate::paths::setup_environment;
use crate::session_host::{report_fatal_startup_error, run_watcher_pump, SessionHost};

const MAX_MTASSET_BYTES: u64 = 64 * 1024 * 1024;

const ALLOWED_MTASSET_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "svg", "avif", "tif", "tiff",
    "mp4", "webm", "ogg", "mp3", "wav",
    "woff", "woff2", "ttf", "otf", "eot",
];

const ALLOWED_ASSET_ORIGINS: &[&str] = &[
    "http://tauri.localhost",
    "https://tauri.localhost",
    "tauri://localhost",
    "http://localhost:5173",
];

pub(crate) fn lock_unpoisoned<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[tauri::command]
async fn mt_invoke(
    app: AppHandle<Wry>,
    window: WebviewWindow<Wry>,
    host: State<'_, Arc<SessionHost>>,
    channel: String,
    args: Option<Vec<Value>>,
) -> Result<Value, String> {
    log::debug!("[ipc:invoke] {} ({})", channel, window.label());
    host.handle_invoke(&app, &window, &channel, args.unwrap_or_default())
        .await
}

#[tauri::command]
async fn mt_send(
    app: AppHandle<Wry>,
    window: WebviewWindow<Wry>,
    host: State<'_, Arc<SessionHost>>,
    channel: String,
    args: Option<Vec<Value>>,
) -> Result<(), String> {
    log::debug!("[ipc:send] {} ({})", channel, window.label());
    host.handle_send(&app, &window, &channel, args.unwrap_or_default());
    Ok(())
}

#[tauri::command]
async fn mt_context_menu_popup(
    app: AppHandle<Wry>,
    window: WebviewWindow<Wry>,
    host: State<'_, Arc<SessionHost>>,
    params: EditorContextMenuParams,
) -> Result<(), String> {
    lock_unpoisoned(&host.windows).last_popup_label = Some(window.label().to_string());
    show_editor_context_menu(&app, &window, &params, &host.spellchecker)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn mt_execute_command(
    app: AppHandle<Wry>,
    window: WebviewWindow<Wry>,
    host: State<'_, Arc<SessionHost>>,
    command_id: String,
) -> Result<(), String> {
    host.execute_command(&app, &window, &command_id);
    Ok(())
}

fn extract_ipc_body_bytes(body: &InvokeBody) -> Result<Vec<u8>, String> {
    match body {
        InvokeBody::Raw(bytes) => Ok(bytes.clone()),
        InvokeBody::Json(val) => {
            if let Some(s) = val.as_str() {
                return Ok(s.as_bytes().to_vec());
            }
            if let Some(arr) = val.as_array() {
                return Ok(arr
                    .iter()
                    .filter_map(|n| n.as_u64().map(|b| b as u8))
                    .collect());
            }
            if let Some(arr) = val.get("data").and_then(|d| d.as_array()) {
                return Ok(arr
                    .iter()
                    .filter_map(|n| n.as_u64().map(|b| b as u8))
                    .collect());
            }
            if let Some(b64) = val.get("base64").and_then(|s| s.as_str()) {
                return base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .map_err(|e| e.to_string());
            }
            Err("Invalid binary body payload".to_string())
        }
    }
}

fn decode_header_value(req: &IpcRequest<'_>, name: &str) -> Option<String> {
    let raw = req.headers().get(name)?.to_str().ok()?;
    percent_decode_str(raw)
        .decode_utf8()
        .ok()
        .map(|c| c.into_owned())
}

fn pack_mime_and_bytes(mime: &str, bytes: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(mime.len() + 1 + bytes.len());
    buf.extend_from_slice(mime.as_bytes());
    buf.push(0);
    buf.extend_from_slice(bytes);
    buf
}

#[tauri::command]
async fn mt_read_file_bytes(path: String) -> Result<IpcResponse, String> {
    let bytes = tokio::task::spawn_blocking(move || std::fs::read(&path).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())??;
    Ok(IpcResponse::new(bytes))
}

#[tauri::command]
async fn mt_write_file_bytes(req: IpcRequest<'_>) -> Result<(), String> {
    let path = decode_header_value(&req, "x-mt-path")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Missing x-mt-path header".to_string())?;
    let ensure_dir = req
        .headers()
        .get("x-mt-ensure-dir")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let bytes = extract_ipc_body_bytes(req.body())?;
    tokio::task::spawn_blocking(move || {
        if ensure_dir {
            if let Some(parent) = Path::new(&path).parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
            }
        }
        std::fs::write(&path, &bytes).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn mt_read_image_source(src: String) -> Result<IpcResponse, String> {
    let res = clipboard::read_image_source(&src).await;
    if res.ok {
        let mime = res
            .mime
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let data = res.data.unwrap_or_default();
        Ok(IpcResponse::new(pack_mime_and_bytes(&mime, &data)))
    } else {
        Err(res.error.unwrap_or_else(|| "Failed to read image source".to_string()))
    }
}

#[tauri::command]
async fn mt_clipboard_write_image(
    window: WebviewWindow<Wry>,
    host: State<'_, Arc<SessionHost>>,
    req: IpcRequest<'_>,
) -> Result<bool, String> {
    let opts: Option<ClipboardImageWriteOptions> = decode_header_value(&req, "x-mt-options")
        .filter(|s| !s.trim().is_empty())
        .map(|json_str| serde_json::from_str(&json_str).map_err(|e| e.to_string()))
        .transpose()?;
    let bytes = extract_ipc_body_bytes(req.body())?;
    let clipboard = host.clipboard.clone();
    let label = window.label().to_string();
    tokio::task::spawn_blocking(move || clipboard.write_image(&label, &bytes, opts))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn mt_clipboard_read_image() -> Result<IpcResponse, String> {
    let bytes = tokio::task::spawn_blocking(clipboard::read_image_png)
        .await
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    Ok(IpcResponse::new(bytes))
}

#[tauri::command]
async fn mt_fetch_plantuml(
    host: State<'_, Arc<SessionHost>>,
    server: String,
    encoded: String,
    format: String,
) -> Result<IpcResponse, String> {
    let configured = host.preferences.get_string("plantumlServer", "");
    let Some(url) = build_plantuml_url(&server, &encoded, &format, &configured) else {
        return Err("Invalid PlantUML request".to_string());
    };
    let res = fetch_image(&url, false, false).await;
    if res.ok {
        let mime = res
            .mime
            .unwrap_or_else(|| "application/octet-stream".to_string());
        let data = res.data.unwrap_or_default();
        Ok(IpcResponse::new(pack_mime_and_bytes(&mime, &data)))
    } else {
        Err(res
            .error
            .unwrap_or_else(|| "Failed to fetch PlantUML diagram".to_string()))
    }
}

pub(crate) fn is_allowed_mtasset_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    ALLOWED_MTASSET_EXTENSIONS.contains(&lower.as_str())
}

fn matched_allowed_origin<'a>(origin: Option<&'a str>) -> Option<&'a str> {
    let o = origin?;
    ALLOWED_ASSET_ORIGINS.iter().copied().find(|&allowed| allowed == o)
}

fn mtasset_empty_response(status: StatusCode, origin: Option<&str>) -> Response<Vec<u8>> {
    let mut builder = Response::builder().status(status);
    if let Some(allowed) = matched_allowed_origin(origin) {
        builder = builder
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, allowed)
            .header(header::VARY, "Origin");
    }
    if status == StatusCode::NO_CONTENT {
        builder = builder
            .header(header::ACCESS_CONTROL_ALLOW_METHODS, "GET, OPTIONS")
            .header(header::ACCESS_CONTROL_ALLOW_HEADERS, "If-None-Match");
    }
    builder.body(Vec::new()).unwrap()
}

fn build_etag(meta: &std::fs::Metadata) -> String {
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("\"{:x}-{:x}\"", mtime_ns, meta.len())
}

fn if_none_match_matches(header_val: &str, etag: &str) -> bool {
    let trimmed = header_val.trim();
    if trimmed == "*" {
        return true;
    }
    trimmed.split(',').any(|candidate| {
        let c = candidate.trim();
        let norm = c.strip_prefix("W/").unwrap_or(c);
        norm == etag
    })
}

fn mime_for_mtasset(path: &Path) -> String {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        match ext.to_ascii_lowercase().as_str() {
            "avif" => return "image/avif".to_string(),
            "webp" => return "image/webp".to_string(),
            "woff2" => return "font/woff2".to_string(),
            "woff" => return "font/woff".to_string(),
            "svg" => return "image/svg+xml".to_string(),
            _ => {}
        }
    }
    mime_guess::from_path(path)
        .first_or_octet_stream()
        .essence_str()
        .to_string()
}

fn handle_mtasset_blocking(
    method: Method,
    raw_path: String,
    origin: Option<String>,
    if_none_match: Option<String>,
) -> Response<Vec<u8>> {
    let origin_ref = origin.as_deref();
    if method == Method::OPTIONS {
        return mtasset_empty_response(StatusCode::NO_CONTENT, origin_ref);
    }
    if method != Method::GET && method != Method::HEAD {
        return mtasset_empty_response(StatusCode::METHOD_NOT_ALLOWED, origin_ref);
    }

    let local_path = normalize_asset_path(&raw_path);
    if local_path.as_os_str().is_empty() {
        return mtasset_empty_response(StatusCode::BAD_REQUEST, origin_ref);
    }

    let canonical = match std::fs::canonicalize(&local_path) {
        Ok(p) => p,
        Err(err) if err.kind() == std::io::ErrorKind::PermissionDenied => {
            return mtasset_empty_response(StatusCode::FORBIDDEN, origin_ref);
        }
        Err(_) => {
            return mtasset_empty_response(StatusCode::NOT_FOUND, origin_ref);
        }
    };

    if !is_allowed_mtasset_extension(&canonical) {
        return mtasset_empty_response(StatusCode::FORBIDDEN, origin_ref);
    }

    let meta = match std::fs::metadata(&canonical) {
        Ok(m) => m,
        Err(_) => return mtasset_empty_response(StatusCode::NOT_FOUND, origin_ref),
    };
    if !meta.is_file() {
        return mtasset_empty_response(StatusCode::FORBIDDEN, origin_ref);
    }
    if meta.len() > MAX_MTASSET_BYTES {
        return mtasset_empty_response(StatusCode::PAYLOAD_TOO_LARGE, origin_ref);
    }

    let etag = build_etag(&meta);
    if let Some(ref inm) = if_none_match {
        if if_none_match_matches(inm, &etag) {
            let mut builder = Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, &etag)
                .header(header::CACHE_CONTROL, "private, max-age=0, must-revalidate");
            if let Some(allowed) = matched_allowed_origin(origin_ref) {
                builder = builder
                    .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, allowed)
                    .header(header::VARY, "Origin");
            }
            return builder.body(Vec::new()).unwrap();
        }
    }

    let bytes = if method == Method::HEAD {
        Vec::new()
    } else {
        match std::fs::read(&canonical) {
            Ok(b) if (b.len() as u64) <= MAX_MTASSET_BYTES => b,
            Ok(_) => return mtasset_empty_response(StatusCode::PAYLOAD_TOO_LARGE, origin_ref),
            Err(_) => return mtasset_empty_response(StatusCode::NOT_FOUND, origin_ref),
        }
    };

    let mime = mime_for_mtasset(&canonical);
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ETAG, &etag)
        .header(header::CACHE_CONTROL, "private, max-age=0, must-revalidate");
    if let Some(allowed) = matched_allowed_origin(origin_ref) {
        builder = builder
            .header(header::ACCESS_CONTROL_ALLOW_ORIGIN, allowed)
            .header(header::VARY, "Origin");
    }
    builder.body(bytes).unwrap()
}

fn extract_mtasset_raw_path(request: &Request<Vec<u8>>) -> String {
    let uri = request.uri();
    let query_path = uri.query().and_then(|q| {
        url::form_urlencoded::parse(q.as_bytes())
            .find(|(k, _)| k == "path")
            .map(|(_, v)| v.into_owned())
    });
    match query_path {
        Some(p) => p,
        None => percent_decode_str(uri.path())
            .decode_utf8()
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| uri.path().to_string()),
    }
}

fn normalize_asset_path(raw: &str) -> PathBuf {
    let mut s = raw.to_string();
    #[cfg(windows)]
    {
        let bytes = s.as_bytes();
        if bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
        {
            s.remove(0);
        } else if s.starts_with("///") {
            s = s.trim_start_matches('/').to_string();
        }
    }
    PathBuf::from(s)
}

pub fn run() {
    let cli_args = parse_process_args();
    let env = setup_environment(&cli_args);

    let log_level = if env.debug {
        log::LevelFilter::Info
    } else {
        log::LevelFilter::Error
    };

    let env_for_setup = env.clone();
    let cli_for_setup = cli_args.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log_level)
                .build(),
        )
        .plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            if let Some(host) = app.try_state::<Arc<SessionHost>>() {
                host.inner().clone().handle_second_instance(app, argv, cwd);
            }
        }))
        .register_asynchronous_uri_scheme_protocol("mtasset", |_ctx, request, responder| {
            let method = request.method().clone();
            let raw_path = extract_mtasset_raw_path(&request);
            let origin = request
                .headers()
                .get(header::ORIGIN)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let if_none_match = request
                .headers()
                .get(header::IF_NONE_MATCH)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            tauri::async_runtime::spawn_blocking(move || {
                let resp = handle_mtasset_blocking(method, raw_path, origin, if_none_match);
                responder.respond(resp);
            });
        })
        .invoke_handler(tauri::generate_handler![
            mt_invoke,
            mt_send,
            mt_context_menu_popup,
            mt_execute_command,
            mt_read_file_bytes,
            mt_write_file_bytes,
            mt_read_image_source,
            mt_clipboard_write_image,
            mt_clipboard_read_image,
            mt_fetch_plantuml,
        ])
        .on_page_load(|window, payload| {
            log::debug!(
                "[page_load] {} event={:?} url={}",
                window.label(),
                payload.event(),
                payload.url()
            );
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            let (host, watch_rx) = match SessionHost::new(env_for_setup) {
                Ok(pair) => pair,
                Err(err) => {
                    let is_schema = err.contains("Config schema violation");
                    report_fatal_startup_error(&handle, &err, is_schema);
                    return Err(err.into());
                }
            };

            app.manage(host.clone());

            let pump_host = host.clone();
            let pump_app = handle.clone();
            tauri::async_runtime::spawn(async move {
                run_watcher_pump(pump_host, pump_app, watch_rx).await;
            });

            let menu_host = host.clone();
            app.on_menu_event(move |app_handle, event| {
                menu_host.handle_menu_event(app_handle, event.id().as_ref());
            });

            if let Err(err) = host.start_initial_windows(&handle, &cli_for_setup) {
                report_fatal_startup_error(&handle, &err, false);
                return Err(err.into());
            }

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running marktext tauri application");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mtasset_allows_media_and_fonts_and_rejects_sensitive_files() {
        for allowed in [
            "photo.png",
            "PIC.JPG",
            "icon.svg",
            "font.woff2",
            "clip.mp4",
            "sound.mp3",
            "modern.avif",
        ] {
            assert!(is_allowed_mtasset_extension(Path::new(allowed)), "{allowed}");
        }

        for rejected in [
            ".env",
            "/home/user/.ssh/id_rsa",
            "Cargo.toml",
            "secrets.json",
            "note.md",
            "script.exe",
            "no_extension",
        ] {
            assert!(!is_allowed_mtasset_extension(Path::new(rejected)), "{rejected}");
        }

        let temp = tempfile::tempdir().unwrap();
        let secret = temp.path().join("Cargo.toml");
        std::fs::write(&secret, b"[package]").unwrap();
        let resp = handle_mtasset_blocking(
            Method::GET,
            secret.to_string_lossy().into_owned(),
            Some("http://tauri.localhost".into()),
            None,
        );
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);

        let img = temp.path().join("a.png");
        std::fs::write(&img, b"\x89PNG\r\n\x1a\n").unwrap();
        let ok_resp = handle_mtasset_blocking(
            Method::GET,
            img.to_string_lossy().into_owned(),
            Some("http://tauri.localhost".into()),
            None,
        );
        assert_eq!(ok_resp.status(), StatusCode::OK);
        assert_eq!(
            ok_resp
                .headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .and_then(|v| v.to_str().ok()),
            Some("http://tauri.localhost")
        );
        let etag = ok_resp
            .headers()
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok())
            .unwrap()
            .to_string();

        // Untrusted origin gets no ACAO header.
        let evil_resp = handle_mtasset_blocking(
            Method::GET,
            img.to_string_lossy().into_owned(),
            Some("https://evil.example".into()),
            None,
        );
        assert_eq!(evil_resp.status(), StatusCode::OK);
        assert!(evil_resp.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());

        // Matching ETag returns 304 Not Modified.
        let not_mod = handle_mtasset_blocking(
            Method::GET,
            img.to_string_lossy().into_owned(),
            Some("http://tauri.localhost".into()),
            Some(etag),
        );
        assert_eq!(not_mod.status(), StatusCode::NOT_MODIFIED);
        assert!(not_mod.body().is_empty());
    }
}
