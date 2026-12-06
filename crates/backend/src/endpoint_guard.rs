use std::path::Path;

use yali_core::{BackendKind, CoreError, ModelDescriptor};

use crate::wire::EndpointConfig;

pub(crate) fn resolve_endpoint(model_location: &str, fallback: &EndpointConfig) -> EndpointConfig {
    let trimmed = model_location.trim();
    if has_http_scheme(trimmed) {
        let same_origin = extract_url_origin(trimmed)
            .zip(extract_url_origin(&fallback.base_url))
            .is_some_and(|(a, b)| a == b);
        EndpointConfig {
            base_url: trimmed.to_owned(),
            api_key: same_origin.then(|| fallback.api_key.clone()).flatten(),
        }
    } else {
        fallback.clone()
    }
}

pub(crate) fn ensure_bearer_transport_safe(
    url: &str,
    api_key: Option<&str>,
) -> Result<(), CoreError> {
    if api_key.is_none_or(|k| k.trim().is_empty()) {
        return Ok(());
    }
    let Some((scheme, host, _port)) = extract_url_origin(url) else {
        return Err(CoreError::Validation(
            "invalid endpoint URL for authenticated request".to_owned(),
        ));
    };
    if scheme == "https" || is_loopback_host(&host) {
        return Ok(());
    }
    Err(CoreError::Validation(format!(
        "refusing to send Bearer token over plaintext http:// to non-loopback host '{host}'; use https://"
    )))
}

pub(crate) fn extract_url_origin(raw: &str) -> Option<(String, String, u16)> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    let (scheme, default_port, rest) =
        if bytes.len() >= 8 && bytes[..8].eq_ignore_ascii_case(b"https://") {
            ("https", 443_u16, &trimmed[8..])
        } else if bytes.len() >= 7 && bytes[..7].eq_ignore_ascii_case(b"http://") {
            ("http", 80_u16, &trimmed[7..])
        } else {
            return None;
        };

    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty()
        || authority.contains('@')
        || authority.bytes().any(|b| b <= 0x20 || b == 0x7F)
    {
        return None;
    }

    let (host_raw, port) = if let Some(after_open) = authority.strip_prefix('[') {
        let (ipv6, after_close) = after_open.split_once(']')?;
        if ipv6.is_empty() {
            return None;
        }
        let port = match after_close {
            "" => default_port,
            rest_port => parse_port(rest_port.strip_prefix(':')?)?,
        };
        (format!("[{}]", ipv6.to_ascii_lowercase()), port)
    } else if let Some((h, p)) = authority.split_once(':') {
        if h.is_empty() {
            return None;
        }
        (h.to_ascii_lowercase(), parse_port(p)?)
    } else {
        (authority.to_ascii_lowercase(), default_port)
    };

    let host = host_raw.trim_end_matches('.').to_owned();
    if host.is_empty() {
        return None;
    }
    Some((scheme.to_owned(), host, port))
}

fn has_http_scheme(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() >= 7 && b[..7].eq_ignore_ascii_case(b"http://"))
        || (b.len() >= 8 && b[..8].eq_ignore_ascii_case(b"https://"))
}

fn parse_port(raw: &str) -> Option<u16> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse::<u16>().ok().filter(|&p| p > 0)
}

fn is_loopback_host(host: &str) -> bool {
    host == "127.0.0.1" || host == "localhost" || host == "[::1]"
}

pub(crate) async fn scan_gguf_directory(dir: &Path) -> Result<Vec<ModelDescriptor>, CoreError> {
    let mut entries = tokio::fs::read_dir(dir)
        .await
        .map_err(|_| CoreError::NotFound {
            entity: "models_directory".to_owned(),
            id: dir.display().to_string(),
        })?;

    let mut models = Vec::new();
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|err| CoreError::Backend {
            kind: BackendKind::LlamaServerLocal,
            message: format!("failed reading models directory {}: {err}", dir.display()),
        })?
    {
        let path = entry.path();
        let is_gguf = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"));
        if !is_gguf {
            continue;
        }
        let Ok(meta) = entry.metadata().await else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("model")
            .to_owned();
        models.push(ModelDescriptor {
            id: stem.clone(),
            display_name: stem,
            backend: BackendKind::LlamaServerLocal,
            location: path.display().to_string(),
            gguf: None,
            mmproj_path: None,
            supports_reasoning: false,
            supports_vision: false,
        });
    }
    models.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(models)
}
