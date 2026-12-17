use std::sync::{LazyLock, OnceLock};
use std::time::Duration;
use regex::Regex;
use reqwest::redirect::Policy;
use reqwest::Client;
use crate::clipboard::ImageFetchResult;

pub const TIMEOUT_MS: u64 = 15_000;
pub const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
pub const PLANTUML_DEFAULT_SERVER: &str = "https://www.plantuml.com/plantuml";

static HTTP_CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .timeout(Duration::from_millis(TIMEOUT_MS))
        .redirect(Policy::limited(10))
        .build()
        .expect("failed to construct shared HTTP client")
});

static HTTP_CLIENT_NO_REDIRECT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .timeout(Duration::from_millis(TIMEOUT_MS))
        .redirect(Policy::none())
        .build()
        .expect("failed to construct shared HTTP client")
});

fn server_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^https?://[^\s?#@]{1,512}$").unwrap())
}

fn encoded_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[A-Za-z0-9_-]{1,20000}$").unwrap())
}

fn normalize_server(server: &str) -> String {
    server.trim().trim_end_matches('/').to_string()
}

pub fn build_plantuml_url(
    server: &str,
    encoded: &str,
    format: &str,
    configured: &str,
) -> Option<String> {
    if format != "svg" && format != "png" {
        return None;
    }
    if !server_re().is_match(server) || !encoded_re().is_match(encoded) {
        return None;
    }
    let trimmed = normalize_server(configured);
    let allowed = if trimmed.is_empty() {
        PLANTUML_DEFAULT_SERVER.to_string()
    } else {
        trimmed
    };
    if !server_re().is_match(&allowed) || normalize_server(server) != allowed {
        return None;
    }
    Some(format!("{}/{}/{}", allowed, format, encoded))
}

pub async fn fetch_image(
    url: &str,
    follow_redirects: bool,
    allow_generic_content_type: bool,
) -> ImageFetchResult {
    let client = if follow_redirects {
        &*HTTP_CLIENT
    } else {
        &*HTTP_CLIENT_NO_REDIRECT
    };

    let response = match client.get(url).send().await {
        Ok(resp) => resp,
        Err(err) => {
            return ImageFetchResult {
                ok: false,
                error: Some(err.to_string()),
                mime: None,
                data: None,
            };
        }
    };

    if !response.status().is_success() {
        return ImageFetchResult {
            ok: false,
            error: Some(format!("HTTP {}", response.status().as_u16())),
            mime: None,
            data: None,
        };
    }

    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let media_type = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let generic = media_type.is_empty() || media_type == "application/octet-stream";
    if !media_type.starts_with("image/") && !(allow_generic_content_type && generic) {
        return ImageFetchResult {
            ok: false,
            error: Some(format!("Unexpected content type {}", mime)),
            mime: None,
            data: None,
        };
    }

    if let Some(len) = response.content_length() {
        if len as usize > MAX_IMAGE_BYTES {
            return ImageFetchResult {
                ok: false,
                error: Some("Response too large".into()),
                mime: None,
                data: None,
            };
        }
    }

    let Ok(mut resp) = Ok::<_, ()>(response) else {
        unreachable!()
    };
    let mut data = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        if data.len() + chunk.len() > MAX_IMAGE_BYTES {
            return ImageFetchResult {
                ok: false,
                error: Some("Response too large".into()),
                mime: None,
                data: None,
            };
        }
        data.extend_from_slice(&chunk);
    }

    ImageFetchResult {
        ok: true,
        error: None,
        mime: Some(if generic {
            "application/octet-stream".into()
        } else {
            mime
        }),
        data: Some(data),
    }
}

pub async fn fetch_link_html(url: &str) -> Result<String, String> {
    let parsed = url::Url::parse(url).map_err(|e| e.to_string())?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("Only http/https links are allowed".into());
    }
    let resp = HTTP_CLIENT
        .get(parsed)
        .timeout(Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    resp.text().await.map_err(|e| e.to_string())
}
