use anyhow::{anyhow, Result};
use serde_json::json;
use std::time::Duration;
use noctune_api::Track;

const LIGHT_PUSH_TIMEOUT: Duration = Duration::from_secs(3);

/// Extract a representative `[r, g, b]` color for a track.
///
/// Prefers `track.derived_colors` in order `accent` -> `mini_player` -> `average`,
/// falling back to a tasteful deterministic hash-derived RGB when absent or unparseable.
pub fn extract_track_rgb(track: &Track) -> [u8; 3] {
    if let Some(dc) = track.derived_colors.as_ref() {
        for candidate in [
            dc.accent.as_deref(),
            dc.mini_player.as_deref(),
            dc.average.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if let Some(rgb) = parse_hex_rgb(candidate) {
                return rgb;
            }
        }
    }

    deterministic_fallback_rgb(track)
}

/// Push an RGB color to configured WLED and/or Home Assistant lighting endpoints.
///
/// Returns the number of endpoints successfully updated, or an error if no endpoint is
/// configured or every configured endpoint fails.
pub async fn push_dynamic_lights(
    http: &reqwest::Client,
    wled_url: &str,
    ha_url: &str,
    ha_token: &str,
    ha_entity: &str,
    rgb: [u8; 3],
) -> Result<usize> {
    let wled_trimmed = wled_url.trim();
    let ha_url_trimmed = ha_url.trim();
    let ha_token_trimmed = ha_token.trim();
    let ha_entity_trimmed = ha_entity.trim();

    let has_wled = !wled_trimmed.is_empty();
    let has_ha =
        !ha_url_trimmed.is_empty() && !ha_token_trimmed.is_empty() && !ha_entity_trimmed.is_empty();

    if !has_wled && !has_ha {
        anyhow::bail!("No dynamic lighting endpoints configured");
    }

    let wled_fut = async {
        if !has_wled {
            return None;
        }
        let base = normalize_base_url(wled_trimmed);
        let endpoint = format!("{base}/json/state");
        let payload = json!({
            "on": true,
            "seg": [
                {
                    "col": [[rgb[0], rgb[1], rgb[2]]]
                }
            ]
        });

        match http
            .post(&endpoint)
            .timeout(LIGHT_PUSH_TIMEOUT)
            .json(&payload)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => Some(Ok(())),
            Ok(resp) => {
                let status = resp.status();
                let err = anyhow!("WLED returned HTTP {}", status.as_u16());
                tracing::warn!("Dynamic lights WLED error ({endpoint}): {err}");
                Some(Err(err))
            }
            Err(err) => {
                tracing::warn!("Dynamic lights WLED request failed ({endpoint}): {err}");
                Some(Err(err.into()))
            }
        }
    };

    let ha_fut = async {
        if !has_ha {
            return None;
        }
        let base = normalize_base_url(ha_url_trimmed);
        let endpoint = format!("{base}/api/services/light/turn_on");
        let payload = json!({
            "entity_id": ha_entity_trimmed,
            "rgb_color": [rgb[0], rgb[1], rgb[2]],
            "transition": 1
        });

        match http
            .post(&endpoint)
            .timeout(LIGHT_PUSH_TIMEOUT)
            .header("Authorization", format!("Bearer {ha_token_trimmed}"))
            .json(&payload)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => Some(Ok(())),
            Ok(resp) => {
                let status = resp.status();
                let err = anyhow!("Home Assistant returned HTTP {}", status.as_u16());
                tracing::warn!("Dynamic lights Home Assistant error ({endpoint}): {err}");
                Some(Err(err))
            }
            Err(err) => {
                tracing::warn!("Dynamic lights Home Assistant request failed ({endpoint}): {err}");
                Some(Err(err.into()))
            }
        }
    };

    let (wled_res, ha_res) = tokio::join!(wled_fut, ha_fut);

    let mut succeeded = 0usize;
    let mut last_err: Option<anyhow::Error> = None;
    for res in [wled_res, ha_res].into_iter().flatten() {
        match res {
            Ok(()) => succeeded += 1,
            Err(err) => last_err = Some(err),
        }
    }

    if succeeded > 0 {
        Ok(succeeded)
    } else {
        Err(last_err.unwrap_or_else(|| anyhow!("All dynamic lighting endpoints failed")))
    }
}

fn normalize_base_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    let bytes = trimmed.as_bytes();
    let has_scheme = bytes
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"http://"))
        || bytes
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"https://"));
    if has_scheme {
        trimmed.to_string()
    } else {
        format!("http://{trimmed}")
    }
}

fn parse_hex_rgb(input: &str) -> Option<[u8; 3]> {
    let hex = input.trim().strip_prefix('#').unwrap_or(input.trim());
    if !hex.is_ascii() {
        return None;
    }
    match hex.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some([r, g, b])
        }
        8 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let _a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some([r, g, b])
        }
        3 => {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            Some([r, g, b])
        }
        _ => None,
    }
}

fn deterministic_fallback_rgb(track: &Track) -> [u8; 3] {
    // FNV-1a 64-bit hash over track identity for stable, cross-run color derivation.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in [
        track.id.as_str(),
        "|",
        track.title.as_str(),
        "|",
        track
            .artists
            .first()
            .map(|a| a.name.as_str())
            .unwrap_or(""),
    ] {
        for &b in part.as_bytes() {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    let hue = (hash % 360) as f32;
    let sat = 0.62 + (((hash >> 16) % 20) as f32 / 100.0); // 0.62..0.81
    let val = 0.76 + (((hash >> 32) % 16) as f32 / 100.0); // 0.76..0.91
    hsv_to_rgb(hue, sat, val)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> [u8; 3] {
    let c = v * s;
    let sector = (h / 60.0) % 6.0;
    let x = c * (1.0 - (sector % 2.0 - 1.0).abs());
    let m = v - c;

    let (r1, g1, b1) = match sector as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };

    [
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use noctune_api::{Artist, DerivedColors};

    #[test]
    fn extract_track_rgb_uses_derived_color_priority() {
        let track = Track {
            id: "101".into(),
            title: "Neon".into(),
            derived_colors: Some(DerivedColors {
                accent: Some("#FF3366".into()),
                mini_player: Some("#112233".into()),
                average: Some("#445566".into()),
                wave_text: None,
            }),
            ..Default::default()
        };
        assert_eq!(extract_track_rgb(&track), [0xFF, 0x33, 0x66]);

        let fallback_mini = Track {
            derived_colors: Some(DerivedColors {
                accent: Some("not-a-color".into()),
                mini_player: Some("#10a0f0".into()),
                average: Some("#445566".into()),
                wave_text: None,
            }),
            ..track.clone()
        };
        assert_eq!(extract_track_rgb(&fallback_mini), [0x10, 0xA0, 0xF0]);

        let fallback_avg = Track {
            derived_colors: Some(DerivedColors {
                accent: None,
                mini_player: Some("".into()),
                average: Some("22cc88".into()),
                wave_text: None,
            }),
            ..track
        };
        assert_eq!(extract_track_rgb(&fallback_avg), [0x22, 0xCC, 0x88]);
    }

    #[test]
    fn extract_track_rgb_deterministic_fallback_when_absent() {
        let track = Track {
            id: "424242".into(),
            title: "Midnight City".into(),
            artists: vec![Artist {
                id: "1".into(),
                name: "M83".into(),
                ..Default::default()
            }],
            derived_colors: None,
            ..Default::default()
        };

        let first = extract_track_rgb(&track);
        let second = extract_track_rgb(&track);
        assert_eq!(first, second);
        // Should be visibly bright (max channel >= 190 given v >= 0.76)
        assert!(first.into_iter().max().unwrap() >= 190);
    }

    #[test]
    fn parse_hex_rgb_handles_formats_and_rejects_invalid() {
        assert_eq!(parse_hex_rgb("#00ff7f"), Some([0, 255, 127]));
        assert_eq!(parse_hex_rgb(" #ABCDEF "), Some([0xAB, 0xCD, 0xEF]));
        assert_eq!(parse_hex_rgb("#f0a"), Some([0xFF, 0x00, 0xAA]));
        assert_eq!(parse_hex_rgb("#112233cc"), Some([0x11, 0x22, 0x33]));
        assert_eq!(parse_hex_rgb("#12345"), None);
        assert_eq!(parse_hex_rgb("#GGGGGG"), None);
    }

    #[test]
    fn normalize_base_url_handles_case_and_unicode() {
        assert_eq!(normalize_base_url("HTTPS://ha.local/"), "HTTPS://ha.local");
        assert_eq!(normalize_base_url("HTTP://wled.local///"), "HTTP://wled.local");
        assert_eq!(normalize_base_url("wled.local/"), "http://wled.local");
        assert_eq!(normalize_base_url("ф"), "http://ф");
    }
}
