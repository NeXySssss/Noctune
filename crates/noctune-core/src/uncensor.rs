use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;
use noctune_api::{Track, NoctuneApiClient};

const MAX_DURATION_DIFF_MS: u64 = 12_000;
const MAX_CACHE_ENTRIES: usize = 1000;
const MAX_LOCAL_SCAN_DEPTH: usize = 4;

/// Audio file extensions accepted when scanning a local replacement directory.
/// Strictly matches formats decodable by `noctune-audio`'s compiled `symphonia` features
/// (`flac`, `mp3`, `isomp4`+`aac`/`alac`, `ogg`+`vorbis`, `wav`+`pcm`/`adpcm`, `mkv`).
pub const LOCAL_AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "mp3", "m4a", "mp4", "ogg", "wav", "mka",
];

/// Classification of a candidate catalog version returned by [`search_original_candidates`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UncensorCandidateKind {
    /// Official Yandex `track.substituted` original counterpart.
    SubstitutedOriginal,
    /// Exact explicit catalog twin (same primary artist, normalized title, duration <= 12s).
    ExplicitTwin,
    /// Other available Yandex catalog edition matching artist & normalized title.
    CatalogAlternative,
}

/// A candidate Yandex Music catalog track offered for manual version replacement.
#[derive(Debug, Clone, PartialEq)]
pub struct UncensorCandidate {
    pub track: Track,
    pub kind: UncensorCandidateKind,
}

/// Discovered local audio file on device storage for per-track local replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalAudioFile {
    pub path: PathBuf,
    pub file_name: String,
    pub codec: String,
    pub size_bytes: u64,
    pub score: u32,
}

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
        if let Ok((idx, u, res)) = joined
            && let Some(slot) = ordered.get_mut(idx) {
                *slot = (u, res);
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

/// Returns `true` when Yandex Music attached a censorship / clean-edit disclaimer to a track.
/// Explicitly ignores non-censorship markers such as `"explicit"`, `"age18"`, or `"foreignAgent"`.
pub fn has_censorship_disclaimer(disclaimers: &[String]) -> bool {
    disclaimers.iter().any(|d| {
        let lower = d.trim().to_ascii_lowercase();
        !lower.is_empty()
            && (lower.contains("censor")
                || lower.contains("clean")
                || lower.contains("edited")
                || lower.contains("цензур")
                || lower.contains("вырезан"))
    })
}

/// Returns `true` when a YouTube track title explicitly denotes a clean / radio-edited / censored cut.
pub fn yt_title_looks_clean(title: &str) -> bool {
    let lower = title.to_lowercase();
    lower.contains("(clean")
        || lower.contains("[clean")
        || lower.contains("clean version")
        || lower.contains("clean edit")
        || lower.contains("radio edit")
        || lower.contains("radio version")
        || lower.contains("(censored")
        || lower.contains("[censored")
        || lower.contains("без мата")
        || lower.contains("цензур")
}

/// Pure predicate governing when Auto-Uncensor (`YT UNCUT`) is permitted to replace a YM track
/// via YouTube Music. Intact YM tracks and tracks with an existing YM twin MUST return `false`.
pub fn should_trigger_yt_uncensor(
    uncensor_enabled: bool,
    yt_enabled: bool,
    auto_uncensor: bool,
    track: &Track,
    resolved_ym_twin_id: Option<&str>,
) -> bool {
    if !uncensor_enabled || !yt_enabled || !auto_uncensor || track.is_youtube() {
        return false;
    }
    let has_ym_twin = resolved_ym_twin_id.is_some_and(|id| !id.is_empty() && id != track.id);
    if has_ym_twin {
        return false;
    }
    track.is_clean_version() || has_censorship_disclaimer(&track.disclaimers)
}

/// Pure predicate governing when Auto-Fallback (`YT FALLBACK`) should substitute an unavailable YM track.
pub fn should_trigger_yt_fallback(
    yt_enabled: bool,
    auto_fallback: bool,
    track: &Track,
) -> bool {
    yt_enabled && auto_fallback && !track.is_youtube() && track.is_unavailable()
}

/// Attempt to resolve a clean/substituted track to its official Yandex Music original or
/// explicit catalog twin.
///
/// Returns `(resolved_track, Some("original" | "explicit"))` when upgraded, or
/// `(track.clone(), None)` when no official replacement is needed or found.
pub async fn resolve_original_track(
    cli: &NoctuneApiClient,
    track: &Track,
    cache: &RwLock<HashMap<String, Option<Track>>>,
) -> (Track, Option<&'static str>) {
    if let Some(orig) = track.substituted.as_deref()
        && orig.available
        && !orig.id.is_empty()
        && orig.id != track.id
        && (orig.is_explicit() || !track.available)
    {
        return (orig.clone(), Some("original"));
    }

    if let Some(cached) = cache.read().get(&track.id).cloned() {
        return match cached {
            Some(twin) => (twin, Some("explicit")),
            None => (track.clone(), None),
        };
    }

    if !track.is_clean_version() && !has_censorship_disclaimer(&track.disclaimers) {
        return (track.clone(), None);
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

fn same_primary_artist(track: &Track, candidate: &Track) -> bool {
    let (Some(track_artist), Some(cand_artist)) =
        (track.artists.first(), candidate.artists.first())
    else {
        return false;
    };
    if !track_artist.id.is_empty()
        && !cand_artist.id.is_empty()
        && track_artist.id == cand_artist.id
    {
        return true;
    }
    let t_name = track_artist.name.trim().to_lowercase();
    let c_name = cand_artist.name.trim().to_lowercase();
    !t_name.is_empty() && t_name == c_name
}

fn artists_overlap(track: &Track, candidate: &Track) -> bool {
    if track.artists.is_empty() {
        return true;
    }
    for ta in &track.artists {
        let ta_name = ta.name.trim().to_lowercase();
        for ca in &candidate.artists {
            if !ta.id.is_empty() && !ca.id.is_empty() && ta.id == ca.id {
                return true;
            }
            let ca_name = ca.name.trim().to_lowercase();
            if !ta_name.is_empty() && ta_name == ca_name {
                return true;
            }
        }
    }
    false
}

fn contains_bounded_token(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() || haystack.len() < needle.len() {
        return false;
    }
    let mut offset = 0usize;
    while let Some(pos) = haystack[offset..].find(needle) {
        let start = offset + pos;
        let end = start + needle.len();
        let left_ok = haystack[..start]
            .chars()
            .next_back()
            .is_none_or(|c| !c.is_alphanumeric());
        let right_ok = haystack[end..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric());
        if left_ok && right_ok {
            return true;
        }
        offset = start + needle.chars().next().map_or(1, char::len_utf8);
    }
    false
}

fn titles_match_for_candidate(track_base: &str, cand_base: &str) -> bool {
    if track_base.is_empty() || cand_base.is_empty() {
        return false;
    }
    if cand_base == track_base {
        return true;
    }
    // Allow edition suffixes (e.g. "я (acoustic)", "starboy (live)") where one starts with
    // the other followed by an edition delimiter (`(`, `[`, `-`, `–`, `—`).
    let is_edition_suffix = |longer: &str, shorter: &str| -> bool {
        let Some(rest) = longer.strip_prefix(shorter) else {
            return false;
        };
        let rest_trimmed = rest.trim_start();
        rest_trimmed.starts_with('(')
            || rest_trimmed.starts_with('[')
            || rest_trimmed.starts_with('-')
            || rest_trimmed.starts_with('–')
            || rest_trimmed.starts_with('—')
    };
    if is_edition_suffix(cand_base, track_base) || is_edition_suffix(track_base, cand_base) {
        return true;
    }
    (track_base.chars().count() >= 3 && contains_bounded_token(cand_base, track_base))
        || (cand_base.chars().count() >= 3 && contains_bounded_token(track_base, cand_base))
}

/// Rank and deduplicate available Yandex catalog alternatives for `track`
/// (`substituted` original first, then exact explicit twins, then matching catalog versions).
pub fn rank_catalog_candidates(track: &Track, results: Vec<Track>) -> Vec<UncensorCandidate> {
    let mut out = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(track.id.clone());

    if let Some(orig) = track.substituted.as_deref()
        && orig.available
        && !orig.id.is_empty()
        && seen.insert(orig.id.clone())
    {
        out.push(UncensorCandidate {
            track: orig.clone(),
            kind: UncensorCandidateKind::SubstitutedOriginal,
        });
    }

    let track_base = base_title(&track.title);
    let mut scored: Vec<(u8, u64, UncensorCandidate)> = Vec::new();
    for cand in results {
        if cand.id.is_empty() || !cand.available || !seen.insert(cand.id.clone()) {
            continue;
        }
        if is_explicit_twin(track, &cand) {
            scored.push((
                0,
                cand.duration_ms.abs_diff(track.duration_ms),
                UncensorCandidate {
                    track: cand,
                    kind: UncensorCandidateKind::ExplicitTwin,
                },
            ));
            continue;
        }
        let cand_base = base_title(&cand.title);
        if !titles_match_for_candidate(&track_base, &cand_base) {
            continue;
        }
        if !artists_overlap(track, &cand) {
            continue;
        }
        let primary_bonus: u8 = if same_primary_artist(track, &cand) { 0 } else { 1 };
        let tier = if cand.is_explicit() {
            1 + primary_bonus
        } else if !cand.is_clean_version() {
            3 + primary_bonus
        } else {
            5 + primary_bonus
        };
        scored.push((
            tier,
            cand.duration_ms.abs_diff(track.duration_ms),
            UncensorCandidate {
                track: cand,
                kind: UncensorCandidateKind::CatalogAlternative,
            },
        ));
    }

    scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    out.extend(scored.into_iter().take(12).map(|(_, _, c)| c));
    out
}

/// Search Yandex Music catalog for original / explicit / alternative editions of `track`.
/// If the catalog search fails over the network, still returns an available `track.substituted`
/// original counterpart when present.
pub async fn search_original_candidates(
    cli: &NoctuneApiClient,
    track: &Track,
) -> anyhow::Result<Vec<UncensorCandidate>> {
    let base = base_title(&track.title);
    let artists = track.artist_names();
    let query = if artists.trim().is_empty() {
        base
    } else if base.is_empty() {
        artists
    } else {
        format!("{artists} {base}")
    };
    if query.trim().is_empty() {
        return Ok(rank_catalog_candidates(track, Vec::new()));
    }
    match cli.search(&query, "track", 0).await {
        Ok(resp) => {
            let results: Vec<Track> = resp
                .tracks
                .into_iter()
                .flat_map(|bucket| bucket.results)
                .collect();
            Ok(rank_catalog_candidates(track, results))
        }
        Err(err) => {
            let fallback = rank_catalog_candidates(track, Vec::new());
            if !fallback.is_empty() {
                Ok(fallback)
            } else {
                Err(err)
            }
        }
    }
}

/// Returns `true` if `path` has a supported local audio file extension.
pub fn is_supported_audio_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            let lower = ext.to_ascii_lowercase();
            LOCAL_AUDIO_EXTENSIONS.contains(&lower.as_str())
        })
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_uri_path(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_owned())
}

/// Normalize a pasted file or folder path (strips surrounding quotes, case-insensitive `file://`
/// or `file://localhost` scheme with percent-decoding, and expands `~` / `~/`).
pub fn normalize_local_path_input(raw: &str) -> PathBuf {
    let trimmed = raw
        .trim()
        .trim_matches('"')
        .trim_matches('\'')
        .trim();
    let decoded_storage: String;
    let stripped = if trimmed
        .as_bytes()
        .get(..7)
        .is_some_and(|p| p.eq_ignore_ascii_case(b"file://"))
    {
        let after_scheme = &trimmed[7..];
        let without_host = if after_scheme
            .as_bytes()
            .get(..10)
            .is_some_and(|p| p[..9].eq_ignore_ascii_case(b"localhost") && p[9] == b'/')
        {
            &after_scheme[9..]
        } else {
            after_scheme
        };
        decoded_storage = percent_decode_uri_path(without_host);
        decoded_storage.as_str()
    } else {
        trimmed
    };
    if stripped == "~"
        && let Some(home) = dirs::home_dir()
    {
        return home;
    }
    if let Some(rest) = stripped.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    PathBuf::from(stripped)
}

/// Recursively scan `root` (up to depth 4 and `max_files` cap) for supported audio files.
/// Returns `Err` only when `root` itself cannot be opened; unreadable subdirectories are skipped.
pub fn scan_local_audio_dir(
    root: &std::path::Path,
    max_files: usize,
) -> std::io::Result<Vec<LocalAudioFile>> {
    if !root.exists() {
        return Ok(Vec::new());
    }
    // Open top-level once so permission errors surface clearly without double-reading root.
    let root_entries = std::fs::read_dir(root)?;

    let cap = max_files.max(1);
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = Vec::new();
    let mut current: Option<(std::fs::ReadDir, usize)> = Some((root_entries, 0));

    while let Some((entries, depth)) = current.take().or_else(|| {
        while let Some((dir, d)) = stack.pop() {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                return Some((rd, d));
            }
        }
        None
    }) {
        if out.len() >= cap {
            break;
        }
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            if out.len() >= cap {
                break;
            }
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let path = entry.path();
            if ft.is_dir() {
                if depth < MAX_LOCAL_SCAN_DEPTH {
                    subdirs.push(path);
                }
            } else if ft.is_file() && is_supported_audio_file(&path) {
                let file_name = entry.file_name().to_string_lossy().into_owned();
                let codec = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_uppercase())
                    .unwrap_or_default();
                let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
                out.push(LocalAudioFile {
                    path,
                    file_name,
                    codec,
                    size_bytes,
                    score: 0,
                });
            }
        }
        for sub in subdirs {
            stack.push((sub, depth + 1));
        }
    }
    out.sort_by(|a, b| {
        a.file_name
            .to_lowercase()
            .cmp(&b.file_name.to_lowercase())
    });
    Ok(out)
}

fn normalized_match_tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|tok| tok.chars().count() >= 3)
        .map(str::to_owned)
        .collect()
}

/// Score and sort discovered local audio files by relevance to `track` (best matches first).
pub fn match_local_audio_for_track(
    mut files: Vec<LocalAudioFile>,
    track: &Track,
) -> Vec<LocalAudioFile> {
    let title_base = base_title(&track.title);
    let artist_lower = track
        .artists
        .first()
        .map(|a| a.name.trim().to_lowercase())
        .unwrap_or_default();
    let title_tokens = normalized_match_tokens(&title_base);
    let artist_tokens = normalized_match_tokens(&artist_lower);
    let tid = track.id.trim().to_lowercase();

    for f in &mut files {
        let stem = f
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&f.file_name);
        let stem_clean = base_title(stem).replace(['_', '.'], " ");
        let stem_lower = stem.trim().to_lowercase();
        let mut score = 0u32;

        if !tid.is_empty() && contains_bounded_token(&stem_lower, &tid) {
            score = score.max(100);
        }
        if !title_base.is_empty() && stem_clean == title_base {
            score = score.max(85);
        } else if !title_base.is_empty()
            && (title_base.chars().count() >= 3 && contains_bounded_token(&stem_clean, &title_base))
        {
            if !artist_lower.is_empty() && contains_bounded_token(&stem_clean, &artist_lower) {
                score = score.max(95);
            } else {
                score = score.max(70);
            }
        }
        if score == 0 && (!title_tokens.is_empty() || !artist_tokens.is_empty()) {
            let stem_tokens: HashSet<String> = normalized_match_tokens(&stem_clean).into_iter().collect();
            let title_hits = title_tokens.iter().filter(|t| stem_tokens.contains(*t)).count() as u32;
            let artist_hits = artist_tokens.iter().filter(|t| stem_tokens.contains(*t)).count() as u32;
            if title_hits > 0 {
                score = (title_hits * 18 + artist_hits * 10).min(65);
            } else if artist_hits > 0 {
                score = (artist_hits * 8).min(24);
            }
        }
        f.score = score;
    }

    files.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.file_name.to_lowercase().cmp(&b.file_name.to_lowercase()))
    });
    files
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
    use noctune_api::Artist;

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
        let cli = NoctuneApiClient::new("dummy_token", 0).unwrap();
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

    #[test]
    fn rank_catalog_candidates_orders_substituted_then_explicit_twin_then_alternatives() {
        let mut clean = make_track(
            "1001",
            "Starboy (Clean)",
            "art-1",
            "The Weeknd",
            230_000,
            true,
            Some("clean"),
        );
        clean.substituted = Some(Box::new(make_track(
            "1000",
            "Starboy",
            "art-1",
            "The Weeknd",
            230_000,
            true,
            Some("explicit"),
        )));

        let results = vec![
            // Duplicate of original track itself -> excluded
            make_track("1001", "Starboy (Clean)", "art-1", "The Weeknd", 230_000, true, Some("clean")),
            // Unavailable -> excluded
            make_track("1009", "Starboy (Explicit)", "art-1", "The Weeknd", 230_000, false, Some("explicit")),
            // Wrong artist -> excluded
            make_track("1010", "Starboy (Explicit)", "art-other", "Cover Band", 230_000, true, Some("explicit")),
            // Non-explicit alternative with same title/artist
            make_track("1004", "Starboy (Live)", "art-1", "The Weeknd", 260_000, true, None),
            // Exact explicit twin
            make_track("1002", "Starboy (Explicit)", "art-1", "The Weeknd", 233_000, true, Some("explicit")),
            // Duplicate of substituted -> deduplicated
            make_track("1000", "Starboy", "art-1", "The Weeknd", 230_000, true, Some("explicit")),
            // Explicit alternative with larger duration diff (>12s)
            make_track("1003", "Starboy (Extended)", "art-1", "The Weeknd", 280_000, true, Some("explicit")),
        ];

        let ranked = rank_catalog_candidates(&clean, results);
        assert_eq!(ranked.len(), 4);
        assert_eq!(ranked[0].track.id, "1000");
        assert_eq!(ranked[0].kind, UncensorCandidateKind::SubstitutedOriginal);
        assert_eq!(ranked[1].track.id, "1002");
        assert_eq!(ranked[1].kind, UncensorCandidateKind::ExplicitTwin);
        assert_eq!(ranked[2].track.id, "1003");
        assert_eq!(ranked[2].kind, UncensorCandidateKind::CatalogAlternative);
        assert_eq!(ranked[3].track.id, "1004");
        assert_eq!(ranked[3].kind, UncensorCandidateKind::CatalogAlternative);
    }

    #[test]
    fn scan_and_match_local_audio_dir_handles_nested_files_and_missing_dir() {
        let missing = std::env::temp_dir().join(format!("noctune-missing-{}", uuid::Uuid::new_v4()));
        assert!(scan_local_audio_dir(&missing, 50).unwrap().is_empty());

        let dir = std::env::temp_dir().join(format!("noctune-local-audio-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("readme.txt"), b"not audio").unwrap();
        std::fs::write(dir.join("The Weeknd - Starboy.flac"), b"flac").unwrap();
        std::fs::write(dir.join("nested/1001.mp3"), b"mp3").unwrap();
        std::fs::write(dir.join("nested/Random Song.m4a"), b"m4a").unwrap();

        let files = scan_local_audio_dir(&dir, 50).unwrap();
        assert_eq!(files.len(), 3);

        let track = make_track("1001", "Starboy (Clean)", "art-1", "The Weeknd", 230_000, true, Some("clean"));
        let matched = match_local_audio_for_track(files, &track);
        assert_eq!(matched[0].file_name, "1001.mp3");
        assert!(matched[0].score >= 100);
        assert_eq!(matched[1].file_name, "The Weeknd - Starboy.flac");
        assert!(matched[1].score >= 90);
        assert_eq!(matched[2].file_name, "Random Song.m4a");
        assert_eq!(matched[2].score, 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalize_local_path_input_strips_quotes_and_file_scheme() {
        assert_eq!(
            normalize_local_path_input("  \"file:///storage/emulated/0/Music/test.flac\"  "),
            PathBuf::from("/storage/emulated/0/Music/test.flac")
        );
        assert_eq!(
            normalize_local_path_input("FILE://localhost/storage/emulated/0/Music/The%20Weeknd%20-%20%D0%9C%D0%BE%D0%BD%D0%B5%D1%82%D0%BA%D0%B0.flac"),
            PathBuf::from("/storage/emulated/0/Music/The Weeknd - Монетка.flac")
        );
        assert_eq!(
            normalize_local_path_input("'/tmp/track.mp3'"),
            PathBuf::from("/tmp/track.mp3")
        );
    }

    #[test]
    fn rank_candidates_rejects_short_title_false_matches_and_accepts_swapped_collabs() {
        // Short 1-char Russian title must NOT match unrelated songs containing "я"
        let short_track = make_track("10", "Я", "art-1", "Артист", 180_000, true, None);
        let results = vec![
            make_track("11", "Я тебя люблю", "art-1", "Артист", 180_000, true, Some("explicit")),
            make_track("12", "Я (Acoustic)", "art-1", "Артист", 180_000, true, Some("explicit")),
        ];
        let ranked = rank_catalog_candidates(&short_track, results);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].track.id, "12");

        // Swapped collab order still matches explicit edition
        let mut collab = make_track("20", "Duet (Clean)", "a1", "Artist A", 200_000, true, Some("clean"));
        collab.artists.push(Artist { id: "a2".into(), name: "Artist B".into(), ..Default::default() });
        let mut swapped = make_track("21", "Duet (Extended)", "a2", "Artist B", 240_000, true, Some("explicit"));
        swapped.artists.push(Artist { id: "a1".into(), name: "Artist A".into(), ..Default::default() });
        let ranked_collab = rank_catalog_candidates(&collab, vec![swapped]);
        assert_eq!(ranked_collab.len(), 1);
        assert_eq!(ranked_collab[0].track.id, "21");
    }

    #[test]
    fn match_local_audio_uses_bounded_track_id_and_rejects_unsupported_codecs() {
        assert!(is_supported_audio_file(std::path::Path::new("song.flac")));
        assert!(is_supported_audio_file(std::path::Path::new("song.m4a")));
        assert!(!is_supported_audio_file(std::path::Path::new("song.opus")));
        assert!(!is_supported_audio_file(std::path::Path::new("song.wma")));
        assert!(!is_supported_audio_file(std::path::Path::new("song.aiff")));

        let track = make_track("12", "Star", "art-1", "The Weeknd", 200_000, true, None);
        let files = vec![
            LocalAudioFile {
                path: PathBuf::from("/tmp/track_12345.mp3"),
                file_name: "track_12345.mp3".into(),
                codec: "MP3".into(),
                size_bytes: 1000,
                score: 0,
            },
            LocalAudioFile {
                path: PathBuf::from("/tmp/track_12.flac"),
                file_name: "track_12.flac".into(),
                codec: "FLAC".into(),
                size_bytes: 2000,
                score: 0,
            },
        ];
        let matched = match_local_audio_for_track(files, &track);
        assert_eq!(matched[0].file_name, "track_12.flac");
        assert!(matched[0].score >= 100);
        assert_eq!(matched[1].file_name, "track_12345.mp3");
        assert_eq!(matched[1].score, 0);
    }

    #[test]
    fn normalize_local_path_input_handles_multibyte_utf8_without_panicking() {
        for input in [
            "привет!",
            "абвг",
            "музыка/трек.flac",
            "file://музыка/трек.flac",
            "FILE://абвгд",
        ] {
            let p = normalize_local_path_input(input);
            assert!(!p.as_os_str().is_empty());
        }
        assert_eq!(
            normalize_local_path_input("file://localhost/tmp/a.flac"),
            PathBuf::from("/tmp/a.flac")
        );
        assert_eq!(
            normalize_local_path_input("FILE://LOCALHOST/tmp/a.flac"),
            PathBuf::from("/tmp/a.flac")
        );
    }

    #[test]
    fn intact_ym_tracks_never_trigger_yt_uncensor_while_censored_ones_do() {
        let mut intact_explicit = make_track("10", "Sicko Mode", "a1", "Travis Scott", 312_000, true, Some("explicit"));
        intact_explicit.disclaimers = vec!["explicit".into(), "age18".into(), "foreignAgent".into()];
        assert!(!has_censorship_disclaimer(&intact_explicit.disclaimers));
        assert!(!should_trigger_yt_uncensor(true, true, true, &intact_explicit, None));

        let intact_neutral = make_track("11", "Yesterday", "a2", "The Beatles", 125_000, true, None);
        assert!(!should_trigger_yt_uncensor(true, true, true, &intact_neutral, None));

        // Clean YM track without YM twin triggers YT Uncut when uncensor + yt + auto_uncensor are on
        let clean = make_track("12", "Starboy (Clean)", "a3", "The Weeknd", 230_000, true, Some("clean"));
        assert!(should_trigger_yt_uncensor(true, true, true, &clean, None));
        assert!(!should_trigger_yt_uncensor(false, true, true, &clean, None));
        assert!(!should_trigger_yt_uncensor(true, false, true, &clean, None));
        assert!(!should_trigger_yt_uncensor(true, true, false, &clean, None));
        // If a YM twin was already resolved, MUST NOT replace with YT Uncut
        assert!(!should_trigger_yt_uncensor(true, true, true, &clean, Some("999")));

        // Disclaimer-censored track also triggers YT Uncut when no YM twin exists
        let mut disclaimed = make_track("13", "Track", "a4", "Artist", 200_000, true, None);
        disclaimed.disclaimers = vec!["censored".into()];
        assert!(has_censorship_disclaimer(&disclaimed.disclaimers));
        assert!(should_trigger_yt_uncensor(true, true, true, &disclaimed, None));

        // YT track never triggers YT Uncut or YT Fallback
        let yt = Track::from_youtube("vid1", "Song".into(), vec![], None, 200_000, None, false);
        assert!(!should_trigger_yt_uncensor(true, true, true, &yt, None));
        assert!(!should_trigger_yt_fallback(true, true, &yt));

        // Unavailable YM track triggers YT Fallback only when enabled
        let blocked = make_track("14", "Blocked", "a5", "Artist", 200_000, false, None);
        assert!(should_trigger_yt_fallback(true, true, &blocked));
        assert!(!should_trigger_yt_fallback(true, false, &blocked));
        assert!(!should_trigger_yt_fallback(false, true, &blocked));
        assert!(!should_trigger_yt_fallback(true, true, &intact_neutral));

        assert!(yt_title_looks_clean("Track (Clean Version)"));
        assert!(yt_title_looks_clean("Track [Radio Edit]"));
        assert!(!yt_title_looks_clean("Track (Explicit)"));
    }
}
