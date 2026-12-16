use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;
use ym_api::{Track, YmClient};

const MAX_DURATION_DIFF_MS: u64 = 12_000;
const MAX_CACHE_ENTRIES: usize = 1000;

/// Verified community replacement manifest preset (`list_v2.json` or v1 `list.json`).
#[derive(Debug, Clone, Copy)]
pub struct KnownUncensorManifest {
    pub id: &'static str,
    pub name: &'static str,
    pub hint: &'static str,
    pub url: &'static str,
}

pub const KNOWN_UNCENSOR_MANIFESTS: &[KnownUncensorManifest] = &[
    KnownUncensorManifest {
        id: "fkcensor",
        name: "FkCensorData",
        hint: "~3 300 треков · база F_ckCensor",
        url: "https://raw.githubusercontent.com/fcensor-data/FkCensorData/main/list_v2.json",
    },
    KnownUncensorManifest {
        id: "ymcensure",
        name: "YMcensure Merged",
        hint: "~3 300 треков · объединённый индекс",
        url: "https://raw.githubusercontent.com/colm2dy/YMcensure/main/merged_list_v2.json",
    },
    KnownUncensorManifest {
        id: "volna",
        name: "Volna Uncensored",
        hint: "~2 700 треков · доп. база и зеркала",
        url: "https://raw.githubusercontent.com/Kamilhik/Volna-Uncensored-Data/main/list_v2.json",
    },
    KnownUncensorManifest {
        id: "fckcensor",
        name: "FckCensorData",
        hint: "~1 500 треков · база Hazzz895/FckCensor",
        url: "https://raw.githubusercontent.com/Hazzz895/FckCensorData/main/list_v2.json",
    },
    KnownUncensorManifest {
        id: "ymliberty",
        name: "YM Liberty DB",
        hint: "~1 500 треков · зеркало HuggingFace (v1)",
        url: "https://raw.githubusercontent.com/gagayhhad-tech/ym-liberty-db/main/list.json",
    },
    KnownUncensorManifest {
        id: "fckcensor_add",
        name: "FckCensor Additional",
        hint: "доп. комьюнити-подборка",
        url: "https://raw.githubusercontent.com/seuyh/FckCensorDataAdditional/main/list_v2.json",
    },
];

/// Status of an individual loaded manifest source.
#[derive(Debug, Clone)]
pub struct ManifestSourceStatus {
    pub url: String,
    pub track_count: usize,
    pub error: Option<String>,
}

/// Parsed replacement manifest following `list_v2.json` (`sources[].tracksStorages[]` and
/// `sources[].tracks[id].__fckCensor.audioSourceId`) or v1 `list.json` (`tracks` map).
#[derive(Debug, Clone, Default)]
pub struct ReplacementManifest {
    pub source_url: String,
    pub audio_urls: HashMap<String, Vec<String>>,
    pub audio_source_ids: HashMap<String, String>,
}

impl ReplacementManifest {
    pub fn unique_track_count(&self) -> usize {
        let mut keys: HashSet<&str> = self.audio_urls.keys().map(String::as_str).collect();
        keys.extend(self.audio_source_ids.keys().map(String::as_str));
        keys.len()
    }

    pub fn merge_from(&mut self, other: ReplacementManifest) {
        for (tid, urls) in other.audio_urls {
            for u in urls {
                push_unique_url(&mut self.audio_urls, tid.clone(), u);
            }
        }
        for (tid, alt_id) in other.audio_source_ids {
            self.audio_source_ids.entry(tid).or_insert(alt_id);
        }
    }
}

fn push_unique_url(map: &mut HashMap<String, Vec<String>>, id: String, url: String) {
    let urls = map.entry(id).or_default();
    if !urls.iter().any(|existing| existing == &url) {
        urls.push(url);
    }
}

fn normalize_manifest_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{}", trimmed.trim_start_matches('/'))
    }
}

fn json_id_string(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Parse a `list_v2.json` (`sources[]`) or v1 `list.json` (`tracks` map) replacement manifest.
pub fn parse_list_v2_manifest(json_str: &str, source_url: String) -> anyhow::Result<ReplacementManifest> {
    let root: serde_json::Value = serde_json::from_str(json_str)
        .map_err(|e| anyhow::anyhow!("Некорректный JSON манифеста: {e}"))?;

    let mut manifest = ReplacementManifest {
        source_url,
        ..Default::default()
    };

    if let Some(sources) = root.get("sources").and_then(|v| v.as_array()) {
        for src in sources {
            if let Some(tracks_obj) = src.get("tracks").and_then(|v| v.as_object()) {
                for (tid, val) in tracks_obj {
                    if let Some(alt_id) = val
                        .get("__fckCensor")
                        .and_then(|fc| fc.get("audioSourceId"))
                        .and_then(json_id_string)
                    {
                        manifest
                            .audio_source_ids
                            .entry(tid.clone())
                            .or_insert(alt_id);
                    }
                }
            }

            if let Some(storages) = src.get("tracksStorages").and_then(|v| v.as_array()) {
                for storage in storages {
                    let url_template = storage.get("urlTemplate").and_then(|v| v.as_str());

                    if let (Some(tmpl), Some(track_ids)) = (
                        url_template,
                        storage.get("trackIds").and_then(|v| v.as_array()),
                    ) {
                        for item in track_ids {
                            let tid = json_id_string(item)
                                .or_else(|| item.get("id").and_then(json_id_string));
                            if let Some(id) = tid {
                                let url = normalize_manifest_url(&tmpl.replace("%%", &id));
                                push_unique_url(&mut manifest.audio_urls, id, url);
                            }
                        }
                    }

                    if let Some(repl_obj) = storage.get("tracks").and_then(|v| v.as_object()) {
                        for (tid, repl) in repl_obj {
                            let raw_val = json_id_string(repl)
                                .or_else(|| repl.get("url").and_then(json_id_string));
                            if let Some(raw) = raw_val {
                                let resolved = if !raw.contains("://") {
                                    if let Some(tmpl) = url_template {
                                        normalize_manifest_url(&tmpl.replace("%%", &raw))
                                    } else {
                                        normalize_manifest_url(&raw)
                                    }
                                } else {
                                    normalize_manifest_url(&raw)
                                };
                                push_unique_url(&mut manifest.audio_urls, tid.clone(), resolved);
                            }
                        }
                    }
                }
            }
        }
        return Ok(manifest);
    }

    if let Some(tracks_obj) = root.get("tracks").and_then(|v| v.as_object()) {
        for (tid, val) in tracks_obj {
            let raw_val =
                json_id_string(val).or_else(|| val.get("url").and_then(json_id_string));
            if let Some(raw) = raw_val {
                let resolved = normalize_manifest_url(&raw);
                push_unique_url(&mut manifest.audio_urls, tid.clone(), resolved);
            }
        }
        return Ok(manifest);
    }

    Err(anyhow::anyhow!(
        "Неизвестный формат манифеста (ожидается list_v2.json или list.json)"
    ))
}

/// Load a `list_v2.json` replacement manifest from an HTTP(S) URL or local JSON file path.
pub async fn load_manifest(http: &reqwest::Client, url_or_path: &str) -> anyhow::Result<ReplacementManifest> {
    let src = url_or_path.trim();
    if src.is_empty() {
        return Ok(ReplacementManifest::default());
    }
    let raw = if src.starts_with("http://") || src.starts_with("https://") {
        http.get(src)
            .timeout(Duration::from_secs(15))
            .send()
            .await?
            .error_for_status()?
            .text()
            .await?
    } else {
        let path = if let Some(rest) = src.strip_prefix("~/") {
            dirs::home_dir()
                .map(|h| h.join(rest))
                .unwrap_or_else(|| PathBuf::from(src))
        } else {
            PathBuf::from(src)
        };
        tokio::fs::read_to_string(&path).await?
    };
    parse_list_v2_manifest(&raw, src.to_string())
}

/// Load multiple manifests concurrently and merge them preserving priority order of `urls`.
pub async fn load_manifests(
    http: &reqwest::Client,
    urls: &[String],
) -> (ReplacementManifest, Vec<ManifestSourceStatus>) {
    let mut join_set = tokio::task::JoinSet::new();
    for (idx, raw_url) in urls.iter().enumerate() {
        let cli = http.clone();
        let u = raw_url.trim().to_string();
        join_set.spawn(async move {
            let res = load_manifest(&cli, &u).await;
            (idx, u, res)
        });
    }

    let mut ordered: Vec<(String, anyhow::Result<ReplacementManifest>)> = urls
        .iter()
        .map(|u| (u.trim().to_string(), Err(anyhow::anyhow!("Отменено"))))
        .collect();
    while let Some(joined) = join_set.join_next().await {
        if let Ok((idx, u, res)) = joined {
            if let Some(slot) = ordered.get_mut(idx) {
                *slot = (u, res);
            }
        }
    }

    let mut merged = ReplacementManifest::default();
    let mut statuses = Vec::with_capacity(ordered.len());
    for (u, res) in ordered {
        match res {
            Ok(m) => {
                let cnt = m.unique_track_count();
                if merged.source_url.is_empty() {
                    merged.source_url = u.clone();
                }
                merged.merge_from(m);
                statuses.push(ManifestSourceStatus {
                    url: u,
                    track_count: cnt,
                    error: None,
                });
            }
            Err(e) => {
                let msg: String = e.to_string().chars().take(100).collect();
                statuses.push(ManifestSourceStatus {
                    url: u,
                    track_count: 0,
                    error: Some(msg),
                });
            }
        }
    }
    (merged, statuses)
}

const SUFFIX_MARKERS: &[&str] = &[
    "clean",
    "radio edit",
    "radio version",
    "edited",
    "censored",
    "explicit",
    "uncensored",
    "remaster",
    "feat.",
    "feat ",
    "ft.",
    "ft ",
    "with ",
    "album version",
    "single version",
    "clean version",
    "explicit version",
    "deluxe",
    "bonus track",
    "original mix",
    "цензур",
];

/// Normalize a track title by lowercasing, stripping common parenthetical/bracket edition
/// and feature suffixes (e.g. `(Clean)`, `(Radio Edit)`, `(Edited)`, `(Censored)`,
/// `(Explicit)`, `(Remastered ...)`, `(feat. ...)`), and trimming trailing punctuation
/// and excess whitespace.
pub fn base_title(title: &str) -> String {
    let mut s = title.trim().to_lowercase();

    // Strip trailing parenthetical `(...)` or bracket `[...]` suffixes that carry
    // edition / censorship / remaster / featured-artist tags.
    loop {
        let trimmed = trim_edge_separators(&s);
        if trimmed.len() != s.len() {
            s = trimmed.to_string();
        }

        if let Some(stripped) = strip_trailing_enclosed(&s, '(', ')') {
            s = stripped.to_string();
            continue;
        }
        if let Some(stripped) = strip_trailing_enclosed(&s, '[', ']') {
            s = stripped.to_string();
            continue;
        }
        if let Some(stripped) = strip_trailing_dash_suffix(&s) {
            s = stripped.to_string();
            continue;
        }
        break;
    }

    let cleaned = trim_edge_separators(&s);
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Returns `true` when `candidate` is an available explicit catalog twin of `track`:
/// different track ID, available, explicit, same primary artist (by ID, or case-insensitive
/// name if either ID is empty), same normalized `base_title`, and duration within 12 seconds.
pub fn is_explicit_twin(track: &Track, candidate: &Track) -> bool {
    if candidate.id.is_empty() || candidate.id == track.id {
        return false;
    }
    if !candidate.available || !candidate.is_explicit() {
        return false;
    }

    let (Some(track_artist), Some(cand_artist)) =
        (track.artists.first(), candidate.artists.first())
    else {
        return false;
    };

    let same_artist = if !track_artist.id.is_empty() && !cand_artist.id.is_empty() {
        track_artist.id == cand_artist.id
    } else {
        let t_name = track_artist.name.trim().to_lowercase();
        let c_name = cand_artist.name.trim().to_lowercase();
        !t_name.is_empty() && t_name == c_name
    };
    if !same_artist {
        return false;
    }

    let track_base = base_title(&track.title);
    let cand_base = base_title(&candidate.title);
    if track_base.is_empty() || track_base != cand_base {
        return false;
    }

    candidate.duration_ms.abs_diff(track.duration_ms) <= MAX_DURATION_DIFF_MS
}

/// Attempt to resolve a clean/substituted track to its official Yandex Music original or
/// explicit catalog twin.
///
/// Returns `(resolved_track, Some("original" | "explicit"))` when upgraded, or
/// `(track.clone(), None)` when no official replacement is needed or found.
pub async fn resolve_original_track(
    cli: &YmClient,
    track: &Track,
    cache: &RwLock<HashMap<String, Option<Track>>>,
) -> (Track, Option<&'static str>) {
    if let Some(orig) = track.substituted.as_deref() {
        if orig.available
            && !orig.id.is_empty()
            && orig.id != track.id
            && (orig.is_explicit() || !track.available)
        {
            return (orig.clone(), Some("original"));
        }
    }

    if !track.is_clean_version() {
        return (track.clone(), None);
    }

    if let Some(cached) = cache.read().get(&track.id).cloned() {
        return match cached {
            Some(twin) => (twin, Some("explicit")),
            None => (track.clone(), None),
        };
    }

    let query = format!("{} {}", track.artist_names(), base_title(&track.title));
    let found = match cli.search(&query, "track", 0).await {
        Ok(resp) => resp
            .tracks
            .into_iter()
            .flat_map(|bucket| bucket.results)
            .find(|candidate| is_explicit_twin(track, candidate)),
        Err(err) => {
            tracing::debug!("uncensor search failed for track {}: {err}", track.id);
            return (track.clone(), None);
        }
    };

    {
        let mut guard = cache.write();
        if guard.len() >= MAX_CACHE_ENTRIES && !guard.contains_key(&track.id) {
            guard.clear();
        }
        guard.insert(track.id.clone(), found.clone());
    }

    match found {
        Some(twin) => (twin, Some("explicit")),
        None => (track.clone(), None),
    }
}

fn is_suffix_marker(inner: &str) -> bool {
    let normalized = inner.trim();
    if normalized.is_empty() {
        return true;
    }
    SUFFIX_MARKERS.iter().any(|marker| normalized.contains(marker))
}

fn strip_trailing_enclosed(s: &str, open: char, close: char) -> Option<&str> {
    if !s.ends_with(close) {
        return None;
    }
    let open_idx = s.rfind(open)?;
    let inner = &s[open_idx + open.len_utf8()..s.len() - close.len_utf8()];
    if is_suffix_marker(inner) {
        Some(s[..open_idx].trim_end())
    } else {
        None
    }
}

fn strip_trailing_dash_suffix(s: &str) -> Option<&str> {
    for sep in [" - ", " – ", " — "] {
        if let Some(idx) = s.rfind(sep) {
            let tail = s[idx + sep.len()..].trim();
            if is_suffix_marker(tail) {
                return Some(s[..idx].trim_end());
            }
        }
    }
    None
}

fn trim_edge_separators(s: &str) -> &str {
    s.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, '-' | '–' | '—' | ':' | ';' | ',' | '.' | '/' | '|')
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ym_api::Artist;

    fn make_track(
        id: &str,
        title: &str,
        artist_id: &str,
        artist_name: &str,
        duration_ms: u64,
        available: bool,
        content_warning: Option<&str>,
    ) -> Track {
        Track {
            id: id.to_string(),
            title: title.to_string(),
            duration_ms,
            available,
            artists: vec![Artist {
                id: artist_id.to_string(),
                name: artist_name.to_string(),
                ..Default::default()
            }],
            content_warning: content_warning.map(str::to_string),
            ..Default::default()
        }
    }

    #[test]
    fn base_title_strips_edition_and_feature_suffixes() {
        assert_eq!(base_title("Sicko Mode (Clean)"), "sicko mode");
        assert_eq!(base_title("HUMBLE. (Radio Edit)"), "humble");
        assert_eq!(
            base_title("Goosebumps (feat. Kendrick Lamar) [Explicit]"),
            "goosebumps"
        );
        assert_eq!(
            base_title("Lose Yourself (Remastered 2018) (Edited)"),
            "lose yourself"
        );
        assert_eq!(
            base_title("In Da Club - Clean Version"),
            "in da club"
        );
        assert_eq!(
            base_title("  N.Y. State of Mind (Censored) — "),
            "n.y. state of mind"
        );
        // Non-edition parenthetical in main title is preserved.
        assert_eq!(
            base_title("(Don't Fear) The Reaper (Remastered 2001)"),
            "(don't fear) the reaper"
        );
    }

    #[test]
    fn is_explicit_twin_matches_valid_explicit_counterpart() {
        let clean = make_track(
            "1001",
            "Starboy (Clean)",
            "art-1",
            "The Weeknd",
            230_000,
            true,
            Some("clean"),
        );
        let explicit = make_track(
            "1002",
            "Starboy (Explicit)",
            "art-1",
            "The Weeknd",
            235_000,
            true,
            Some("explicit"),
        );

        assert!(is_explicit_twin(&clean, &explicit));
    }

    #[test]
    fn is_explicit_twin_rejects_mismatches() {
        let clean = make_track(
            "1001",
            "Starboy (Clean)",
            "art-1",
            "The Weeknd",
            230_000,
            true,
            Some("clean"),
        );

        // Same ID
        let same_id = make_track(
            "1001",
            "Starboy",
            "art-1",
            "The Weeknd",
            230_000,
            true,
            Some("explicit"),
        );
        assert!(!is_explicit_twin(&clean, &same_id));

        // Unavailable
        let unavailable = make_track(
            "1002",
            "Starboy",
            "art-1",
            "The Weeknd",
            230_000,
            false,
            Some("explicit"),
        );
        assert!(!is_explicit_twin(&clean, &unavailable));

        // Not explicit
        let not_explicit = make_track(
            "1002",
            "Starboy",
            "art-1",
            "The Weeknd",
            230_000,
            true,
            Some("clean"),
        );
        assert!(!is_explicit_twin(&clean, &not_explicit));

        // Different artist ID
        let diff_artist = make_track(
            "1002",
            "Starboy",
            "art-999",
            "The Weeknd",
            230_000,
            true,
            Some("explicit"),
        );
        assert!(!is_explicit_twin(&clean, &diff_artist));

        // Duration delta > 12s
        let too_long = make_track(
            "1002",
            "Starboy",
            "art-1",
            "The Weeknd",
            245_000,
            true,
            Some("explicit"),
        );
        assert!(!is_explicit_twin(&clean, &too_long));

        // Fallback to case-insensitive name match when ID is empty
        let clean_no_id = make_track(
            "1001",
            "Starboy (Radio Edit)",
            "",
            "The Weeknd",
            230_000,
            true,
            Some("clean"),
        );
        let explicit_case_diff = make_track(
            "1002",
            "Starboy",
            "",
            "the weeknd",
            230_500,
            true,
            Some("explicit"),
        );
        assert!(is_explicit_twin(&clean_no_id, &explicit_case_diff));
    }

    #[tokio::test]
    async fn resolve_original_track_skips_non_explicit_substituted_when_track_playable() {
        let cli = YmClient::new("dummy_token", 0).unwrap();
        let cache = RwLock::new(HashMap::new());
        let mut playable = make_track(
            "2001",
            "Монетка",
            "art-1",
            "ЛСП",
            180_000,
            true,
            None,
        );
        playable.substituted = Some(Box::new(make_track(
            "9999",
            "Монетка",
            "art-1",
            "ЛСП",
            180_000,
            true,
            None,
        )));

        let (resolved, tag) = resolve_original_track(&cli, &playable, &cache).await;
        assert_eq!(resolved.id, "2001");
        assert!(tag.is_none());

        // Unavailable playable track falls back to available substituted original
        let mut blocked = playable.clone();
        blocked.available = false;
        let (resolved2, tag2) = resolve_original_track(&cli, &blocked, &cache).await;
        assert_eq!(resolved2.id, "9999");
        assert_eq!(tag2, Some("original"));
    }

    #[test]
    fn parse_list_v2_manifest_handles_storages_and_audio_source_ids() {
        let json = r#"{
            "sources": [
                {
                    "tracks": {
                        "111": { "__fckCensor": { "audioSourceId": 999 } },
                        "222": { "__fckCensor": { "audioSourceId": "888" } }
                    },
                    "tracksStorages": [
                        {
                            "urlTemplate": "raw.githubusercontent.com/example/repo/main/tracks/%%",
                            "trackIds": [31192330, { "id": 123456, "durationMs": 180000 }],
                            "tracks": {
                                "555": "custom/555.mp3",
                                "666": { "url": "https://cdn.example.com/666.flac", "durationMs": 200000 }
                            }
                        },
                        {
                            "urlTemplate": "mirror.example.com/tracks/%%.mp3",
                            "trackIds": [31192330]
                        }
                    ]
                }
            ]
        }"#;
        let m = parse_list_v2_manifest(json, "https://example.com/list_v2.json".into()).unwrap();
        assert_eq!(m.audio_source_ids.get("111").map(String::as_str), Some("999"));
        assert_eq!(m.audio_source_ids.get("222").map(String::as_str), Some("888"));
        assert_eq!(
            m.audio_urls.get("31192330").map(Vec::as_slice),
            Some(
                &[
                    "https://raw.githubusercontent.com/example/repo/main/tracks/31192330".to_string(),
                    "https://mirror.example.com/tracks/31192330.mp3".to_string(),
                ][..]
            )
        );
        assert_eq!(
            m.audio_urls.get("123456").map(Vec::as_slice),
            Some(&["https://raw.githubusercontent.com/example/repo/main/tracks/123456".to_string()][..])
        );
        assert_eq!(
            m.audio_urls.get("555").map(Vec::as_slice),
            Some(&["https://raw.githubusercontent.com/example/repo/main/tracks/custom/555.mp3".to_string()][..])
        );
        assert_eq!(
            m.audio_urls.get("666").map(Vec::as_slice),
            Some(&["https://cdn.example.com/666.flac".to_string()][..])
        );
    }

    #[test]
    fn parse_v1_list_json_and_merge_manifests_preserves_priority() {
        let v1_json = r#"{
            "tracks": {
                "31192330": "https://hf.example/31192330.mp3",
                "777": { "url": "cdn.example/777.flac" }
            }
        }"#;
        let v1 = parse_list_v2_manifest(v1_json, "https://hf.example/list.json".into()).unwrap();
        assert_eq!(v1.unique_track_count(), 2);
        assert_eq!(
            v1.audio_urls.get("777").map(Vec::as_slice),
            Some(&["https://cdn.example/777.flac".to_string()][..])
        );

        let v2_json = r#"{
            "sources": [{
                "tracks": { "111": { "__fckCensor": { "audioSourceId": "999" } } },
                "tracksStorages": [{
                    "urlTemplate": "mirror2.example/%%.mp3",
                    "trackIds": [31192330, 888]
                }]
            }]
        }"#;
        let v2 = parse_list_v2_manifest(v2_json, "https://mirror2.example/list_v2.json".into()).unwrap();
        let mut merged = v1;
        merged.merge_from(v2);
        assert_eq!(merged.unique_track_count(), 4);
        assert_eq!(
            merged.audio_urls.get("31192330").map(Vec::as_slice),
            Some(
                &[
                    "https://hf.example/31192330.mp3".to_string(),
                    "https://mirror2.example/31192330.mp3".to_string(),
                ][..]
            )
        );
        assert_eq!(merged.audio_source_ids.get("111").map(String::as_str), Some("999"));
    }
}
