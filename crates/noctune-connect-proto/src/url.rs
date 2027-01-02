use crate::{ProtoError, Result};

fn is_valid_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u16>().is_ok_and(|p| p > 0)
}

fn is_valid_authority(authority: &str) -> bool {
    if authority.is_empty() || authority.contains('\\') {
        return false;
    }
    if let Some(after_open) = authority.strip_prefix('[') {
        let Some((ipv6_host, tail)) = after_open.split_once(']') else {
            return false;
        };
        if ipv6_host.parse::<std::net::Ipv6Addr>().is_err() {
            return false;
        }
        if tail.is_empty() {
            true
        } else {
            tail.strip_prefix(':').is_some_and(is_valid_port)
        }
    } else {
        let (host, port_opt) = match authority.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        };
        if host.is_empty() || host.contains(['[', ']', '%']) {
            return false;
        }
        port_opt.is_none_or(is_valid_port)
    }
}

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

    if trimmed.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ProtoError::InvalidUrl(format!(
            "relay URL contains whitespace or control characters: {trimmed}"
        )));
    }
    if trimmed.contains(['?', '#', '@']) {
        return Err(ProtoError::InvalidUrl(format!(
            "relay URL must not contain query, fragment, or userinfo: {trimmed}"
        )));
    }

    let (scheme_raw, rest) = trimmed
        .split_once("://")
        .ok_or_else(|| ProtoError::InvalidUrl(format!("unsupported relay URL scheme: {trimmed}")))?;

    let scheme = if scheme_raw.eq_ignore_ascii_case("wss") || scheme_raw.eq_ignore_ascii_case("https")
    {
        "https://"
    } else if scheme_raw.eq_ignore_ascii_case("ws") || scheme_raw.eq_ignore_ascii_case("http") {
        "http://"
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

    let authority = clean_rest.split('/').next().unwrap_or("");
    if !is_valid_authority(authority) {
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
        assert_eq!(
            normalize_relay_http_url("HTTPS://connect.noctune.app/v1/ws").unwrap(),
            "https://connect.noctune.app"
        );
        assert_eq!(
            normalize_relay_ws_url("WSS://relay.example.com/").unwrap(),
            "wss://relay.example.com/v1/ws"
        );
        assert_eq!(
            normalize_relay_http_url("HTTP://127.0.0.1:8787/").unwrap(),
            "http://127.0.0.1:8787"
        );
        assert_eq!(
            normalize_relay_ws_url("WS://127.0.0.1:8787/v1/ws").unwrap(),
            "ws://127.0.0.1:8787/v1/ws"
        );
        assert_eq!(
            normalize_relay_http_url("wss://[::1]:8787/v1/ws").unwrap(),
            "https://[::1]:8787"
        );
        assert_eq!(
            normalize_relay_ws_url("https://[::1]").unwrap(),
            "wss://[::1]/v1/ws"
        );
    }

    #[test]
    fn reject_invalid_urls() {
        for bad in [
            "",
            "ftp://example.com",
            "https://",
            "https:///v1/ws",
            "https://bad host.com",
            "https://example.com/bad path",
            "https://example.com/bad\tpath",
            "https://example.com/bad\npath",
            "https://example.com/bad\x7fpath",
            "https://relay.example.com?token=1",
            "https://relay.example.com/v1/ws?token=1",
            "https://relay.example.com#frag",
            "https://user:pass@relay.example.com",
            "https://:8080",
            "https://:8080/v1/ws",
            "https://example.com:",
            "https://example.com:abc",
            "https://example.com:0",
            "https://example.com:99999",
            "https://example.com:80:90",
            "https://[::1",
            "https://[]",
            "https://[]:8080",
            "https://[::1]:",
            "https://[::1]extra",
            "https://evil.com\\path",
            "https://%65xample.com",
        ] {
            assert!(
                normalize_relay_http_url(bad).is_err(),
                "expected invalid URL to fail: {bad:?}"
            );
            assert!(
                normalize_relay_ws_url(bad).is_err(),
                "expected invalid WS URL to fail: {bad:?}"
            );
        }
    }
}
