use parking_lot::RwLock;
use std::collections::HashMap;
use ym_api::{Track, YmClient};

const MAX_DURATION_DIFF_MS: u64 = 12_000;
const MAX_CACHE_ENTRIES: usize = 1000;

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
        if orig.available {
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
}
