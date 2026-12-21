use crate::{ProtoError, Result};

/// Normalize a user-provided or configured relay URL into its HTTP(S) base URL
/// (without trailing `/v1/ws` or trailing `/`).
///
/// - `wss://host/path/v1/ws` -> `https://host/path`
/// - `ws://host:8787/` -> `http://host:8787`
/// - `https://host/` -> `https://host`
pub fn normalize_relay_http_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ProtoError::InvalidUrl("relay URL is empty".to_string()));
    }

    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("wss://") {
        ("https://", r)
    } else if let Some(r) = trimmed.strip_prefix("ws://") {
        ("http://", r)
    } else if let Some(r) = trimmed.strip_prefix("https://") {
        ("https://", r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        ("http://", r)
    } else {
        return Err(ProtoError::InvalidUrl(format!(
            "unsupported relay URL scheme: {trimmed}"
        )));
    };

    let clean_rest = rest.trim_end_matches('/');
    let clean_rest = clean_rest
        .strip_suffix("/v1/ws")
        .unwrap_or(clean_rest)
        .trim_end_matches('/');

    let host_part = clean_rest.split('/').next().unwrap_or("");
    if host_part.is_empty() || host_part.chars().any(char::is_whitespace) {
        return Err(ProtoError::InvalidUrl(format!(
            "invalid host in relay URL: {trimmed}"
        )));
    }

    Ok(format!("{scheme}{clean_rest}"))
}

/// Normalize a user-provided or configured relay URL into its WebSocket `/v1/ws` URL.
///
/// - `https://host` -> `wss://host/v1/ws`
/// - `http://host:8787` -> `ws://host:8787/v1/ws`
/// - `wss://host/v1/ws` -> `wss://host/v1/ws`
pub fn normalize_relay_ws_url(raw: &str) -> Result<String> {
    let http_base = normalize_relay_http_url(raw)?;
    if let Some(rest) = http_base.strip_prefix("https://") {
        Ok(format!("wss://{rest}/v1/ws"))
    } else if let Some(rest) = http_base.strip_prefix("http://") {
        Ok(format!("ws://{rest}/v1/ws"))
    } else {
        Err(ProtoError::InvalidUrl(format!(
            "unexpected normalized HTTP URL: {http_base}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_http_and_ws_roundtrip() {
        assert_eq!(
            normalize_relay_http_url("wss://connect.noctune.app/v1/ws").unwrap(),
            "https://connect.noctune.app"
        );
        assert_eq!(
            normalize_relay_http_url("ws://127.0.0.1:8787/v1/ws/").unwrap(),
            "http://127.0.0.1:8787"
        );
        assert_eq!(
            normalize_relay_ws_url("https://connect.noctune.app/").unwrap(),
            "wss://connect.noctune.app/v1/ws"
        );
        assert_eq!(
            normalize_relay_ws_url("http://127.0.0.1:8787").unwrap(),
            "ws://127.0.0.1:8787/v1/ws"
        );
        assert_eq!(
            normalize_relay_ws_url("wss://relay.example.com/sub/v1/ws").unwrap(),
            "wss://relay.example.com/sub/v1/ws"
        );
    }

    #[test]
    fn reject_invalid_urls() {
        assert!(normalize_relay_http_url("").is_err());
        assert!(normalize_relay_http_url("ftp://example.com").is_err());
        assert!(normalize_relay_http_url("https://").is_err());
        assert!(normalize_relay_ws_url("https://bad host.com").is_err());
    }
}
