use crate::{CoreNotification, PlayerCore, RotorState};
use chrono::Utc;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;
use noctune_api::{
    Artist, RotorFeedbackEvent, RotorFeedbackPayload, RotorPriorSession, RotorSequenceItem,
    RotorSessionNewOptions, RotorSessionResponse, Track,
};
use noctune_audio::{AudioCommand, PlayTrackRequest, TrackDjAnalysis, TrackMediaInput};
use noctune_cache::{WavePreset, is_canonical_track_match};
use noctune_connect_proto::RemotePlaybackCmd;
use noctune_ytmusic::YtSearchFilter;

fn yt_moods_to_rotor_stations(
    sections: &[noctune_ytmusic::YtMoodGenreSection],
) -> Vec<noctune_api::RotorStationItem> {
    let mut out = Vec::new();
    for sec in sections {
        for item in &sec.items {
            out.push(noctune_api::RotorStationItem {
                station: noctune_api::RotorStation {
                    id: noctune_api::WaveSettingId {
                        item_type: "yt_mood_genre".to_string(),
                        tag: format!("{}|{}", item.browse_id, item.params),
                    },
                    name: item.title.clone(),
                    icon: Some(noctune_api::RotorStationIcon {
                        background_color: item.color_hex.clone(),
                        image_url: None,
                    }),
                    id_for_from: Some(format!("yt-mg-{}", item.params)),
                },
                settings: None,
                settings2: None,
                rup_title: Some(item.title.clone()),
                rup_description: Some(sec.title.clone()),
            });
        }
    }
    out
}

fn is_yt_mix_shelf_title(title: &str) -> bool {
    let low = title.to_lowercase();
    low.contains("микс")
        || low.contains("mix")
        || low.contains("радио")
        || low.contains("radio")
        || low.contains("boost")
        || low.contains("для вас")
        || low.contains("for you")
        || low.contains("хиты")
        || low.contains("hits")
        || low.contains("подборк")
        || low.contains("listen again")
        || low.contains("послушайте")
}

fn extract_yt_wave_mixes(
    shelves: &[noctune_ytmusic::YtHomeShelf],
) -> Vec<noctune_api::Playlist> {
    let mut seen = HashSet::new();
    let mut primary = Vec::new();
    let mut secondary = Vec::new();

    for shelf in shelves {
        let preferred = is_yt_mix_shelf_title(&shelf.title);
        for item in &shelf.items {
            let noctune_ytmusic::YtHomeItem::Playlist(yt_pl) = item else {
                continue;
            };
            let clean_pid = yt_pl.playlist_id.trim();
            if clean_pid.is_empty() || !seen.insert(clean_pid.to_string()) {
                continue;
            }
            let pl = crate::ytmusic::yt_playlist_to_model(yt_pl);
            if preferred {
                primary.push(pl);
            } else {
                secondary.push(pl);
            }
        }
    }

    primary.extend(secondary);
    primary.truncate(16);
    primary
}

fn build_yt_wave_stations() -> Vec<noctune_api::RotorStationItem> {
    let presets: &[(&str, &str, &str, &str)] = &[
        ("mood", "energy", "Заряд энергии", "#FF6B2C"),
        ("mood", "calm", "Спокойствие", "#3B82F6"),
        ("activity", "work", "Фокус и работа", "#6366F1"),
        ("activity", "workout", "Тренировка", "#EF4444"),
        ("mood", "night", "Ночной вайб", "#7C3AED"),
        ("mood", "party", "Вечеринка", "#EC4899"),
        ("genre", "rock", "Рок", "#DC2626"),
        ("genre", "electronic", "Электроника", "#06B6D4"),
        ("genre", "hip-hop", "Хип-хоп", "#F59E0B"),
        ("genre", "pop", "Поп-хиты", "#E11D48"),
        ("genre", "indie", "Инди", "#10B981"),
        ("genre", "lofi", "Lo-Fi", "#8B5CF6"),
        ("genre", "metal", "Метал", "#64748B"),
        ("genre", "jazz", "Джаз", "#D97706"),
    ];
    presets
        .iter()
        .map(|(kind, tag, name, color)| noctune_api::RotorStationItem {
            station: noctune_api::RotorStation {
                id: noctune_api::WaveSettingId {
                    item_type: (*kind).to_string(),
                    tag: (*tag).to_string(),
                },
                name: (*name).to_string(),
                icon: Some(noctune_api::RotorStationIcon {
                    background_color: Some((*color).to_string()),
                    image_url: None,
                }),
                id_for_from: Some(format!("yt-{kind}-{tag}")),
            },
            settings: None,
            settings2: None,
            rup_title: Some((*name).to_string()),
            rup_description: Some("YouTube Music Радио".to_string()),
        })
        .collect()
}

/// Maps a 4×4 Mood (`1..=4`, sad→fun) × Energy (`1..=4`, calm→active) XY cell to:
/// 1. Yandex `POST /rotor/station/{id}/settings2` `moodEnergy` enum (`"active" | "fun" | "calm" | "sad" | "all"`).
/// 2. Live `POST /rotor/session/new` `settingMoodEnergy:*` seeds (0, 1, or 2 seeds — Yandex accepts
///    corner pairs like `settingMoodEnergy:active` + `settingMoodEnergy:fun` -> `"Бодрое · Весёлое"`).
pub fn mood_energy_grid_to_seeds(mood: u8, energy: u8) -> (&'static str, Vec<&'static str>) {
    let m = mood.clamp(1, 4);
    let e = energy.clamp(1, 4);
    let mut seeds = Vec::with_capacity(2);
    match e {
        4 => seeds.push("settingMoodEnergy:active"),
        1 => seeds.push("settingMoodEnergy:calm"),
        _ => {}
    }
    match m {
        4 => seeds.push("settingMoodEnergy:fun"),
        1 => seeds.push("settingMoodEnergy:sad"),
        _ => {}
    }
    let primary = match (e, m) {
        (4, _) => "active",
        (1, _) => "calm",
        (_, 4) => "fun",
        (_, 1) => "sad",
        _ => "all",
    };
    (primary, seeds)
}

/// Maps a Yandex `settings2.moodEnergy` value back to a representative cell on the 4×4 XY pad.
pub fn mood_energy_to_grid(mood_energy: &str) -> (u8, u8) {
    match mood_energy {
        "active" => (3, 4),
        "fun" => (4, 3),
        "calm" => (2, 1),
        "sad" => (1, 2),
        _ => (2, 2),
    }
}

/// Human-readable Russian summary of the selected 4×4 Mood × Energy XY cell.
pub fn mood_energy_label(mood: u8, energy: u8) -> &'static str {
    match (mood.clamp(1, 4), energy.clamp(1, 4)) {
        (4, 4) => "Бодрое · Весёлое",
        (1, 4) => "Бодрое · Грустное",
        (_, 4) => "Бодрое",
        (4, 1) => "Спокойное · Весёлое",
        (1, 1) => "Спокойное · Грустное",
        (_, 1) => "Спокойное",
        (4, _) => "Весёлое",
        (1, _) => "Грустное",
        _ => "Баланс · Любое",
    }
}

/// Build a chronological (oldest -> newest) unique list of non-generative track IDs
/// to send as Rotor's `queue` context. `history` is sorted newest-first (`DESC`),
/// while `queue` is oldest-first (`ASC`); deduplication keeps the latest occurrence.
pub(crate) fn collect_recent_wave_queue_ids(
    queue: &[Track],
    history: &[Track],
    limit: usize,
) -> Vec<String> {
    if limit == 0 {
        return Vec::new();
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut rev_out: Vec<String> = Vec::with_capacity(limit);

    // Walk newest-to-oldest: queue tail first, then history head (already DESC).
    for tr in queue.iter().rev() {
        if rev_out.len() >= limit {
            break;
        }
        if !tr.id.is_empty()
            && !tr.id.starts_with("generative:")
            && !tr.is_youtube()
            && seen.insert(tr.id.clone())
        {
            rev_out.push(tr.id.clone());
        }
    }
    for tr in history.iter().take(limit) {
        if rev_out.len() >= limit {
            break;
        }
        if !tr.id.is_empty()
            && !tr.id.starts_with("generative:")
            && !tr.is_youtube()
            && seen.insert(tr.id.clone())
        {
            rev_out.push(tr.id.clone());
        }
    }
    rev_out.reverse();
    rev_out
}

/// Filter incoming Rotor batch tracks against existing queue, recent history, and blocked items.
/// Pass 1 excludes both `existing_queue_ids` and `recent_history_ids`; if empty, Pass 2 relaxes
/// `recent_history_ids` while still excluding `existing_queue_ids`.
pub(crate) fn filter_fresh_wave_tracks<F>(
    incoming: Vec<Track>,
    existing_queue_ids: &HashSet<String>,
    recent_history_ids: &HashSet<String>,
    is_blocked: F,
) -> Vec<Track>
where
    F: Fn(&Track) -> bool,
{
    let mut seen = HashSet::new();
    let mut strict = Vec::with_capacity(incoming.len());
    for tr in &incoming {
        if is_blocked(tr)
            || existing_queue_ids.contains(&tr.id)
            || recent_history_ids.contains(&tr.id)
            || !seen.insert(tr.id.clone())
        {
            continue;
        }
        strict.push(tr.clone());
    }
    if !strict.is_empty() {
        return strict;
    }

    let mut seen_relaxed = HashSet::new();
    incoming
        .into_iter()
        .filter(|tr| {
            !is_blocked(tr)
                && !existing_queue_ids.contains(&tr.id)
                && seen_relaxed.insert(tr.id.clone())
        })
        .collect()
}

/// Filter tracks returned during Rotor session recovery: tries strict -> no queue dupes ->
/// last-resort excluding only blocked items and `current_track_id`.
pub(crate) fn filter_recovered_wave_tracks<F>(
    incoming: Vec<Track>,
    existing_queue_ids: &HashSet<String>,
    recent_history_ids: &HashSet<String>,
    current_track_id: Option<&str>,
    is_blocked: F,
) -> Vec<Track>
where
    F: Fn(&Track) -> bool,
{
    let fresh = filter_fresh_wave_tracks(
        incoming.clone(),
        existing_queue_ids,
        recent_history_ids,
        &is_blocked,
    );
    if !fresh.is_empty() {
        return fresh;
    }
    let mut seen = HashSet::new();
    incoming
        .into_iter()
        .filter(|tr| {
            !is_blocked(tr)
                && current_track_id != Some(tr.id.as_str())
                && seen.insert(tr.id.clone())
        })
        .collect()
}

fn filter_wave_tracks_policy<F>(
    tracks: Vec<Track>,
    allow_explicit: bool,
    child_safe: bool,
    is_blocked: F,
) -> Vec<Track>
where
    F: Fn(&Track) -> bool,
{
    let mut seen = HashSet::with_capacity(tracks.len());
    tracks
        .into_iter()
        .filter(|tr| {
            if tr.id.is_empty() || is_blocked(tr) {
                return false;
            }
            if (!allow_explicit || child_safe) && tr.is_explicit() {
                return false;
            }
            seen.insert(tr.id.clone())
        })
        .collect()
}

fn dedupe_tracks_preserve_order(tracks: Vec<Track>) -> Vec<Track> {
    let mut seen = HashSet::with_capacity(tracks.len());
    tracks
        .into_iter()
        .filter(|t| seen.insert(t.id.clone()))
        .collect()
}

fn tracks_canonically_match(a: &Track, b: &Track) -> bool {
    if !a.id.is_empty() && a.id == b.id {
        return true;
    }
    if a.artists.is_empty() || b.artists.is_empty() {
        return false;
    }
    is_canonical_track_match(
        &a.artist_names(),
        &a.display_title(),
        a.duration_ms,
        None,
        &b.artist_names(),
        &b.display_title(),
        b.duration_ms,
        None,
    )
}

/// Blend Yandex Rotor tracks and YouTube Music Radio tracks according to `yt_percent` (`0..=100`),
/// deduplicating by exact track ID AND canonical artist/title/duration (±3s) against `dedup_context`
/// and across both sources so the same song never plays twice across YM & YT.
pub(crate) fn blend_hybrid_wave_tracks<F>(
    ym_tracks: Vec<Track>,
    yt_tracks: Vec<Track>,
    yt_percent: u8,
    dedup_context: &[Track],
    allow_explicit: bool,
    child_safe: bool,
    is_blocked: F,
) -> Vec<Track>
where
    F: Fn(&Track) -> bool,
{
    let pct = yt_percent.min(100);
    let mut accepted_for_dedup: Vec<Track> = dedup_context.to_vec();
    let mut seen_ids: HashSet<String> = dedup_context.iter().map(|t| t.id.clone()).collect();

    let mut ym_filtered = Vec::with_capacity(ym_tracks.len());
    if pct < 100 {
        for tr in ym_tracks {
            if tr.id.is_empty() || is_blocked(&tr) {
                continue;
            }
            if (!allow_explicit || child_safe) && tr.is_explicit() {
                continue;
            }
            if !seen_ids.insert(tr.id.clone()) {
                continue;
            }
            if accepted_for_dedup
                .iter()
                .any(|existing| tracks_canonically_match(existing, &tr))
            {
                continue;
            }
            accepted_for_dedup.push(tr.clone());
            ym_filtered.push(tr);
        }
    }

    let mut yt_filtered = Vec::with_capacity(yt_tracks.len());
    if pct > 0 {
        for tr in yt_tracks {
            if tr.id.is_empty() || is_blocked(&tr) {
                continue;
            }
            if (!allow_explicit || child_safe) && tr.is_explicit() {
                continue;
            }
            if !seen_ids.insert(tr.id.clone()) {
                continue;
            }
            if accepted_for_dedup
                .iter()
                .any(|existing| tracks_canonically_match(existing, &tr))
            {
                continue;
            }
            accepted_for_dedup.push(tr.clone());
            yt_filtered.push(tr);
        }
    }

    if pct == 0 || yt_filtered.is_empty() {
        return ym_filtered;
    }
    if pct == 100 || ym_filtered.is_empty() {
        return yt_filtered;
    }

    let total = ym_filtered.len() + yt_filtered.len();
    let mut out = Vec::with_capacity(total);
    let mut ym_iter = ym_filtered.into_iter().peekable();
    let mut yt_iter = yt_filtered.into_iter().peekable();
    let mut acc: i32 = 0;

    for _ in 0..total {
        acc += i32::from(pct);
        if acc >= 100
            && let Some(tr) = yt_iter.next()
        {
            acc -= 100;
            out.push(tr);
            continue;
        }
        if let Some(tr) = ym_iter.next() {
            out.push(tr);
        } else if let Some(tr) = yt_iter.next() {
            out.push(tr);
        } else {
            break;
        }
    }
    out
}

struct WaveBlockFilter {
    trashbin_enabled: bool,
    blocked_tracks: Vec<String>,
    blocked_artists: HashSet<String>,
    disliked_ids: HashSet<String>,
    unavailable_ids: HashSet<String>,
}

impl WaveBlockFilter {
    fn is_blocked(&self, tr: &Track) -> bool {
        !tr.available
            || self.unavailable_ids.contains(&tr.id)
            || self.disliked_ids.contains(&tr.id)
            || (self.trashbin_enabled
                && (self.blocked_tracks.iter().any(|id| id == &tr.id)
                    || tr
                        .artists
                        .iter()
                        .any(|a| self.blocked_artists.contains(&a.name.trim().to_lowercase()))))
    }
}

pub(crate) fn has_explicit_wave_seeds(seeds: &[String]) -> bool {
    seeds.iter().any(|raw| {
        let s = raw.trim();
        !s.is_empty() && s != "user:onyourwave"
    })
}

pub(crate) fn has_yt_entity_seed(seeds: &[String]) -> bool {
    seeds.iter().any(|raw| {
        let s = raw.trim();
        s.starts_with("track:yt:")
            || s.starts_with("artist:yt:")
            || s.starts_with("album:yt:")
            || s.starts_with("playlist:0:")
            || s.starts_with("playlist:0_")
            || s.starts_with("yt_mood_genre:")
            || s.starts_with("yt_playlist:")
    })
}

fn looks_like_raw_yt_id(val: &str) -> bool {
    let v = val.trim();
    v.starts_with("yt:")
        || v.starts_with("UC")
        || v.starts_with("MPREb")
        || v.starts_with("VLPL")
        || v.starts_with("OLAK5uy_")
}

pub(crate) fn map_wave_seed_to_yt_query(raw_seed: &str) -> Option<String> {
    let s = raw_seed.trim();
    if s.is_empty() || s == "user:onyourwave" || s.starts_with("multivibe:") {
        return None;
    }
    let (prefix, raw_val) = s.split_once(':')?;
    let val = raw_val.trim();
    if val.is_empty() || val.chars().all(|c| c.is_ascii_digit()) || looks_like_raw_yt_id(val) {
        return None;
    }
    if matches!(prefix, "track" | "artist" | "album" | "playlist") {
        return None;
    }
    match (prefix, val) {
        ("settingMoodEnergy" | "moodEnergy", "active") => {
            Some("energetic upbeat workout hits".to_string())
        }
        ("settingMoodEnergy" | "moodEnergy", "calm") => {
            Some("calm chill ambient relax music".to_string())
        }
        ("settingMoodEnergy" | "moodEnergy", "fun") => {
            Some("happy upbeat feel good pop".to_string())
        }
        ("settingMoodEnergy" | "moodEnergy", "sad") => {
            Some("sad acoustic indie melancholic".to_string())
        }
        ("settingMoodEnergy" | "moodEnergy", "all") => None,
        ("settingLanguage" | "language", "russian") => Some("russian music".to_string()),
        ("settingLanguage" | "language", "not-russian") => Some("english pop rock".to_string()),
        ("settingLanguage" | "language", "without-words") => {
            Some("instrumental lo-fi study beats".to_string())
        }
        ("settingLanguage" | "language", "any") => None,
        ("settingDiversity" | "diversity", "favorite") => Some("classic favorite hits".to_string()),
        ("settingDiversity" | "diversity", "discover" | "diverse") => {
            Some("new indie alternative discovery".to_string())
        }
        ("settingDiversity" | "diversity", "popular") => Some("popular top hits".to_string()),
        ("settingDiversity" | "diversity", "default") => None,
        ("settingCharacter" | "character", "favorite") => Some("classic favorite hits".to_string()),
        ("settingCharacter" | "character", "discover") => {
            Some("new indie alternative discovery".to_string())
        }
        ("settingCharacter" | "character", "popular") => Some("popular top hits".to_string()),
        ("genre" | "micro-genre", "allrock") => Some("rock".to_string()),
        ("genre" | "micro-genre", "hyperpopgenre") => Some("hyperpop".to_string()),
        ("genre" | "micro-genre", "phonkgenre") => Some("phonk".to_string()),
        ("genre" | "micro-genre", "metalcoregenre") => Some("metalcore".to_string()),
        ("genre" | "micro-genre", "ambientgenre") => Some("ambient".to_string()),
        ("genre" | "micro-genre", "rusrap") => Some("russian rap hip hop".to_string()),
        ("genre" | "micro-genre", "rusrock") => Some("russian rock".to_string()),
        ("genre" | "micro-genre", "ruspop") => Some("russian pop".to_string()),
        ("genre" | "micro-genre", "rusestrada") => Some("russian pop classics".to_string()),
        ("genre" | "micro-genre", "foreignrap") => Some("hip hop rap".to_string()),
        ("genre" | "micro-genre", "electronics") => Some("electronic music".to_string()),
        ("genre" | "micro-genre", "dnb") => Some("drum and bass".to_string()),
        ("genre" | "micro-genre", "numetal") => Some("nu metal".to_string()),
        ("genre" | "micro-genre", "postpunk") => Some("post punk".to_string()),
        ("genre" | "micro-genre", "postrock") => Some("post rock".to_string()),
        ("genre" | "micro-genre", "lofi" | "lofi-hip-hop") => Some("lo-fi hip hop".to_string()),
        ("genre" | "micro-genre", "hip-hop" | "hiphop") => Some("hip hop".to_string()),
        ("genre" | "micro-genre", "rnb") => Some("r&b soul".to_string()),
        ("genre" | "micro-genre", "soundtrack") => Some("movie soundtrack score".to_string()),
        ("genre" | "micro-genre", "classicalmasterpieces") => Some("classical music".to_string()),
        ("epoch", "fifties") => Some("1950s oldies hits".to_string()),
        ("epoch", "sixties") => Some("1960s classic hits".to_string()),
        ("epoch", "seventies") => Some("1970s classic hits".to_string()),
        ("epoch", "eighties") => Some("1980s retro hits".to_string()),
        ("epoch", "nineties") => Some("1990s hits".to_string()),
        ("epoch", "two-thousands" | "2000s") => Some("2000s hits".to_string()),
        ("epoch", "the-greatest-hits") => Some("greatest hits classics".to_string()),
        ("activity", "work-background" | "work") => {
            Some("focus work instrumental background music".to_string())
        }
        ("activity", "driving") => Some("driving road trip music".to_string()),
        ("activity", "workout") => Some("workout gym motivation music".to_string()),
        ("activity", "run") => Some("running upbeat cardio music".to_string()),
        ("activity", "fall-asleep" | "sleep") => Some("sleep ambient calm music".to_string()),
        ("activity", "wake-up") => Some("morning upbeat wake up music".to_string()),
        ("activity", "party") => Some("party dance hits".to_string()),
        ("mood", "cool" | "night") => Some("night vibe chill synthwave".to_string()),
        ("mood", "energy") => Some("energetic upbeat hits".to_string()),
        ("mood", "calm") => Some("calm relaxing chill".to_string()),
        ("mood", "aggressive") => Some("aggressive heavy rock metal".to_string()),
        ("mood", "winter") => Some("winter cozy indie acoustic".to_string()),
        ("mood", "spring") => Some("spring upbeat indie pop".to_string()),
        ("mood", "party") => Some("party dance hits".to_string()),
        _ if prefix.starts_with("setting") => None,
        _ => {
            let trimmed_genre = if val.ends_with("genre") && val.len() > 5 {
                val.strip_suffix("genre").unwrap_or(val)
            } else {
                val
            };
            let cleaned = trimmed_genre.replace(['_', '-'], " ").trim().to_string();
            (!cleaned.is_empty()).then_some(cleaned)
        }
    }
}

impl PlayerCore {
    fn wave_yt_blend_config(&self) -> (bool, bool, u8) {
        let st = self.state.read();
        let mode = st.settings.effective_provider_mode();
        let yt_on = mode.uses_youtube() && st.settings.yt_music.enabled;
        let pct = if mode.is_youtube_only() {
            100
        } else if !yt_on {
            0
        } else {
            st.settings.yt_music.super_wave_yt_percent.min(100)
        };
        (mode.is_youtube_only(), yt_on, pct)
    }

    fn snapshot_wave_block_filter(&self) -> WaveBlockFilter {
        let st = self.state.read();
        WaveBlockFilter {
            trashbin_enabled: st.settings.modules.trashbin,
            blocked_tracks: st.settings.modules.blocked_tracks.clone(),
            blocked_artists: st
                .settings
                .modules
                .blocked_artists
                .iter()
                .map(|a| a.trim().to_lowercase())
                .collect(),
            disliked_ids: st.disliked_ids.clone(),
            unavailable_ids: st.unavailable_track_ids.clone(),
        }
    }
    fn build_wave_options(
        &self,
        seeds: Vec<String>,
        track_to_start_from: Option<String>,
        queue: Vec<String>,
        sessions: Vec<RotorPriorSession>,
        incognito_override: Option<bool>,
        ai_reduced_override: Option<bool>,
    ) -> RotorSessionNewOptions {
        let st = self.state.read();
        RotorSessionNewOptions {
            seeds,
            incognito: incognito_override.unwrap_or(st.settings.wave_incognito),
            allow_explicit: st.settings.wave_allow_explicit,
            child: st.settings.wave_child_safe,
            ai_content_reduced: ai_reduced_override.unwrap_or(st.settings.wave_ai_reduced),
            track_to_start_from,
            queue,
            sessions,
        }
    }

    /// Ingest Yandex's server-computed `trackParameters` (`bpm`, `energy`, `hue`, `mixFade`)
    /// into state & pre-seed AI DJ cue points so Wave tracks mix with zero guesswork.
    fn ingest_rotor_track_params(&self, sequence: &[RotorSequenceItem]) {
        let mut st = self.state.write();
        let params_cap = if cfg!(any(target_os = "android", target_os = "ios")) { 64 } else { 256 };
        if st.wave_track_params.len() > params_cap {
            st.wave_track_params.clear();
        }
        for item in sequence {
            let Some(ref params) = item.track_parameters else {
                continue;
            };
            st.wave_track_params
                .insert(item.track.id.clone(), params.clone());

            // Seed AI DJ analysis with Yandex's official BPM / energy / mixFade windows
            // if local stratum-dsp hasn't analyzed this track yet.
            if !st.dj_analyses.contains_key(&item.track.id) {
                let raw_dur = item.track.duration_secs();
                let dur = if raw_dur.is_finite() && raw_dur > 0.0 {
                    raw_dur
                } else {
                    0.0
                };
                if let Some(bpm) = params.bpm.filter(|&b| (55.0..=210.0).contains(&b)) {
                    let (intro_cue, drop_cue, outro_cue) = if let Some(ref mf) = params.mix_fade {
                        let in_s = mf.in_start.clamp(0.0, (dur * 0.4).max(0.0));
                        let in_e = mf.in_stop.clamp(in_s, (dur * 0.45).max(in_s));
                        let out_s = if mf.out_start > 15.0 && mf.out_start < dur {
                            mf.out_start
                        } else {
                            (dur - 12.0).max(0.0)
                        };
                        (in_s, in_e, out_s)
                    } else {
                        (0.0, 0.0, (dur - 10.0).max(0.0))
                    };
                    let mid_cap = (dur - 12.0).max(0.0);
                    let mid = if mid_cap < 42.0 {
                        (dur * 0.48).min(mid_cap)
                    } else {
                        (dur * 0.48).clamp(42.0, 72.0).min(mid_cap)
                    };
                    crate::dj::insert_dj_analysis_bounded(
                        &mut st,
                        item.track.id.clone(),
                        TrackDjAnalysis {
                            bpm,
                            camelot: String::new(),
                            key_name: String::new(),
                            intro_cue_secs: intro_cue,
                            drop_cue_secs: drop_cue,
                            mid_exit_secs: mid,
                            outro_cue_secs: outro_cue,
                            beat_offset_secs: intro_cue % (60.0 / bpm as f64),
                            energy: params.energy.unwrap_or(0.6).clamp(0.05, 1.0),
                        },
                    );
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) async fn resolve_yt_seed_video_id_with_client(
        &self,
        yt: &noctune_ytmusic::YtMusicClient,
        seed_track: Option<&Track>,
        seeds: &[String],
    ) -> Option<String> {
        let mut staged_seed_query = None;
        let vid = self
            .resolve_yt_seed_video_id_staged(yt, seed_track, seeds, &mut staged_seed_query)
            .await;
        if let Some(q) = staged_seed_query {
            self.yt_wave_state.write().seed_query = Some(q);
        }
        vid
    }

    async fn resolve_yt_seed_video_id_staged(
        &self,
        yt: &noctune_ytmusic::YtMusicClient,
        seed_track: Option<&Track>,
        seeds: &[String],
        staged_seed_query: &mut Option<String>,
    ) -> Option<String> {
        let search_first_vid = |query: String| async move {
            if let Ok(Ok(res)) = tokio::time::timeout(
                Duration::from_secs(8),
                yt.search(&query, YtSearchFilter::Songs),
            )
            .await
            {
                return res
                    .tracks
                    .first()
                    .or_else(|| res.videos.first())
                    .map(|t| t.video_id.clone());
            }
            None
        };

        let resolve_track_to_vid = |tr: &Track| {
            let tr_clone = tr.clone();
            async move {
                if let Some(vid) = tr_clone.youtube_video_id() {
                    return Some(vid.to_string());
                }
                if let Some(link) = self.cache.get_canonical_link_for_ym(&tr_clone.id, None) {
                    return Some(link.yt_video_id);
                }
                if !tr_clone.artists.is_empty() && !tr_clone.title.trim().is_empty() {
                    let q = format!(
                        "{} {}",
                        tr_clone.artist_names(),
                        crate::uncensor::base_title(&tr_clone.title)
                    );
                    if let Ok(Ok(res)) = tokio::time::timeout(
                        Duration::from_secs(4),
                        yt.search(&q, YtSearchFilter::Songs),
                    )
                    .await
                        && let Some(matched) = res
                            .tracks
                            .iter()
                            .find(|cand| {
                                is_canonical_track_match(
                                    &tr_clone.artist_names(),
                                    &tr_clone.display_title(),
                                    tr_clone.duration_ms,
                                    None,
                                    &cand.artist_names(),
                                    &cand.title,
                                    cand.duration_secs.unwrap_or(0).saturating_mul(1000),
                                    None,
                                )
                            })
                            .or_else(|| res.tracks.first())
                    {
                        return Some(matched.video_id.clone());
                    }
                }
                None
            }
        };

        // 1. Evaluate EXPLICIT seeds FIRST before falling back to seed_track/queue/history/likes!
        if has_explicit_wave_seeds(seeds) {
            // 1a. Explicit entity seeds (`track:*`, `artist:*`, `album:*`, `playlist:*`)
            for raw in seeds {
                let s = raw.trim();
                if let Some(vid) = s
                    .strip_prefix("track:yt:")
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                {
                    return Some(vid.to_string());
                }
                if let Some(ym_id) = s
                    .strip_prefix("track:")
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                {
                    if let Some(link) = self.cache.get_canonical_link_for_ym(ym_id, None) {
                        return Some(link.yt_video_id);
                    }
                    if let Some(tr) = seed_track.filter(|t| t.id == ym_id)
                        && let Some(vid) = resolve_track_to_vid(tr).await
                    {
                        return Some(vid);
                    }
                    let cached_tr = {
                        let st = self.state.read();
                        st.current_track
                            .iter()
                            .chain(st.queue.iter())
                            .chain(st.liked_tracks.iter())
                            .chain(st.history_tracks.iter())
                            .find(|t| t.id == ym_id)
                            .cloned()
                    }
                    .or_else(|| self.cache.get_track(ym_id));
                    if let Some(tr) = cached_tr
                        && let Some(vid) = resolve_track_to_vid(&tr).await
                    {
                        return Some(vid);
                    }
                    if let Some(ym) = self.client()
                        && let Ok(Ok(mut tracks)) = tokio::time::timeout(
                            Duration::from_secs(4),
                            ym.get_tracks(&[ym_id.to_string()]),
                        )
                        .await
                        && let Some(tr) = tracks.drain(..).next()
                    {
                        let _ = self.cache.upsert_tracks(std::slice::from_ref(&tr));
                        if let Some(vid) = resolve_track_to_vid(&tr).await {
                            return Some(vid);
                        }
                    }
                }
                if let Some(cid) = s
                    .strip_prefix("artist:yt:")
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                {
                    if let Ok(Ok(detail)) =
                        tokio::time::timeout(Duration::from_secs(4), yt.get_artist(cid)).await
                    {
                        if let Some(first) = detail.top_tracks.first()
                            && !first.video_id.trim().is_empty()
                        {
                            return Some(first.video_id.clone());
                        }
                        if !detail.name.trim().is_empty() {
                            *staged_seed_query = Some(detail.name.clone());
                            if let Some(vid) = search_first_vid(detail.name).await {
                                return Some(vid);
                            }
                        }
                    }
                    let yt_aid = format!("yt:{cid}");
                    let fallback_name = {
                        let st = self.state.read();
                        st.liked_artists
                            .iter()
                            .find(|a| a.id == yt_aid)
                            .map(|a| a.name.clone())
                            .or_else(|| {
                                st.current_track
                                    .iter()
                                    .chain(st.queue.iter())
                                    .chain(st.liked_tracks.iter())
                                    .chain(st.history_tracks.iter())
                                    .flat_map(|t| t.artists.iter())
                                    .find(|a| a.id == yt_aid)
                                    .map(|a| a.name.clone())
                            })
                    }
                    .or_else(|| {
                        self.cache
                            .load_yt_liked_artists()
                            .into_iter()
                            .find(|a| a.id == yt_aid)
                            .map(|a| a.name)
                    });
                    if let Some(name) = fallback_name.filter(|n| !n.trim().is_empty()) {
                        *staged_seed_query = Some(name.clone());
                        if let Some(vid) = search_first_vid(name).await {
                            return Some(vid);
                        }
                    }
                } else if let Some(aid) = s
                    .strip_prefix("artist:")
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                {
                    let artist_name = {
                        let st = self.state.read();
                        st.liked_artists
                            .iter()
                            .find(|a| a.id == aid)
                            .map(|a| a.name.clone())
                            .or_else(|| {
                                st.current_track
                                    .iter()
                                    .chain(st.queue.iter())
                                    .chain(st.liked_tracks.iter())
                                    .chain(st.history_tracks.iter())
                                    .flat_map(|t| t.artists.iter())
                                    .find(|a| a.id == aid)
                                    .map(|a| a.name.clone())
                            })
                    };
                    if let Some(name) = artist_name.filter(|n| !n.trim().is_empty()) {
                        *staged_seed_query = Some(name.clone());
                        if let Some(vid) = search_first_vid(name).await {
                            return Some(vid);
                        }
                    } else if let Some(ym) = self.client()
                        && let Ok(Ok(brief)) =
                            tokio::time::timeout(Duration::from_secs(4), ym.get_artist_brief(aid))
                                .await
                    {
                        if let Some(top) = brief.popular_tracks.first()
                            && let Some(vid) = resolve_track_to_vid(top).await
                        {
                            return Some(vid);
                        }
                        let name = brief.artist.name.trim().to_string();
                        if !name.is_empty() {
                            *staged_seed_query = Some(name.clone());
                            if let Some(vid) = search_first_vid(name).await {
                                return Some(vid);
                            }
                        }
                    }
                }
                if let Some(bid) = s
                    .strip_prefix("album:yt:")
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                {
                    if let Ok(Ok(alb)) =
                        tokio::time::timeout(Duration::from_secs(4), yt.get_album(bid)).await
                    {
                        if let Some(first) = alb.tracks.first()
                            && !first.video_id.trim().is_empty()
                        {
                            return Some(first.video_id.clone());
                        }
                        if !alb.title.trim().is_empty() {
                            let q = if let Some(art) = alb.artists.first() {
                                format!("{} {}", art.name, alb.title)
                            } else {
                                alb.title
                            };
                            *staged_seed_query = Some(q.clone());
                            if let Some(vid) = search_first_vid(q).await {
                                return Some(vid);
                            }
                        }
                    }
                    let yt_alb_id = format!("yt:{bid}");
                    let alb_query = {
                        let st = self.state.read();
                        st.liked_albums
                            .iter()
                            .find(|a| a.id == yt_alb_id)
                            .map(|a| format!("{} {}", a.artist_names(), a.title).trim().to_string())
                    };
                    if let Some(q) = alb_query.filter(|s| !s.is_empty()) {
                        *staged_seed_query = Some(q.clone());
                        if let Some(vid) = search_first_vid(q).await {
                            return Some(vid);
                        }
                    }
                } else if let Some(ym_alb_id) = s
                    .strip_prefix("album:")
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                {
                    if let Some(ym) = self.client()
                        && let Ok(Ok(alb)) = tokio::time::timeout(
                            Duration::from_secs(4),
                            ym.get_album_with_tracks(ym_alb_id),
                        )
                        .await
                    {
                        let tracks = alb.all_tracks();
                        if let Some(first) = tracks.first()
                            && let Some(vid) = resolve_track_to_vid(first).await
                        {
                            return Some(vid);
                        }
                        if !alb.title.trim().is_empty() {
                            let q = if let Some(art) = alb.artists.first() {
                                format!("{} {}", art.name, alb.title)
                            } else {
                                alb.title
                            };
                            *staged_seed_query = Some(q.clone());
                            if let Some(vid) = search_first_vid(q).await {
                                return Some(vid);
                            }
                        }
                    }
                    let alb_query = {
                        let st = self.state.read();
                        st.liked_albums
                            .iter()
                            .find(|a| a.id == ym_alb_id)
                            .map(|a| format!("{} {}", a.artist_names(), a.title).trim().to_string())
                    };
                    if let Some(q) = alb_query.filter(|s| !s.is_empty()) {
                        *staged_seed_query = Some(q.clone());
                        if let Some(vid) = search_first_vid(q).await {
                            return Some(vid);
                        }
                    }
                }
                if let Some(kind_str) = s
                    .strip_prefix("playlist:0:")
                    .or_else(|| s.strip_prefix("playlist:0_"))
                    .map(str::trim)
                    && let Ok(kind) = kind_str.parse::<u64>()
                    && let Ok(pl) = self.resolve_yt_or_hybrid_playlist_with_client(yt, kind).await
                {
                    if let Some(vid) = pl
                        .tracks
                        .iter()
                        .filter_map(|e| e.track.as_ref())
                        .find_map(|t| t.youtube_video_id().map(str::to_string))
                    {
                        return Some(vid);
                    }
                    if let Some(first_tr) = pl.tracks.iter().filter_map(|e| e.track.as_ref()).next()
                        && let Some(vid) = resolve_track_to_vid(first_tr).await
                    {
                        return Some(vid);
                    }
                } else if let Some(rest) = s
                    .strip_prefix("playlist:")
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    && let Some((uid_s, kind_s)) = rest.split_once(':').or_else(|| rest.split_once('_'))
                    && let (Ok(uid), Ok(kind)) = (uid_s.parse::<u64>(), kind_s.parse::<u64>())
                    && uid != 0
                    && let Some(ym) = self.client()
                    && let Ok(Ok(pl)) =
                        tokio::time::timeout(Duration::from_secs(4), ym.get_playlist(uid, kind))
                            .await
                {
                    for first_tr in pl.tracks.iter().filter_map(|e| e.track.as_ref()).take(3) {
                        if let Some(vid) = resolve_track_to_vid(first_tr).await {
                            return Some(vid);
                        }
                    }
                    let pl_title = pl.title.trim().to_string();
                    if !pl_title.is_empty() {
                        *staged_seed_query = Some(pl_title.clone());
                        if let Some(vid) = search_first_vid(pl_title).await {
                            return Some(vid);
                        }
                    }
                }
            }

            // 1b. Explicit descriptive/slug seeds (genre, mood, activity, epoch, setting*, etc.)
            let seed_terms: Vec<String> = seeds
                .iter()
                .filter_map(|s| map_wave_seed_to_yt_query(s))
                .collect();
            if !seed_terms.is_empty() {
                let query = seed_terms.join(" ");
                *staged_seed_query = Some(query.clone());
                if let Some(vid) = search_first_vid(query).await {
                    return Some(vid);
                }
            }
        }

        // 2. Generic wave (`user:onyourwave` / empty) or fallback after explicit miss:
        //    anchor on seed_track -> queue -> history -> liked_tracks -> popular hits.
        if let Some(tr) = seed_track
            && let Some(vid) = resolve_track_to_vid(tr).await
        {
            return Some(vid);
        }

        let fallback_query = {
            let st = self.state.read();
            if let Some(vid) = st
                .queue
                .iter()
                .rev()
                .chain(st.history_tracks.iter())
                .find_map(|t| t.youtube_video_id().map(str::to_string))
            {
                return Some(vid);
            }
            let liked_yt_vids: Vec<String> = st
                .liked_tracks
                .iter()
                .filter_map(|t| t.youtube_video_id().map(str::to_string))
                .take(24)
                .collect();
            if !liked_yt_vids.is_empty() {
                let pick = (Utc::now().timestamp_millis().unsigned_abs() as usize)
                    % liked_yt_vids.len();
                return Some(liked_yt_vids[pick].clone());
            }
            if let Some(linked_vid) = st
                .history_tracks
                .iter()
                .chain(st.liked_tracks.iter())
                .find_map(|t| {
                    self.cache
                        .get_canonical_link_for_ym(&t.id, None)
                        .map(|l| l.yt_video_id)
                })
            {
                return Some(linked_vid);
            }
            if let Some(tr) = st
                .history_tracks
                .first()
                .or_else(|| st.liked_tracks.first())
                .filter(|t| !t.artists.is_empty() && !t.title.trim().is_empty())
            {
                format!(
                    "{} {}",
                    tr.artist_names(),
                    crate::uncensor::base_title(&tr.title)
                )
            } else {
                "popular music hits".to_string()
            }
        };

        *staged_seed_query = Some(fallback_query.clone());
        search_first_vid(fallback_query).await
    }

    pub(super) async fn fetch_yt_wave_tracks(
        &self,
        seed_track: Option<&Track>,
        seeds: &[String],
    ) -> Vec<Track> {
        let (models, staged_ws) = self.fetch_yt_wave_tracks_staged(seed_track, seeds).await;
        if !models.is_empty() {
            *self.yt_wave_state.write() = staged_ws;
        }
        models
    }

    async fn fetch_yt_wave_tracks_staged(
        &self,
        seed_track: Option<&Track>,
        seeds: &[String],
    ) -> (Vec<Track>, crate::YtWaveSessionState) {
        let mut staged_ws = crate::YtWaveSessionState::default();
        let Some(vid) = self
            .resolve_yt_seed_video_id_staged(
                self.yt.client(),
                seed_track,
                seeds,
                &mut staged_ws.seed_query,
            )
            .await
        else {
            return (Vec::new(), staged_ws);
        };
        let Ok(Ok((yt_tracks, next_cont))) = tokio::time::timeout(
            Duration::from_secs(10),
            self.yt
                .client()
                .get_next_radio_page(Some(&vid), None, None, None),
        )
        .await
        else {
            return (Vec::new(), staged_ws);
        };
        staged_ws.used_seeds.insert(vid.clone());
        staged_ws.continuation = next_cont;
        let models: Vec<Track> = yt_tracks
            .iter()
            .filter(|t| t.video_id != vid || seed_track.is_none())
            .map(crate::ytmusic::yt_track_to_model)
            .collect();
        if !models.is_empty() {
            let _ = self.cache.upsert_tracks(&models);
        }
        (models, staged_ws)
    }

    #[allow(clippy::too_many_arguments)]
    async fn fetch_yt_wave_refill_tracks<F>(
        &self,
        anchor_tail: Option<&Track>,
        queue_yt_vids: &[String],
        liked_yt_vids: &[String],
        seeds: &[String],
        dedup_context: &[Track],
        allow_explicit: bool,
        child_safe: bool,
        is_blocked: &F,
    ) -> Vec<Track>
    where
        F: Fn(&Track) -> bool,
    {
        const TARGET_MIN_FRESH: usize = 3;
        let mut accumulated: Vec<Track> = Vec::new();
        let mut local_dedup: Vec<Track> = dedup_context.to_vec();

        let absorb = |raw: Vec<noctune_ytmusic::YtTrack>,
                      accumulated: &mut Vec<Track>,
                      local_dedup: &mut Vec<Track>| {
            let models: Vec<Track> = raw
                .iter()
                .map(crate::ytmusic::yt_track_to_model)
                .collect();
            if !models.is_empty() {
                let _ = self.cache.upsert_tracks(&models);
            }
            let fresh = blend_hybrid_wave_tracks(
                Vec::new(),
                models,
                100,
                local_dedup,
                allow_explicit,
                child_safe,
                is_blocked,
            );
            for tr in fresh {
                local_dedup.push(tr.clone());
                accumulated.push(tr);
            }
        };

        // 1. Try existing YT radio continuation token first!
        // Clone instead of take so a timeout cancellation (e.g. outer 12s deadline) never drops it.
        let cont_opt = self.yt_wave_state.read().continuation.clone();
        if let Some(cont) = cont_opt {
            match tokio::time::timeout(
                Duration::from_secs(10),
                self.yt
                    .client()
                    .get_next_radio_page(None, None, None, Some(&cont)),
            )
            .await
            {
                Ok(Ok((yt_tracks, next_cont))) => {
                    {
                        let mut ws = self.yt_wave_state.write();
                        if ws.continuation.as_deref() == Some(cont.as_str()) {
                            ws.continuation = next_cont;
                        }
                    }
                    absorb(yt_tracks, &mut accumulated, &mut local_dedup);
                    if accumulated.len() >= TARGET_MIN_FRESH {
                        return accumulated;
                    }
                }
                Ok(Err(_)) => {
                    let mut ws = self.yt_wave_state.write();
                    if ws.continuation.as_deref() == Some(cont.as_str()) {
                        ws.continuation = None;
                    }
                }
                Err(_) => {
                    // Timeout: retain continuation token for a subsequent retry.
                }
            }
        }

        // 2. Anchor on the LAST track in queue (NOT current_track!)
        let mut candidate_vids: Vec<String> = Vec::new();
        if let Some(tail) = anchor_tail {
            if let Some(vid) = tail.youtube_video_id() {
                candidate_vids.push(vid.to_string());
            } else if let Some(link) = self.cache.get_canonical_link_for_ym(&tail.id, None) {
                candidate_vids.push(link.yt_video_id);
            }
        }
        // 3. Rotate through unused YT tracks from queue tail -> liked tracks
        for vid in queue_yt_vids.iter().rev() {
            if !candidate_vids.iter().any(|v| v == vid) {
                candidate_vids.push(vid.clone());
            }
        }
        for vid in liked_yt_vids {
            if !candidate_vids.iter().any(|v| v == vid) {
                candidate_vids.push(vid.clone());
            }
        }

        let mut attempts = 0usize;
        for vid in candidate_vids {
            if accumulated.len() >= TARGET_MIN_FRESH || attempts >= 4 {
                break;
            }
            let already_used = self.yt_wave_state.read().used_seeds.contains(&vid);
            if already_used {
                continue;
            }
            attempts += 1;
            self.yt_wave_state.write().used_seeds.insert(vid.clone());
            if let Ok(Ok((yt_tracks, next_cont))) = tokio::time::timeout(
                Duration::from_secs(5),
                self.yt
                    .client()
                    .get_next_radio_page(Some(&vid), None, None, None),
            )
            .await
            {
                if next_cont.is_some() {
                    self.yt_wave_state.write().continuation = next_cont;
                }
                absorb(yt_tracks, &mut accumulated, &mut local_dedup);
            }
        }

        // 4. Final anti-stall fallback: search using seed query / explicit seeds / tail artist
        if accumulated.len() < TARGET_MIN_FRESH {
            let query = self
                .yt_wave_state
                .read()
                .seed_query
                .clone()
                .filter(|q| !q.trim().is_empty())
                .or_else(|| {
                    let terms: Vec<String> = seeds
                        .iter()
                        .filter_map(|s| map_wave_seed_to_yt_query(s))
                        .collect();
                    (!terms.is_empty()).then(|| terms.join(" "))
                })
                .or_else(|| {
                    anchor_tail
                        .filter(|t| !t.artists.is_empty())
                        .map(|t| format!("{} mix", t.artist_names()))
                })
                .unwrap_or_else(|| "popular music hits".to_string());

            if let Ok(Ok(res)) = tokio::time::timeout(
                Duration::from_secs(4),
                self.yt.client().search(&query, YtSearchFilter::Songs),
            )
            .await
            {
                let next_seed = res
                    .tracks
                    .iter()
                    .find(|t| !self.yt_wave_state.read().used_seeds.contains(&t.video_id))
                    .map(|t| t.video_id.clone());
                absorb(res.tracks, &mut accumulated, &mut local_dedup);
                if accumulated.len() < TARGET_MIN_FRESH
                    && let Some(vid) = next_seed
                {
                    self.yt_wave_state.write().used_seeds.insert(vid.clone());
                    if let Ok(Ok((yt_tracks, next_cont))) = tokio::time::timeout(
                        Duration::from_secs(5),
                        self.yt
                            .client()
                            .get_next_radio_page(Some(&vid), None, None, None),
                    )
                    .await
                    {
                        self.yt_wave_state.write().continuation = next_cont;
                        absorb(yt_tracks, &mut accumulated, &mut local_dedup);
                    }
                }
            }
        }

        accumulated
    }

    async fn activate_yt_only_wave_with_state(
        self: &Arc<Self>,
        tracks: Vec<Track>,
        seeds: Vec<String>,
        title: String,
        incognito: bool,
        ai_reduced: bool,
        next_yt_state: Option<crate::YtWaveSessionState>,
    ) {
        let tracks = dedupe_tracks_preserve_order(tracks);
        if tracks.is_empty() {
            self.emit(CoreNotification::Toast(
                "YouTube Music радио не вернуло треки".into(),
            ));
            return;
        }
        let wave_name = if title.trim().is_empty() {
            "Super-Wave · YouTube Music".to_string()
        } else {
            title
        };
        *self.yt_wave_state.write() = next_yt_state.unwrap_or_default();
        *self.rotor.write() = None;
        {
            let mut st = self.state.write();
            st.wave_active = true;
            st.wave_generative_active = false;
            st.wave_title = wave_name;
            st.wave_seeds = seeds;
            st.wave_session_id = None;
            st.wave_feedback_count = 0;
            st.wave_incognito = incognito;
            st.wave_ai_reduced = ai_reduced;
            st.wave_allow_explicit = st.settings.wave_allow_explicit;
            st.wave_child_safe = st.settings.wave_child_safe;
            st.wave_mood_level = st.settings.wave_mood_level;
            st.wave_energy_level = st.settings.wave_energy_level;
            st.shuffle = false;
            st.smart_shuffle = false;
        }
        self.play_queue(tracks, 0, true).await;
        self.broadcast_jam_state_if_host();
    }

    async fn activate_rotor_response(
        self: &Arc<Self>,
        resp: RotorSessionResponse,
        seeds: Vec<String>,
        fallback_title: String,
        incognito: bool,
        ai_reduced: bool,
        prior_feedbacks: Vec<RotorFeedbackPayload>,
    ) {
        self.activate_rotor_response_with_yt_state(
            resp,
            Vec::new(),
            0,
            seeds,
            fallback_title,
            incognito,
            ai_reduced,
            prior_feedbacks,
            None,
        )
        .await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn activate_rotor_response_with_yt_state(
        self: &Arc<Self>,
        resp: RotorSessionResponse,
        yt_tracks: Vec<Track>,
        yt_percent: u8,
        seeds: Vec<String>,
        fallback_title: String,
        incognito: bool,
        ai_reduced: bool,
        prior_feedbacks: Vec<RotorFeedbackPayload>,
        next_yt_state: Option<crate::YtWaveSessionState>,
    ) {
        self.ingest_rotor_track_params(&resp.sequence);
        let ym_tracks = dedupe_tracks_preserve_order(
            resp.sequence.into_iter().map(|s| s.track).collect(),
        );
        let (allow_explicit, child_safe, dedup_ctx) = {
            let st = self.state.read();
            let mut ctx = st.history_tracks.iter().take(20).cloned().collect::<Vec<_>>();
            ctx.extend(st.queue.iter().rev().take(10).cloned());
            (
                st.settings.wave_allow_explicit,
                st.settings.wave_child_safe,
                ctx,
            )
        };
        let block_filter = self.snapshot_wave_block_filter();
        let using_yt_blend = yt_percent > 0 && !yt_tracks.is_empty();
        let tracks = if using_yt_blend {
            blend_hybrid_wave_tracks(
                ym_tracks,
                yt_tracks,
                yt_percent,
                &dedup_ctx,
                allow_explicit,
                child_safe,
                |tr| block_filter.is_blocked(tr),
            )
        } else {
            filter_wave_tracks_policy(ym_tracks, allow_explicit, child_safe, |tr| {
                block_filter.is_blocked(tr)
            })
        };
        if tracks.is_empty() {
            self.emit(CoreNotification::Toast("Волна не вернула треки".into()));
            return;
        }
        *self.yt_wave_state.write() = if using_yt_blend {
            next_yt_state.unwrap_or_default()
        } else {
            crate::YtWaveSessionState::default()
        };
        let wave_name = resp
            .wave
            .as_ref()
            .map(|w| w.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or(fallback_title);
        let sid = resp.radio_session_id.clone();
        let bid = resp.batch_id.clone();

        let started_event = RotorFeedbackPayload {
            event: RotorFeedbackEvent {
                event_type: "radioStarted".into(),
                timestamp: Utc::now().to_rfc3339(),
                track_id: None,
                total_played_seconds: None,
            },
            batch_id: bid.clone(),
        };
        let mut hist = prior_feedbacks;
        if hist.len() > 38 {
            let drain = hist.len() - 38;
            hist.drain(0..drain);
        }
        hist.push(started_event.clone());
        let hist_len = hist.len();

        *self.rotor.write() = Some(RotorState {
            session_id: sid.clone(),
            batch_id: bid.clone(),
            seeds: seeds.clone(),
            pending_feedbacks: Vec::new(),
            history_feedbacks: hist,
        });
        crate::diagnostics::record_diag_event(
            "wave_start",
            format!(
                "sid={} tracks={} seeds={:?}",
                sid.chars().take(8).collect::<String>(),
                tracks.len(),
                self.rotor.read().as_ref().map(|r| &r.seeds)
            ),
        );
        {
            let mut st = self.state.write();
            st.wave_active = true;
            st.wave_generative_active = false;
            st.wave_title = wave_name;
            st.wave_seeds = seeds;
            st.wave_session_id = Some(sid.clone());
            st.wave_feedback_count = hist_len;
            st.wave_incognito = incognito;
            st.wave_ai_reduced = ai_reduced;
            st.wave_allow_explicit = st.settings.wave_allow_explicit;
            st.wave_child_safe = st.settings.wave_child_safe;
            st.wave_mood_level = st.settings.wave_mood_level;
            st.wave_energy_level = st.settings.wave_energy_level;
            st.shuffle = false;
            st.smart_shuffle = false;
        }
        if let Some(cli) = self.client()
            && !incognito
        {
            self.rt_handle.spawn(async move {
                let _ = cli
                    .rotor_session_feedbacks_batch(&sid, std::slice::from_ref(&started_event))
                    .await;
            });
        }

        self.play_queue(tracks, 0, true).await;
        self.broadcast_jam_state_if_host();
    }

    /// Start Rotor v2 ("My Vibe" or Vibe by arbitrary multi-seed combinations).
    pub async fn start_wave(self: &Arc<Self>, seeds: Vec<String>, title: String) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::StartWave {
                seeds,
                title,
                session_id: None,
                continue_from_current: false,
                uncensor: Some(self.build_connect_uncensor_policy()),
            });
            return;
        }
        self.start_wave_local(seeds, title).await;
    }

    pub(crate) async fn start_wave_with_session_local(
        self: &Arc<Self>,
        seeds: Vec<String>,
        title: String,
        session_id: Option<String>,
    ) {
        let (yt_only, yt_enabled, yt_percent) = self.wave_yt_blend_config();
        let yt_entity_seed = has_yt_entity_seed(&seeds);
        if self.client().is_none() || yt_only || (yt_enabled && (yt_percent == 100 || yt_entity_seed))
        {
            self.start_wave_local(seeds, title).await;
            return;
        }
        if let Some(sid) = session_id.filter(|s| !s.trim().is_empty())
            && let Some(cli) = self.client()
        {
            let (recent_ids, incog, allow_explicit, ai_red, cur_track) = {
                let st = self.state.read();
                (
                    collect_recent_wave_queue_ids(&st.queue, &st.history_tracks, 20),
                    st.settings.wave_incognito,
                    st.settings.wave_allow_explicit,
                    st.settings.wave_ai_reduced,
                    st.current_track.clone(),
                )
            };
            let explicit_seeds = has_explicit_wave_seeds(&seeds);
            let yt_seed_track = (!explicit_seeds).then_some(cur_track.as_ref()).flatten();
            let (clone_res, (yt_tracks, yt_ws)) = if yt_enabled && (1..=99).contains(&yt_percent) {
                tokio::join!(
                    cli.rotor_session_clone(&sid, &recent_ids, &[], incog, allow_explicit, ai_red),
                    self.fetch_yt_wave_tracks_staged(yt_seed_track, &seeds),
                )
            } else {
                (
                    cli.rotor_session_clone(&sid, &recent_ids, &[], incog, allow_explicit, ai_red)
                        .await,
                    (Vec::new(), crate::YtWaveSessionState::default()),
                )
            };
            match clone_res {
                Ok(resp) if !resp.sequence.is_empty() => {
                    self.activate_rotor_response_with_yt_state(
                        resp,
                        yt_tracks,
                        yt_percent,
                        seeds,
                        title,
                        incog,
                        ai_red,
                        Vec::new(),
                        Some(yt_ws),
                    )
                    .await;
                    return;
                }
                Err(e) => {
                    tracing::debug!("Remote StartWave clone({sid}) failed, falling back to new session: {e:#}");
                }
                _ => {}
            }
        }
        self.start_wave_local(seeds, title).await;
    }

    pub(crate) async fn start_wave_local(self: &Arc<Self>, seeds: Vec<String>, title: String) {
        // Native YouTube Music Mood/Genre category seed (`yt_mood_genre:{browse_id}|{params}`)
        if let Some(raw_mg) = seeds
            .iter()
            .find_map(|s| s.trim().strip_prefix("yt_mood_genre:"))
        {
            let (browse_id, params) = raw_mg
                .split_once('|')
                .map(|(b, p)| (b.trim().to_string(), p.trim().to_string()))
                .unwrap_or_else(|| (raw_mg.trim().to_string(), String::new()));
            if !browse_id.is_empty() {
                self.start_yt_mood_genre_wave_local(title, browse_id, params)
                    .await;
                return;
            }
        }
        // Native YouTube Music Mix/Playlist radio seed (`yt_playlist:{playlist_id}`)
        if let Some(raw_pid) = seeds
            .iter()
            .find_map(|s| s.trim().strip_prefix("yt_playlist:"))
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.start_yt_playlist_radio_local(raw_pid.to_string(), title)
                .await;
            return;
        }

        let (yt_only, yt_enabled, yt_percent) = self.wave_yt_blend_config();
        let (recent_ids, incog, ai_red, allow_exp, child_safe, cur_track) = {
            let st = self.state.read();
            (
                collect_recent_wave_queue_ids(&st.queue, &st.history_tracks, 20),
                st.settings.wave_incognito,
                st.settings.wave_ai_reduced,
                st.settings.wave_allow_explicit,
                st.settings.wave_child_safe,
                st.current_track.clone(),
            )
        };
        let block_filter = self.snapshot_wave_block_filter();
        let explicit_seeds = has_explicit_wave_seeds(&seeds);
        let yt_entity_seed = has_yt_entity_seed(&seeds);
        let yt_seed_track = (!explicit_seeds).then_some(cur_track.as_ref()).flatten();

        let Some(cli) = self.client() else {
            if yt_only || (yt_enabled && yt_percent > 0) {
                let (yt_tracks, yt_ws) = self.fetch_yt_wave_tracks_staged(yt_seed_track, &seeds).await;
                let filtered = blend_hybrid_wave_tracks(
                    Vec::new(),
                    yt_tracks,
                    100,
                    &[],
                    allow_exp,
                    child_safe,
                    |t| block_filter.is_blocked(t),
                );
                self.activate_yt_only_wave_with_state(
                    filtered,
                    seeds,
                    title,
                    incog,
                    ai_red,
                    Some(yt_ws),
                )
                .await;
                return;
            }
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };

        // Even in Hybrid mode, if ANY seed references a YT entity (`track:yt:`, `artist:yt:`,
        // `album:yt:`, `playlist:0:`), route directly to YT Wave instead of sending `yt:` IDs to Yandex Rotor!
        if yt_enabled && (yt_percent == 100 || yt_entity_seed) {
            let (yt_tracks, yt_ws) = self.fetch_yt_wave_tracks_staged(yt_seed_track, &seeds).await;
            let filtered = blend_hybrid_wave_tracks(
                Vec::new(),
                yt_tracks,
                100,
                &[],
                allow_exp,
                child_safe,
                |t| block_filter.is_blocked(t),
            );
            if !filtered.is_empty() || yt_entity_seed {
                self.activate_yt_only_wave_with_state(
                    filtered,
                    seeds,
                    title,
                    incog,
                    ai_red,
                    Some(yt_ws),
                )
                .await;
                return;
            }
        }

        let opts = self.build_wave_options(seeds.clone(), None, recent_ids, Vec::new(), None, None);
        if yt_enabled && (1..=99).contains(&yt_percent) {
            let (ym_res, (yt_tracks, yt_ws)) = tokio::join!(
                cli.rotor_session_new_full(&opts),
                self.fetch_yt_wave_tracks_staged(yt_seed_track, &seeds),
            );
            match ym_res {
                Ok(resp) => {
                    self.activate_rotor_response_with_yt_state(
                        resp,
                        yt_tracks,
                        yt_percent,
                        seeds,
                        title,
                        incog,
                        ai_red,
                        Vec::new(),
                        Some(yt_ws),
                    )
                    .await;
                }
                Err(e) => {
                    let filtered_yt = blend_hybrid_wave_tracks(
                        Vec::new(),
                        yt_tracks,
                        100,
                        &[],
                        allow_exp,
                        child_safe,
                        |t| block_filter.is_blocked(t),
                    );
                    if !filtered_yt.is_empty() {
                        self.activate_yt_only_wave_with_state(
                            filtered_yt,
                            seeds,
                            title,
                            incog,
                            ai_red,
                            Some(yt_ws),
                        )
                        .await;
                    } else {
                        self.emit(CoreNotification::Toast(format!("Ошибка запуска Волны: {e}")));
                    }
                }
            }
            return;
        }

        match cli.rotor_session_new_full(&opts).await {
            Ok(resp) => {
                self.activate_rotor_response(resp, seeds, title, incog, ai_red, Vec::new())
                    .await;
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка запуска Волны: {e}")));
            }
        }
    }

    /// Launch a saved WavePreset, cloning its warmed-up session or replaying its captured
    /// feedback history when available!
    pub async fn start_wave_preset(self: &Arc<Self>, preset: WavePreset) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::StartWave {
                seeds: preset.seeds,
                title: preset.name,
                session_id: preset.session_id,
                continue_from_current: false,
                uncensor: Some(self.build_connect_uncensor_policy()),
            });
            return;
        }
        self.start_wave_preset_local(preset).await;
    }

    pub(crate) async fn start_wave_preset_local(self: &Arc<Self>, preset: WavePreset) {
        let (yt_only, yt_enabled, yt_percent) = self.wave_yt_blend_config();
        let yt_entity_seed = has_yt_entity_seed(&preset.seeds);
        let Some(cli) = self.client() else {
            if self.is_youtube_enabled() {
                self.start_wave_local(preset.seeds, preset.name).await;
                return;
            }
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        if yt_only || (yt_enabled && (yt_percent == 100 || yt_entity_seed)) {
            self.start_wave_local(preset.seeds, preset.name).await;
            return;
        }
        let (allow_explicit, child_safe, cur_track) = {
            let st = self.state.read();
            (
                st.settings.wave_allow_explicit,
                st.settings.wave_child_safe,
                st.current_track.clone(),
            )
        };
        let block_filter = self.snapshot_wave_block_filter();
        let explicit_seeds = has_explicit_wave_seeds(&preset.seeds);
        let yt_seed_track = (!explicit_seeds).then_some(cur_track.as_ref()).flatten();
        let use_hybrid = yt_enabled && (1..=99).contains(&yt_percent);
        let mut cached_yt: Option<(Vec<Track>, crate::YtWaveSessionState)> = None;

        // 1. Try cloning the warmed-up Rotor session directly if we captured one
        if let Some(ref saved_sid) = preset.session_id {
            let (clone_res, yt_opt) = if use_hybrid {
                let (cr, yr) = tokio::join!(
                    cli.rotor_session_clone(
                        saved_sid,
                        &[],
                        &preset.saved_feedbacks,
                        preset.incognito,
                        allow_explicit,
                        preset.ai_content_reduced,
                    ),
                    self.fetch_yt_wave_tracks_staged(yt_seed_track, &preset.seeds),
                );
                (cr, Some(yr))
            } else {
                (
                    cli.rotor_session_clone(
                        saved_sid,
                        &[],
                        &preset.saved_feedbacks,
                        preset.incognito,
                        allow_explicit,
                        preset.ai_content_reduced,
                    )
                    .await,
                    None,
                )
            };
            let (yt_tracks, yt_ws) = if let Some(pair) = yt_opt {
                cached_yt = Some((pair.0.clone(), crate::YtWaveSessionState {
                    continuation: pair.1.continuation.clone(),
                    used_seeds: pair.1.used_seeds.clone(),
                    seed_query: pair.1.seed_query.clone(),
                }));
                pair
            } else {
                (Vec::new(), crate::YtWaveSessionState::default())
            };
            match clone_res {
                Ok(resp) if !resp.sequence.is_empty() => {
                    self.emit(CoreNotification::Toast(format!(
                        "Восстановлен разогретый вайб «{}»",
                        preset.name
                    )));
                    self.activate_rotor_response_with_yt_state(
                        resp,
                        yt_tracks,
                        yt_percent,
                        preset.seeds,
                        preset.name,
                        preset.incognito,
                        preset.ai_content_reduced,
                        preset.saved_feedbacks,
                        Some(yt_ws),
                    )
                    .await;
                    return;
                }
                Err(e) => {
                    tracing::debug!("Saved session clone expired, falling back to prior sessions: {e:#}");
                }
                _ => {}
            }
        }

        // 2. Fallback: start new session passing prior session + saved feedbacks so Rotor warms up fast
        let prior = preset.session_id.clone().map(|sid| RotorPriorSession {
            session_id: sid,
            seeds: preset.seeds.clone(),
            feedbacks: preset.saved_feedbacks.clone(),
        });
        let opts = self.build_wave_options(
            preset.seeds.clone(),
            None,
            Vec::new(),
            prior.into_iter().collect(),
            Some(preset.incognito),
            Some(preset.ai_content_reduced),
        );
        let (ym_res, (yt_tracks, yt_ws)) = if use_hybrid {
            if let Some(pair) = cached_yt {
                (cli.rotor_session_new_full(&opts).await, pair)
            } else {
                tokio::join!(
                    cli.rotor_session_new_full(&opts),
                    self.fetch_yt_wave_tracks_staged(yt_seed_track, &preset.seeds),
                )
            }
        } else {
            (
                cli.rotor_session_new_full(&opts).await,
                (Vec::new(), crate::YtWaveSessionState::default()),
            )
        };
        match ym_res {
            Ok(resp) => {
                self.activate_rotor_response_with_yt_state(
                    resp,
                    yt_tracks,
                    yt_percent,
                    preset.seeds,
                    preset.name,
                    opts.incognito,
                    opts.ai_content_reduced,
                    preset.saved_feedbacks,
                    Some(yt_ws),
                )
                .await;
            }
            Err(e) => {
                if use_hybrid {
                    let filtered_yt = blend_hybrid_wave_tracks(
                        Vec::new(),
                        yt_tracks,
                        100,
                        &[],
                        allow_explicit,
                        child_safe,
                        |t| block_filter.is_blocked(t),
                    );
                    if !filtered_yt.is_empty() {
                        self.activate_yt_only_wave_with_state(
                            filtered_yt,
                            preset.seeds,
                            preset.name,
                            opts.incognito,
                            opts.ai_content_reduced,
                            Some(yt_ws),
                        )
                        .await;
                        return;
                    }
                }
                self.emit(CoreNotification::Toast(format!("Ошибка запуска пресета: {e}")));
            }
        }
    }

    /// Seamlessly continue playback with a Wave anchored on the currently playing track
    /// (`trackToStartFrom`) WITHOUT interrupting the playing audio!
    pub async fn continue_wave_from_current_track(self: &Arc<Self>) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::StartWave {
                seeds: Vec::new(),
                title: String::new(),
                session_id: None,
                continue_from_current: true,
                uncensor: Some(self.build_connect_uncensor_policy()),
            });
            return;
        }
        self.continue_wave_from_current_track_local().await;
    }

    pub(crate) async fn continue_wave_from_current_track_local(self: &Arc<Self>) {
        let (cur_track, recent_ids, yt_enabled, yt_percent, incog, ai_red, allow_exp, child_safe) = {
            let st = self.state.read();
            let cur = st.current_track.clone();
            let ids = collect_recent_wave_queue_ids(&st.queue, &st.history_tracks, 15);
            let mode = st.settings.effective_provider_mode();
            let yt_on = mode.uses_youtube() && st.settings.yt_music.enabled;
            let yt_pct = if mode.is_youtube_only() {
                100
            } else if !yt_on {
                0
            } else {
                st.settings.yt_music.super_wave_yt_percent.min(100)
            };
            (
                cur,
                ids,
                yt_on,
                yt_pct,
                st.settings.wave_incognito,
                st.settings.wave_ai_reduced,
                st.settings.wave_allow_explicit,
                st.settings.wave_child_safe,
            )
        };
        let Some(cur) = cur_track else {
            self.emit(CoreNotification::Toast("Сначала включи трек".into()));
            return;
        };
        if cur.id.starts_with("generative:") {
            self.emit(CoreNotification::Toast("Для нейромузыки нельзя запустить волну по треку".into()));
            return;
        }
        let block_filter = self.snapshot_wave_block_filter();
        let cli_opt = self.client();
        if cur.is_youtube() || cli_opt.is_none() || (yt_enabled && yt_percent == 100) {
            if !yt_enabled {
                self.emit(CoreNotification::Toast(
                    if cli_opt.is_none() {
                        "Сначала войди в аккаунт"
                    } else {
                        "YouTube Music отключён в настройках"
                    }
                    .into(),
                ));
                return;
            }
            let seeds = vec![format!("track:{}", cur.id)];
            let (yt_tracks, yt_ws) = self.fetch_yt_wave_tracks_staged(Some(&cur), &seeds).await;
            let next_tracks = blend_hybrid_wave_tracks(
                Vec::new(),
                yt_tracks,
                100,
                std::slice::from_ref(&cur),
                allow_exp,
                child_safe,
                |t| block_filter.is_blocked(t),
            );
            if next_tracks.is_empty() {
                self.emit(CoreNotification::Toast("Волна не вернула продолжение".into()));
                return;
            }
            let wave_name = format!("Волна по «{}»", cur.title);
            *self.yt_wave_state.write() = yt_ws;
            *self.rotor.write() = None;
            {
                let mut st = self.state.write();
                let keep_len = (st.queue_index + 1).min(st.queue.len());
                st.truncate_queue(keep_len);
                for tr in next_tracks {
                    st.push_queue_track(tr);
                }
                st.queue_revision = st.queue_revision.wrapping_add(1);
                st.wave_active = true;
                st.wave_generative_active = false;
                st.wave_title = wave_name.clone();
                st.wave_seeds = seeds;
                st.wave_session_id = None;
                st.wave_feedback_count = 0;
                st.wave_incognito = incog;
                st.wave_ai_reduced = ai_red;
                st.wave_allow_explicit = st.settings.wave_allow_explicit;
                st.wave_child_safe = st.settings.wave_child_safe;
                st.wave_mood_level = st.settings.wave_mood_level;
                st.wave_energy_level = st.settings.wave_energy_level;
            }
            self.publish_connect_queue_manifest();
            self.publish_connect_state();
            self.clear_preload_sync();
            self.broadcast_jam_state_if_host();
            self.maybe_preload_next().await;
            self.emit(CoreNotification::Toast(format!(
                "Бесшовное продолжение: {wave_name}"
            )));
            return;
        }
        let Some(cli) = cli_opt else {
            self.emit(CoreNotification::Toast("Сначала войди в аккаунт".into()));
            return;
        };
        let seeds = vec![format!("track:{}", cur.id)];
        let opts = self.build_wave_options(
            seeds.clone(),
            Some(cur.id.clone()),
            recent_ids,
            Vec::new(),
            None,
            None,
        );
        let incog = opts.incognito;
        let ai_red = opts.ai_content_reduced;
        let (ym_res, (yt_tracks, yt_ws)) = if yt_enabled && (1..=99).contains(&yt_percent) {
            tokio::join!(
                cli.rotor_session_new_full(&opts),
                self.fetch_yt_wave_tracks_staged(Some(&cur), &seeds),
            )
        } else {
            (
                cli.rotor_session_new_full(&opts).await,
                (Vec::new(), crate::YtWaveSessionState::default()),
            )
        };
        match ym_res {
            Ok(resp) => {
                self.ingest_rotor_track_params(&resp.sequence);
                let ym_next: Vec<Track> = resp
                    .sequence
                    .into_iter()
                    .map(|s| s.track)
                    .filter(|t| t.id != cur.id)
                    .collect();
                let using_yt_blend = yt_enabled && yt_percent > 0 && !yt_tracks.is_empty();
                let next_tracks = if using_yt_blend {
                    blend_hybrid_wave_tracks(
                        ym_next,
                        yt_tracks,
                        yt_percent,
                        std::slice::from_ref(&cur),
                        allow_exp,
                        child_safe,
                        |t| block_filter.is_blocked(t),
                    )
                } else {
                    filter_wave_tracks_policy(ym_next, allow_exp, child_safe, |t| {
                        block_filter.is_blocked(t)
                    })
                };
                if next_tracks.is_empty() {
                    self.emit(CoreNotification::Toast("Волна не вернула продолжение".into()));
                    return;
                }
                *self.yt_wave_state.write() = if using_yt_blend {
                    yt_ws
                } else {
                    crate::YtWaveSessionState::default()
                };
                let wave_name = resp
                    .wave
                    .as_ref()
                    .map(|w| w.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| format!("Волна по «{}»", cur.title));
                let sid = resp.radio_session_id.clone();
                let bid = resp.batch_id.clone();
                let started_ev = RotorFeedbackPayload {
                    event: RotorFeedbackEvent {
                        event_type: "radioStarted".into(),
                        timestamp: Utc::now().to_rfc3339(),
                        track_id: Some(cur.id.clone()),
                        total_played_seconds: None,
                    },
                    batch_id: bid.clone(),
                };
                *self.rotor.write() = Some(RotorState {
                    session_id: sid.clone(),
                    batch_id: bid.clone(),
                    seeds: seeds.clone(),
                    pending_feedbacks: Vec::new(),
                    history_feedbacks: vec![started_ev.clone()],
                });
                {
                    let mut st = self.state.write();
                    // Keep current track playing seamlessly; replace only upcoming queue after it!
                    let keep_len = (st.queue_index + 1).min(st.queue.len());
                    st.truncate_queue(keep_len);
                    for tr in next_tracks {
                        st.push_queue_track(tr);
                    }
                    st.queue_revision = st.queue_revision.wrapping_add(1);
                    st.wave_active = true;
                    st.wave_generative_active = false;
                    st.wave_title = wave_name.clone();
                    st.wave_seeds = seeds;
                    st.wave_session_id = Some(sid.clone());
                    st.wave_feedback_count = 1;
                    st.wave_incognito = incog;
                    st.wave_ai_reduced = ai_red;
                    st.wave_allow_explicit = st.settings.wave_allow_explicit;
                    st.wave_child_safe = st.settings.wave_child_safe;
                    st.wave_mood_level = st.settings.wave_mood_level;
                    st.wave_energy_level = st.settings.wave_energy_level;
                }
                self.publish_connect_queue_manifest();
                self.publish_connect_state();
                self.clear_preload_sync();
                self.broadcast_jam_state_if_host();
                self.maybe_preload_next().await;
                if !incog {
                    self.rt_handle.spawn(async move {
                        let _ = cli
                            .rotor_session_feedbacks_batch(&sid, std::slice::from_ref(&started_ev))
                            .await;
                    });
                }
                self.emit(CoreNotification::Toast(format!(
                    "Бесшовное продолжение: {wave_name}"
                )));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Ошибка продолжения волной: {e}"
                )));
            }
        }
    }

    /// Fork / clone the currently active warmed-up Rotor session (`POST /rotor/session/{id}/clone`)
    /// preserving accumulated feedbacks while refreshing the upcoming track batch!
    pub async fn clone_current_wave(self: &Arc<Self>) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast(
                if self.is_youtube_only() {
                    "Клонирование сессии доступно только в режиме Яндекс Музыки"
                } else {
                    "Сначала войди в аккаунт"
                }
                .into(),
            ));
            return;
        };
        let snap = {
            let rg = self.rotor.read();
            rg.as_ref().map(|r| {
                (
                    r.session_id.clone(),
                    r.seeds.clone(),
                    r.history_feedbacks.clone(),
                )
            })
        };
        let Some((sid, seeds, hist)) = snap else {
            self.emit(CoreNotification::Toast("Сначала включи Волну".into()));
            return;
        };
        let (queue_ids, incog, allow_exp, child_safe, ai_red, title) = {
            let st = self.state.read();
            let ids = collect_recent_wave_queue_ids(&st.queue, &st.history_tracks, 15);
            (
                ids,
                st.settings.wave_incognito,
                st.settings.wave_allow_explicit,
                st.settings.wave_child_safe,
                st.settings.wave_ai_reduced,
                st.wave_title.clone(),
            )
        };
        let block_filter = self.snapshot_wave_block_filter();
        match cli
            .rotor_session_clone(&sid, &queue_ids, &hist, incog, allow_exp, ai_red)
            .await
        {
            Ok(resp) => {
                self.ingest_rotor_track_params(&resp.sequence);
                let fresh = filter_wave_tracks_policy(
                    resp.sequence.into_iter().map(|s| s.track).collect(),
                    allow_exp,
                    child_safe,
                    |t| block_filter.is_blocked(t),
                );
                if fresh.is_empty() {
                    self.emit(CoreNotification::Toast("Клон сессии не вернул треки".into()));
                    return;
                }
                let new_sid = resp.radio_session_id.clone();
                let new_bid = resp.batch_id.clone();
                let hist_len = hist.len();
                {
                    let mut st = self.state.write();
                    let mut rg = self.rotor.write();
                    if !st.wave_active
                        || st.wave_generative_active
                        || rg.as_ref().map(|r| r.session_id.as_str()) != Some(sid.as_str())
                    {
                        return;
                    }
                    let carried_pending = rg
                        .as_mut()
                        .map(|r| std::mem::take(&mut r.pending_feedbacks))
                        .unwrap_or_default();
                    *rg = Some(RotorState {
                        session_id: new_sid.clone(),
                        batch_id: new_bid,
                        seeds: seeds.clone(),
                        pending_feedbacks: carried_pending,
                        history_feedbacks: hist,
                    });
                    let keep_len = (st.queue_index + 1).min(st.queue.len());
                    st.truncate_queue(keep_len);
                    for tr in fresh {
                        st.push_queue_track(tr);
                    }
                    st.queue_revision = st.queue_revision.wrapping_add(1);
                    st.wave_session_id = Some(new_sid);
                    st.wave_feedback_count = hist_len;
                    st.wave_incognito = incog;
                    st.wave_ai_reduced = ai_red;
                    st.wave_allow_explicit = st.settings.wave_allow_explicit;
                    st.wave_child_safe = st.settings.wave_child_safe;
                    st.wave_mood_level = st.settings.wave_mood_level;
                    st.wave_energy_level = st.settings.wave_energy_level;
                }
                self.publish_connect_queue_manifest();
                self.clear_preload_sync();
                self.broadcast_jam_state_if_host();
                self.maybe_preload_next().await;
                self.emit(CoreNotification::Toast(format!(
                    "Разогретая сессия «{title}» клонирована — очередь обновлена!"
                )));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка клонирования: {e}")));
            }
        }
    }

    /// Snapshot live Rotor session ID + accumulated feedbacks so saving a preset remembers
    /// the exact warmed-up taste state.
    pub fn snapshot_active_wave_for_preset(
        &self,
    ) -> (Option<String>, Vec<RotorFeedbackPayload>, bool, bool) {
        let (incog, ai_red) = {
            let st = self.state.read();
            (st.settings.wave_incognito, st.settings.wave_ai_reduced)
        };
        if let Some(ref r) = *self.rotor.read() {
            (
                Some(r.session_id.clone()),
                r.history_feedbacks.clone(),
                incog,
                ai_red,
            )
        } else {
            (None, Vec::new(), incog, ai_red)
        }
    }

    /// Non-blocking background refill trigger when `<= 3` tracks remain in the active Wave queue.
    pub(super) fn maybe_refill_rotor_bg(self: &Arc<Self>) {
        let should_refill = {
            let st = self.state.read();
            let remaining = st.queue[(st.queue_index + 1).min(st.queue.len())..]
                .iter()
                .filter(|t| !Self::is_track_blocked_in_state(&st, t))
                .count();
            st.wave_active && !st.wave_generative_active && remaining <= 3
        };
        if !should_refill {
            return;
        }
        let Ok(guard) = self.rotor_refill_lock.clone().try_lock_owned() else {
            return;
        };
        let me = self.clone();
        self.rt_handle.spawn(async move {
            let _guard = guard;
            let _ = me.refill_rotor_locked(false).await;
        });
    }

    /// Awaited refill/recovery path used by `advance_track` when the user reaches the end of Wave queue.
    pub(super) async fn ensure_rotor_refilled_for_advance(self: &Arc<Self>) -> bool {
        let lock = self.rotor_refill_lock.clone();
        match tokio::time::timeout(Duration::from_secs(12), async move {
            let _guard = lock.lock().await;
            self.refill_rotor_locked(true).await
        })
        .await
        {
            Ok(ok) => ok,
            Err(_) => {
                tracing::warn!("Rotor refill/recovery timed out after 12s");
                crate::diagnostics::record_diag_event("wave_refill_timeout", "12s");
                false
            }
        }
    }

    async fn refill_rotor_locked(self: &Arc<Self>, force: bool) -> bool {
        let mode_gen = self
            .provider_mode_gen
            .load(std::sync::atomic::Ordering::Acquire);
        let (
            seeds,
            raw_wave_seeds,
            snapshot_wave_title,
            snapshot_wave_sid,
            cur_track_id,
            tail_track_obj,
            queue_yt_vids,
            liked_yt_vids,
            ai_red,
            incog,
            allow_explicit,
            child_safe,
            chrono_queue_ids,
            existing_queue_ids,
            recent_history_ids,
            dedup_context_tracks,
            yt_enabled,
            yt_percent,
        ) = {
            let st = self.state.read();
            if !st.wave_active || st.wave_generative_active {
                return false;
            }
            let remaining = st.queue[(st.queue_index + 1).min(st.queue.len())..]
                .iter()
                .filter(|t| !Self::is_track_blocked_in_state(&st, t))
                .count();
            if force {
                if remaining > 0 {
                    return true;
                }
            } else if remaining > 3 {
                return false;
            }
            let raw_seeds = st.wave_seeds.clone();
            let seeds = if raw_seeds.is_empty() {
                vec!["user:onyourwave".to_string()]
            } else {
                raw_seeds.clone()
            };
            let cur_id = st
                .current_track
                .as_ref()
                .filter(|t| !t.id.starts_with("generative:") && !t.is_youtube())
                .map(|t| t.id.clone());
            // Anchor YT pagination on the LAST track in `st.queue`, NOT `st.current_track`!
            let tail_obj = st
                .queue
                .last()
                .cloned()
                .or_else(|| st.current_track.clone());
            let q_yt_vids: Vec<String> = st
                .queue
                .iter()
                .filter_map(|t| t.youtube_video_id().map(str::to_string))
                .collect();
            let liked_yt_vids: Vec<String> = st
                .liked_tracks
                .iter()
                .filter_map(|t| t.youtube_video_id().map(str::to_string))
                .take(24)
                .collect();
            let chrono_ids = collect_recent_wave_queue_ids(&st.queue, &st.history_tracks, 20);
            let existing_ids: HashSet<String> = st.queue.iter().map(|t| t.id.clone()).collect();
            let history_ids: HashSet<String> = st
                .history_tracks
                .iter()
                .take(30)
                .map(|t| t.id.clone())
                .collect();
            let mut dedup_ctx: Vec<Track> = st.queue.clone();
            dedup_ctx.extend(st.history_tracks.iter().take(30).cloned());
            let mode = st.settings.effective_provider_mode();
            let yt_on = mode.uses_youtube() && st.settings.yt_music.enabled;
            let yt_pct = if mode.is_youtube_only() {
                100
            } else if !yt_on {
                0
            } else {
                st.settings.yt_music.super_wave_yt_percent.min(100)
            };
            (
                seeds,
                raw_seeds,
                st.wave_title.clone(),
                st.wave_session_id.clone(),
                cur_id,
                tail_obj,
                q_yt_vids,
                liked_yt_vids,
                st.wave_ai_reduced,
                st.wave_incognito,
                st.wave_allow_explicit,
                st.wave_child_safe,
                chrono_ids,
                existing_ids,
                history_ids,
                dedup_ctx,
                yt_on,
                yt_pct,
            )
        };

        let block_filter = self.snapshot_wave_block_filter();
        let is_blocked = |tr: &Track| -> bool {
            block_filter.is_blocked(tr) || ((!allow_explicit || child_safe) && tr.is_explicit())
        };
        let wave_still_matches = |st: &crate::PlayerUiState, expected_sid: Option<&str>| -> bool {
            self.provider_mode_gen
                .load(std::sync::atomic::Ordering::Acquire)
                == mode_gen
                && st.wave_active
                && !st.wave_generative_active
                && st.wave_seeds == raw_wave_seeds
                && st.wave_title == snapshot_wave_title
                && st.wave_session_id.as_deref() == expected_sid
        };

        let cli_opt = self.client();
        let yt_entity_wave = yt_enabled && has_yt_entity_seed(&seeds) && self.rotor.read().is_none();
        if cli_opt.is_none() || (yt_enabled && yt_percent == 100) || yt_entity_wave {
            if !yt_enabled || (yt_percent == 0 && !yt_entity_wave) {
                return false;
            }
            let fresh = self
                .fetch_yt_wave_refill_tracks(
                    tail_track_obj.as_ref(),
                    &queue_yt_vids,
                    &liked_yt_vids,
                    &seeds,
                    &dedup_context_tracks,
                    allow_explicit,
                    child_safe,
                    &is_blocked,
                )
                .await;
            if fresh.is_empty() {
                return false;
            }
            let added_count = fresh.len();
            {
                let mut st = self.state.write();
                let rg = self.rotor.read();
                if !wave_still_matches(&st, snapshot_wave_sid.as_deref())
                    || rg.as_ref().map(|r| r.session_id.as_str()) != snapshot_wave_sid.as_deref()
                {
                    return false;
                }
                for tr in fresh {
                    st.push_queue_track(tr);
                }
                st.queue_revision = st.queue_revision.wrapping_add(1);
            }
            crate::diagnostics::record_diag_event(
                "yt_wave_refill_ok",
                format!("added={added_count} pct={yt_percent}"),
            );
            self.publish_connect_queue_manifest();
            self.broadcast_jam_state_if_host();
            self.maybe_preload_next().await;
            return true;
        }
        let Some(cli) = cli_opt else {
            return false;
        };

        let rotor_snap = {
            let mut rg = self.rotor.write();
            rg.as_mut().map(|r| {
                let pending = std::mem::take(&mut r.pending_feedbacks);
                (r.session_id.clone(), pending, r.history_feedbacks.clone())
            })
        };

        let mut pending_to_restore: Vec<RotorFeedbackPayload> = Vec::new();
        let mut prior_session: Option<RotorPriorSession> = None;

        // 1. Primary path: refill existing Rotor session with chronological `queue` IDs.
        if let Some((sid, pending_fbs, history_fbs)) = rotor_snap {
            match cli
                .rotor_session_tracks_full(&sid, &chrono_queue_ids, &pending_fbs, ai_red)
                .await
            {
                Ok(resp) => {
                    // Abort if user switched away from Wave or started a new session mid-request.
                    let still_same_session = {
                        let st = self.state.read();
                        let rg = self.rotor.read();
                        wave_still_matches(&st, Some(sid.as_str()))
                            && rg.as_ref().is_some_and(|r| r.session_id == sid)
                    };
                    if !still_same_session {
                        return false;
                    }
                    let incoming_len = resp.sequence.len();
                    let params_seq = resp.sequence.clone();
                    let fresh = filter_fresh_wave_tracks(
                        resp.sequence.into_iter().map(|s| s.track).collect(),
                        &existing_queue_ids,
                        &recent_history_ids,
                        is_blocked,
                    );
                    if !fresh.is_empty() {
                        self.ingest_rotor_track_params(&params_seq);
                        let blended = if yt_enabled && yt_percent > 0 {
                            let yt_tracks = self
                                .fetch_yt_wave_refill_tracks(
                                    tail_track_obj.as_ref(),
                                    &queue_yt_vids,
                                    &liked_yt_vids,
                                    &seeds,
                                    &dedup_context_tracks,
                                    allow_explicit,
                                    child_safe,
                                    &is_blocked,
                                )
                                .await;
                            blend_hybrid_wave_tracks(
                                fresh,
                                yt_tracks,
                                yt_percent,
                                &dedup_context_tracks,
                                allow_explicit,
                                child_safe,
                                is_blocked,
                            )
                        } else {
                            fresh
                        };
                        let added_count = blended.len();
                        {
                            let mut st = self.state.write();
                            let mut rg = self.rotor.write();
                            if !wave_still_matches(&st, Some(sid.as_str()))
                                || rg.as_ref().map(|r| r.session_id.as_str()) != Some(sid.as_str())
                            {
                                return false;
                            }
                            for tr in blended {
                                st.push_queue_track(tr);
                            }
                            st.queue_revision = st.queue_revision.wrapping_add(1);
                            if let Some(ref mut r) = *rg
                                && let Some(bid) = resp.batch_id
                            {
                                r.batch_id = Some(bid);
                            }
                        }
                        self.publish_connect_queue_manifest();
                        crate::diagnostics::record_diag_event(
                            "wave_refill_ok",
                            format!(
                                "sid={} in={} added={} queue_sent={}",
                                sid.chars().take(8).collect::<String>(),
                                incoming_len,
                                added_count,
                                chrono_queue_ids.len()
                            ),
                        );
                        self.broadcast_jam_state_if_host();
                        self.maybe_preload_next().await;
                        return true;
                    }
                    tracing::warn!(
                        "Rotor refill returned {incoming_len} tracks but 0 fresh non-duplicate tracks — recovering session"
                    );
                    crate::diagnostics::record_diag_event(
                        "wave_refill_empty",
                        format!(
                            "sid={} in={incoming_len} added=0",
                            sid.chars().take(8).collect::<String>()
                        ),
                    );
                }
                Err(e) => {
                    tracing::warn!("Rotor refill error ({sid}): {e:#} — recovering session");
                    crate::diagnostics::record_diag_event(
                        "wave_refill_err",
                        format!(
                            "sid={} err={e}",
                            sid.chars().take(8).collect::<String>()
                        ),
                    );
                    pending_to_restore = pending_fbs;
                }
            }
            prior_session = Some(RotorPriorSession {
                session_id: sid,
                seeds: seeds.clone(),
                feedbacks: history_fbs,
            });
        }

        // 1b. Secondary path: clone expired/exhausted Rotor session preserving accumulated feedbacks.
        if let Some(ref prior) = prior_session
            && let Ok(resp) = cli
                .rotor_session_clone(
                    &prior.session_id,
                    &chrono_queue_ids,
                    &prior.feedbacks,
                    incog,
                    allow_explicit,
                    ai_red,
                )
                .await
        {
            let still_compatible = {
                let st = self.state.read();
                let rg = self.rotor.read();
                wave_still_matches(&st, Some(prior.session_id.as_str()))
                    && rg.as_ref().map(|r| r.session_id.as_str()) == Some(prior.session_id.as_str())
            };
            if still_compatible {
                let params_seq = resp.sequence.clone();
                let fresh = filter_recovered_wave_tracks(
                    resp.sequence.into_iter().map(|s| s.track).collect(),
                    &existing_queue_ids,
                    &recent_history_ids,
                    cur_track_id.as_deref(),
                    is_blocked,
                );
                if !fresh.is_empty() {
                    self.ingest_rotor_track_params(&params_seq);
                    let blended = if yt_enabled && yt_percent > 0 {
                        let yt_tracks = self
                            .fetch_yt_wave_refill_tracks(
                                tail_track_obj.as_ref(),
                                &queue_yt_vids,
                                &liked_yt_vids,
                                &seeds,
                                &dedup_context_tracks,
                                allow_explicit,
                                child_safe,
                                &is_blocked,
                            )
                            .await;
                        blend_hybrid_wave_tracks(
                            fresh,
                            yt_tracks,
                            yt_percent,
                            &dedup_context_tracks,
                            allow_explicit,
                            child_safe,
                            is_blocked,
                        )
                    } else {
                        fresh
                    };
                    let new_sid = resp.radio_session_id.clone();
                    let new_bid = resp.batch_id.clone();
                    let added_count = blended.len();
                    let hist_len = prior.feedbacks.len();
                    {
                        let mut st = self.state.write();
                        let mut rg = self.rotor.write();
                        if !wave_still_matches(&st, Some(prior.session_id.as_str()))
                            || rg.as_ref().map(|r| r.session_id.as_str())
                                != Some(prior.session_id.as_str())
                        {
                            return false;
                        }
                        let mut merged_pending = pending_to_restore;
                        if let Some(ref mut r) = *rg {
                            merged_pending.append(&mut r.pending_feedbacks);
                        }
                        if merged_pending.len() > 25 {
                            let drop_n = merged_pending.len() - 25;
                            merged_pending.drain(0..drop_n);
                        }
                        *rg = Some(RotorState {
                            session_id: new_sid.clone(),
                            batch_id: new_bid,
                            seeds: seeds.clone(),
                            pending_feedbacks: merged_pending,
                            history_feedbacks: prior.feedbacks.clone(),
                        });
                        for tr in blended {
                            st.push_queue_track(tr);
                        }
                        st.queue_revision = st.queue_revision.wrapping_add(1);
                        st.wave_session_id = Some(new_sid.clone());
                        st.wave_feedback_count = hist_len;
                    }
                    crate::diagnostics::record_diag_event(
                        "wave_clone_refill_ok",
                        format!(
                            "new_sid={} added={added_count}",
                            new_sid.chars().take(8).collect::<String>()
                        ),
                    );
                    self.publish_connect_queue_manifest();
                    self.broadcast_jam_state_if_host();
                    self.maybe_preload_next().await;
                    return true;
                }
            }
        }

        // 2. Recovery path: start a fresh Rotor session anchored on `current_track` + chronological `queue`.
        let expected_old_sid = prior_session.as_ref().map(|p| p.session_id.clone());
        let prior_feedbacks = prior_session
            .as_ref()
            .map(|p| p.feedbacks.clone())
            .unwrap_or_default();
        let opts = RotorSessionNewOptions {
            seeds: seeds.clone(),
            incognito: incog,
            allow_explicit,
            child: child_safe,
            ai_content_reduced: ai_red,
            track_to_start_from: cur_track_id.clone(),
            queue: chrono_queue_ids.clone(),
            sessions: prior_session.into_iter().collect(),
        };
        match cli.rotor_session_new_full(&opts).await {
            Ok(resp) => {
                let still_compatible = {
                    let st = self.state.read();
                    let rg = self.rotor.read();
                    wave_still_matches(&st, expected_old_sid.as_deref())
                        && rg.as_ref().map(|r| r.session_id.as_str()) == expected_old_sid.as_deref()
                };
                if !still_compatible {
                    return false;
                }
                let params_seq = resp.sequence.clone();
                let incoming_len = resp.sequence.len();
                let fresh = filter_recovered_wave_tracks(
                    resp.sequence.into_iter().map(|s| s.track).collect(),
                    &existing_queue_ids,
                    &recent_history_ids,
                    cur_track_id.as_deref(),
                    is_blocked,
                );
                if fresh.is_empty() {
                    crate::diagnostics::record_diag_event(
                        "wave_recover_empty",
                        format!("in={incoming_len} added=0"),
                    );
                    if !pending_to_restore.is_empty()
                        && let Some(ref mut r) = *self.rotor.write()
                        && Some(&r.session_id) == expected_old_sid.as_ref()
                    {
                        let mut combined = pending_to_restore;
                        combined.append(&mut r.pending_feedbacks);
                        if combined.len() > 25 {
                            let drop_n = combined.len() - 25;
                            combined.drain(0..drop_n);
                        }
                        r.pending_feedbacks = combined;
                    }
                    return false;
                }

                self.ingest_rotor_track_params(&params_seq);
                let blended = if yt_enabled && yt_percent > 0 {
                    let yt_tracks = self
                        .fetch_yt_wave_refill_tracks(
                            tail_track_obj.as_ref(),
                            &queue_yt_vids,
                            &liked_yt_vids,
                            &seeds,
                            &dedup_context_tracks,
                            allow_explicit,
                            child_safe,
                            &is_blocked,
                        )
                        .await;
                    blend_hybrid_wave_tracks(
                        fresh,
                        yt_tracks,
                        yt_percent,
                        &dedup_context_tracks,
                        allow_explicit,
                        child_safe,
                        is_blocked,
                    )
                } else {
                    fresh
                };
                let new_sid = resp.radio_session_id.clone();
                let new_bid = resp.batch_id.clone();
                let added_count = blended.len();
                let mut hist = prior_feedbacks;
                if hist.len() > 38 {
                    let drain = hist.len() - 38;
                    hist.drain(0..drain);
                }
                let started_ev = RotorFeedbackPayload {
                    event: RotorFeedbackEvent {
                        event_type: "radioStarted".into(),
                        timestamp: Utc::now().to_rfc3339(),
                        track_id: cur_track_id,
                        total_played_seconds: None,
                    },
                    batch_id: new_bid.clone(),
                };
                hist.push(started_ev.clone());
                let hist_len = hist.len();
                {
                    let mut st = self.state.write();
                    let mut rg = self.rotor.write();
                    if !wave_still_matches(&st, expected_old_sid.as_deref())
                        || rg.as_ref().map(|r| r.session_id.as_str()) != expected_old_sid.as_deref()
                    {
                        return false;
                    }
                    let mut merged_pending = pending_to_restore;
                    if let Some(ref mut r) = *rg {
                        merged_pending.append(&mut r.pending_feedbacks);
                    }
                    if merged_pending.len() > 25 {
                        let drop_n = merged_pending.len() - 25;
                        merged_pending.drain(0..drop_n);
                    }
                    *rg = Some(RotorState {
                        session_id: new_sid.clone(),
                        batch_id: new_bid,
                        seeds,
                        pending_feedbacks: merged_pending,
                        history_feedbacks: hist,
                    });
                    for tr in blended {
                        st.push_queue_track(tr);
                    }
                    st.queue_revision = st.queue_revision.wrapping_add(1);
                    st.wave_session_id = Some(new_sid.clone());
                    st.wave_feedback_count = hist_len;
                }
                self.publish_connect_queue_manifest();
                if !incog {
                    let cli_fb = cli.clone();
                    let sid_fb = new_sid.clone();
                    self.rt_handle.spawn(async move {
                        let _ = cli_fb
                            .rotor_session_feedbacks_batch(&sid_fb, std::slice::from_ref(&started_ev))
                            .await;
                    });
                }
                crate::diagnostics::record_diag_event(
                    "wave_recover_ok",
                    format!(
                        "new_sid={} in={} added={} queue_sent={}",
                        new_sid.chars().take(8).collect::<String>(),
                        incoming_len,
                        added_count,
                        chrono_queue_ids.len()
                    ),
                );
                self.broadcast_jam_state_if_host();
                self.maybe_preload_next().await;
                true
            }
            Err(e) => {
                tracing::warn!("Rotor session recovery failed: {e:#}");
                crate::diagnostics::record_diag_event("wave_recover_err", format!("err={e}"));
                if !pending_to_restore.is_empty()
                    && let Some(ref mut r) = *self.rotor.write()
                    && Some(&r.session_id) == expected_old_sid.as_ref()
                {
                    let mut combined = pending_to_restore;
                    combined.append(&mut r.pending_feedbacks);
                    if combined.len() > 25 {
                        let drop_n = combined.len() - 25;
                        combined.drain(0..drop_n);
                    }
                    r.pending_feedbacks = combined;
                }
                false
            }
        }
    }

    pub(super) fn send_rotor_feedback(
        &self,
        event_type: &str,
        track_id: &str,
        played_secs: Option<f64>,
    ) {
        if track_id.starts_with("generative:")
            || track_id.starts_with(noctune_api::YT_ID_PREFIX)
        {
            return;
        }
        {
            let st = self.state.read();
            if st.wave_incognito || st.settings.wave_incognito {
                return;
            }
        }
        let Some(cli) = self.client() else { return };
        let (sid, payload, hist_len) = {
            let mut rg = self.rotor.write();
            let Some(ref mut r) = *rg else { return };
            let payload = RotorFeedbackPayload {
                event: RotorFeedbackEvent {
                    event_type: event_type.to_string(),
                    timestamp: Utc::now().to_rfc3339(),
                    track_id: Some(track_id.to_string()),
                    total_played_seconds: played_secs,
                },
                batch_id: r.batch_id.clone(),
            };
            r.history_feedbacks.push(payload.clone());
            if r.history_feedbacks.len() > 40 {
                let drop_n = r.history_feedbacks.len() - 40;
                r.history_feedbacks.drain(0..drop_n);
            }
            (r.session_id.clone(), payload, r.history_feedbacks.len())
        };
        self.state.write().wave_feedback_count = hist_len;
        let rotor_ref = self.rotor.clone();
        self.rt_handle.spawn(async move {
            if let Err(e) = cli
                .rotor_session_feedbacks_batch(&sid, std::slice::from_ref(&payload))
                .await
            {
                tracing::debug!("Rotor feedback failed (queued for retry): {e:#}");
                if let Some(ref mut r) = *rotor_ref.write()
                    && r.session_id == sid
                {
                    r.pending_feedbacks.push(payload);
                    if r.pending_feedbacks.len() > 25 {
                        let drop_n = r.pending_feedbacks.len() - 25;
                        r.pending_feedbacks.drain(0..drop_n);
                    }
                }
            }
        });
    }

    /// Load native YouTube Music Wave Hub: official `FEmusic_moods_and_genres` (Moods & Genres)
    /// and personalized Mixes / Radio playlists from `FEmusic_home`.
    pub async fn load_yt_wave_hub(self: &Arc<Self>) {
        if !self.is_youtube_enabled() {
            return;
        }
        let (mg_res, home_res) = tokio::join!(
            tokio::time::timeout(
                Duration::from_secs(10),
                self.yt.client().get_moods_and_genres(),
            ),
            tokio::time::timeout(
                Duration::from_secs(10),
                self.yt.client().get_home_shelves(),
            ),
        );
        let sections = mg_res.ok().and_then(Result::ok).unwrap_or_default();
        let shelves = home_res.ok().and_then(Result::ok).unwrap_or_default();
        let mixes = extract_yt_wave_mixes(&shelves);
        if !mixes.is_empty() {
            let mut map = self.yt_discovered_playlists.write();
            for pl in &mixes {
                map.insert(pl.kind, pl.clone());
            }
        }
        for pl in &mixes {
            if let Some(url) = pl.cover_url(300) {
                self.request_cover(url);
            }
        }
        self.emit(CoreNotification::YtWaveHubLoaded { sections, mixes });
    }

    /// Drill into a specific YouTube Music Mood or Genre category (`FEmusic_moods_and_genres_category`)
    /// to display its real curated playlists, mixes, tracks, and albums.
    pub async fn load_yt_mood_genre_category(
        self: &Arc<Self>,
        title: String,
        browse_id: String,
        params: String,
    ) {
        if !self.is_youtube_enabled() {
            return;
        }
        match tokio::time::timeout(
            Duration::from_secs(10),
            self.yt
                .client()
                .get_mood_genre_category(&browse_id, &params),
        )
        .await
        {
            Ok(Ok(shelves)) => {
                let mut discovered_pls = Vec::new();
                for shelf in &shelves {
                    for item in shelf.items.iter().take(24) {
                        match item {
                            noctune_ytmusic::YtHomeItem::Playlist(pl) => {
                                discovered_pls.push(crate::ytmusic::yt_playlist_to_model(pl));
                                if let Some(ref c) = pl.cover_url {
                                    self.request_cover(c.clone());
                                }
                            }
                            noctune_ytmusic::YtHomeItem::Track(t) => {
                                if let Some(ref c) = t.cover_url {
                                    self.request_cover(c.clone());
                                }
                            }
                            noctune_ytmusic::YtHomeItem::Album(a) => {
                                if let Some(ref c) = a.cover_url {
                                    self.request_cover(c.clone());
                                }
                            }
                            noctune_ytmusic::YtHomeItem::Artist(ar) => {
                                if let Some(ref c) = ar.cover_url {
                                    self.request_cover(c.clone());
                                }
                            }
                        }
                    }
                }
                if !discovered_pls.is_empty() {
                    let mut map = self.yt_discovered_playlists.write();
                    for pl in discovered_pls {
                        map.insert(pl.kind, pl);
                    }
                }
                self.emit(CoreNotification::YtMoodGenreCategoryLoaded {
                    title,
                    browse_id,
                    params,
                    shelves,
                });
            }
            Ok(Err(e)) => {
                self.emit(CoreNotification::YtMoodGenreCategoryFailed {
                    title,
                    error: e.to_string(),
                });
            }
            Err(_) => {
                self.emit(CoreNotification::YtMoodGenreCategoryFailed {
                    title,
                    error: "Превышено время ожидания YouTube Music".to_string(),
                });
            }
        }
    }

    /// Launch a YouTube Music Mix / Radio playlist directly as an endless YouTube Wave.
    pub async fn start_yt_playlist_radio(self: &Arc<Self>, playlist_id: String, title: String) {
        self.record_user_action();
        let clean_pid = playlist_id
            .trim()
            .strip_prefix("VL")
            .unwrap_or(playlist_id.trim())
            .to_string();
        if clean_pid.is_empty() {
            return;
        }
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::StartWave {
                seeds: vec![format!("yt_playlist:{clean_pid}")],
                title,
                session_id: None,
                continue_from_current: false,
                uncensor: Some(self.build_connect_uncensor_policy()),
            });
            return;
        }
        self.start_yt_playlist_radio_local(clean_pid, title).await;
    }

    async fn start_yt_playlist_radio_local(self: &Arc<Self>, playlist_id: String, title: String) {
        let clean_pid = playlist_id
            .trim()
            .strip_prefix("VL")
            .unwrap_or(playlist_id.trim())
            .to_string();
        if clean_pid.is_empty() {
            return;
        }
        if !self.is_youtube_enabled() {
            self.emit(CoreNotification::Toast(
                "YouTube Music отключён в настройках".into(),
            ));
            return;
        }
        let (incog, ai_red, allow_exp, child_safe) = {
            let st = self.state.read();
            (
                st.settings.wave_incognito,
                st.settings.wave_ai_reduced,
                st.settings.wave_allow_explicit,
                st.settings.wave_child_safe,
            )
        };
        let block_filter = self.snapshot_wave_block_filter();

        let mut raw_tracks = Vec::new();
        let mut next_cont = None;
        if let Ok(Ok(pl)) = tokio::time::timeout(
            Duration::from_secs(10),
            self.yt.client().get_playlist(&clean_pid),
        )
        .await
            && !pl.tracks.is_empty()
        {
            raw_tracks = pl.tracks;
        }
        if raw_tracks.is_empty()
            && let Ok(Ok((radio_tracks, cont))) = tokio::time::timeout(
                Duration::from_secs(10),
                self.yt
                    .client()
                    .get_next_radio_page(None, Some(&clean_pid), None, None),
            )
            .await
        {
            raw_tracks = radio_tracks;
            next_cont = cont;
        }
        let models: Vec<Track> = raw_tracks
            .iter()
            .map(crate::ytmusic::yt_track_to_model)
            .collect();
        if !models.is_empty() {
            let _ = self.cache.upsert_tracks(&models);
        }
        let mut next_yt_ws = crate::YtWaveSessionState {
            continuation: next_cont,
            used_seeds: HashSet::new(),
            seed_query: Some(title.clone()),
        };
        if let Some(first) = raw_tracks.first() {
            next_yt_ws.used_seeds.insert(first.video_id.clone());
        }
        let filtered = blend_hybrid_wave_tracks(
            Vec::new(),
            models,
            100,
            &[],
            allow_exp,
            child_safe,
            |t| block_filter.is_blocked(t),
        );
        self.activate_yt_only_wave_with_state(
            filtered,
            vec![format!("yt_playlist:{clean_pid}")],
            title,
            incog,
            ai_red,
            Some(next_yt_ws),
        )
        .await;
    }

    /// Launch an endless YouTube Wave seeded from a native YouTube Mood/Genre category
    /// (`FEmusic_moods_and_genres_category` -> first curated playlist/tracks + radio continuation).
    pub async fn start_yt_mood_genre_wave(
        self: &Arc<Self>,
        title: String,
        browse_id: String,
        params: String,
    ) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.send_remote_cmd(RemotePlaybackCmd::StartWave {
                seeds: vec![format!("yt_mood_genre:{browse_id}|{params}")],
                title,
                session_id: None,
                continue_from_current: false,
                uncensor: Some(self.build_connect_uncensor_policy()),
            });
            return;
        }
        self.start_yt_mood_genre_wave_local(title, browse_id, params)
            .await;
    }

    async fn start_yt_mood_genre_wave_local(
        self: &Arc<Self>,
        title: String,
        browse_id: String,
        params: String,
    ) {
        if !self.is_youtube_enabled() {
            self.emit(CoreNotification::Toast(
                "YouTube Music отключён в настройках".into(),
            ));
            return;
        }
        let (incog, ai_red, allow_exp, child_safe) = {
            let st = self.state.read();
            (
                st.settings.wave_incognito,
                st.settings.wave_ai_reduced,
                st.settings.wave_allow_explicit,
                st.settings.wave_child_safe,
            )
        };
        let block_filter = self.snapshot_wave_block_filter();

        let mut models: Vec<Track> = Vec::new();
        let mut next_cont = None;

        if let Ok(Ok(shelves)) = tokio::time::timeout(
            Duration::from_secs(10),
            self.yt
                .client()
                .get_mood_genre_category(&browse_id, &params),
        )
        .await
        {
            // Collect direct tracks if the category includes a Tracks shelf
            for shelf in &shelves {
                for item in &shelf.items {
                    if let noctune_ytmusic::YtHomeItem::Track(t) = item {
                        models.push(crate::ytmusic::yt_track_to_model(t));
                    }
                }
            }
            // Also pull tracks from the top curated playlist in this mood/genre
            let first_pid = shelves.iter().find_map(|shelf| {
                shelf.items.iter().find_map(|item| match item {
                    noctune_ytmusic::YtHomeItem::Playlist(pl)
                        if !pl.playlist_id.trim().is_empty() =>
                    {
                        Some(pl.playlist_id.clone())
                    }
                    _ => None,
                })
            });
            if let Some(pid) = first_pid {
                if let Ok(Ok(pl)) = tokio::time::timeout(
                    Duration::from_secs(10),
                    self.yt.client().get_playlist(&pid),
                )
                .await
                    && !pl.tracks.is_empty()
                {
                    let pl_models: Vec<Track> = pl
                        .tracks
                        .iter()
                        .map(crate::ytmusic::yt_track_to_model)
                        .collect();
                    if models.is_empty() {
                        models = pl_models;
                    } else {
                        models.extend(pl_models);
                    }
                } else if models.is_empty()
                    && let Ok(Ok((radio, cont))) = tokio::time::timeout(
                        Duration::from_secs(10),
                        self.yt
                            .client()
                            .get_next_radio_page(None, Some(&pid), None, None),
                    )
                    .await
                {
                    models = radio
                        .iter()
                        .map(crate::ytmusic::yt_track_to_model)
                        .collect();
                    next_cont = cont;
                }
            }
        }

        // Resilient fallback: if category returned no directly playable tracks, seed radio by title
        if models.is_empty()
            && !title.trim().is_empty()
            && let Ok(Ok(res)) = tokio::time::timeout(
                Duration::from_secs(8),
                self.yt.client().search(&title, YtSearchFilter::Songs),
            )
            .await
            && let Some(first) = res.tracks.first().or_else(|| res.videos.first())
            && let Ok(Ok((radio, cont))) = tokio::time::timeout(
                Duration::from_secs(10),
                self.yt
                    .client()
                    .get_next_radio_page(Some(&first.video_id), None, None, None),
            )
            .await
        {
            models = radio
                .iter()
                .map(crate::ytmusic::yt_track_to_model)
                .collect();
            next_cont = cont;
        }

        if !models.is_empty() {
            let _ = self.cache.upsert_tracks(&models);
        }
        let mut next_yt_ws = crate::YtWaveSessionState {
            continuation: next_cont,
            used_seeds: HashSet::new(),
            seed_query: Some(title.clone()),
        };
        if let Some(vid) = models.first().and_then(Track::youtube_video_id) {
            next_yt_ws.used_seeds.insert(vid.to_string());
        }
        let filtered = blend_hybrid_wave_tracks(
            Vec::new(),
            models,
            100,
            &[],
            allow_exp,
            child_safe,
            |t| block_filter.is_blocked(t),
        );
        let seed_tag = format!("yt_mood_genre:{browse_id}|{params}");
        self.activate_yt_only_wave_with_state(
            filtered,
            vec![seed_tag],
            title,
            incog,
            ai_red,
            Some(next_yt_ws),
        )
        .await;
    }

    /// Load all 700 official Rotor stations, personal dashboard, cross-device last wave,
    /// current 2D Mood/Energy (1..4) levels for `user:onyourwave`, and "My Wave for Two" rooms.
    pub async fn load_rotor_catalog(self: &Arc<Self>) {
        let Some(cli) = self.client() else {
            if self.is_youtube_enabled() {
                let (mood_lvl, energy_lvl) = {
                    let st = self.state.read();
                    (st.settings.wave_mood_level, st.settings.wave_energy_level)
                };
                let live_sections = tokio::time::timeout(
                    Duration::from_secs(8),
                    self.yt.client().get_moods_and_genres(),
                )
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default();
                let stations = if !live_sections.is_empty() {
                    yt_moods_to_rotor_stations(&live_sections)
                } else {
                    build_yt_wave_stations()
                };
                let dashboard = stations.iter().take(6).cloned().collect();
                self.emit(CoreNotification::RotorCatalogLoaded {
                    stations,
                    dashboard,
                    last_wave: None,
                    mood_level: mood_lvl,
                    energy_level: energy_lvl,
                });
            }
            return;
        };
        let (stations_res, dash_res, last_res, info_res, mv_res) = tokio::join!(
            cli.rotor_stations_list(),
            cli.rotor_stations_dashboard(),
            cli.rotor_wave_last(),
            cli.rotor_station_info("user:onyourwave"),
            cli.get_multivibe_rooms(),
        );
        let stations = stations_res.unwrap_or_default();
        let dashboard = dash_res.map(|d| d.stations).unwrap_or_default();
        let last_wave = last_res.ok().flatten();
        let mv_rooms = mv_res.ok();
        let (mood_lvl, energy_lvl) = {
            let mut st = self.state.write();
            if let Ok(Some(info)) = info_res
                && let Some(ref s2) = info.settings2
                && let Some(ref me) = s2.mood_energy
            {
                let (cur_primary, _) = mood_energy_grid_to_seeds(
                    st.settings.wave_mood_level,
                    st.settings.wave_energy_level,
                );
                if cur_primary != me.as_str() {
                    let (m, e) = mood_energy_to_grid(me);
                    st.settings.wave_mood_level = m;
                    st.settings.wave_energy_level = e;
                }
            }
            if let Some(ref rooms) = mv_rooms {
                st.multivibe_rooms = rooms.clone();
            }
            (st.settings.wave_mood_level, st.settings.wave_energy_level)
        };
        if let Some(rooms) = mv_rooms {
            self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
        }
        self.emit(CoreNotification::RotorCatalogLoaded {
            stations,
            dashboard,
            last_wave,
            mood_level: mood_lvl,
            energy_level: energy_lvl,
        });
    }

    /// Apply 2D Mood (1..4) × Energy (1..4) setting on `user:onyourwave` via `POST .../settings2`
    /// and seamlessly steer the active Rotor wave queue without interrupting the playing track.
    pub async fn set_wave_mood_energy_grid(self: &Arc<Self>, mood: u8, energy: u8) {
        let m = mood.clamp(1, 4);
        let e = energy.clamp(1, 4);
        let (primary, mood_seeds) = mood_energy_grid_to_seeds(m, e);
        let label = mood_energy_label(m, e);

        let has_rotor = self.rotor.read().is_some();
        let (settings_to_save, diversity, language, active_wave_ctx) = {
            let mut st = self.state.write();
            st.settings.wave_mood_level = m;
            st.settings.wave_energy_level = e;
            st.wave_mood_level = m;
            st.wave_energy_level = e;
            let settings_snap = st.settings.clone();
            let raw_div = st
                .wave_seeds
                .iter()
                .find_map(|s| {
                    s.strip_prefix("settingDiversity:")
                        .or_else(|| s.strip_prefix("diversity:"))
                })
                .unwrap_or("default");
            let div = if raw_div == "diverse" {
                "discover".to_string()
            } else {
                raw_div.to_string()
            };
            let lang = st
                .wave_seeds
                .iter()
                .find_map(|s| {
                    s.strip_prefix("settingLanguage:")
                        .or_else(|| s.strip_prefix("language:"))
                })
                .unwrap_or("any")
                .to_string();
            let is_multivibe = st.wave_seeds.iter().any(|s| s.starts_with("multivibe:"));
            let ctx = if st.wave_active && !st.wave_generative_active && !is_multivibe {
                let is_yt_only_wave = !has_rotor
                    && (st.wave_session_id.is_none() || has_yt_entity_seed(&st.wave_seeds));
                let mut next_seeds: Vec<String> = st
                    .wave_seeds
                    .iter()
                    .filter(|s| {
                        !s.starts_with("settingMoodEnergy:") && !s.starts_with("moodEnergy:")
                    })
                    .cloned()
                    .collect();
                if next_seeds.is_empty() {
                    next_seeds.push("user:onyourwave".into());
                }
                for ms in &mood_seeds {
                    next_seeds.push((*ms).to_string());
                }
                let cur_id = st
                    .current_track
                    .as_ref()
                    .filter(|t| !t.id.starts_with("generative:"))
                    .map(|t| t.id.clone());
                let recent_ids = collect_recent_wave_queue_ids(
                    &st.queue[..=(st.queue_index.min(st.queue.len().saturating_sub(1)))],
                    &st.history_tracks,
                    12,
                );
                Some((next_seeds, cur_id, recent_ids, is_yt_only_wave))
            } else {
                None
            };
            (settings_snap, div, lang, ctx)
        };
        self.save_settings_async_if_persistent(settings_to_save);

        let (yt_only, yt_enabled, yt_percent) = self.wave_yt_blend_config();
        let active_is_yt_only = active_wave_ctx.as_ref().is_some_and(|c| c.3);
        let cli_opt = self.client();
        let route_yt_only = cli_opt.is_none()
            || yt_only
            || (yt_enabled && yt_percent == 100)
            || (yt_enabled && active_is_yt_only && yt_percent > 0);
        if route_yt_only {
            if yt_enabled {
                if let Some((next_seeds, cur_id, _, _)) = active_wave_ctx {
                    let block_filter = self.snapshot_wave_block_filter();
                    let (allow_exp, child_safe, incog, ai_red, cur_track_slice) = {
                        let st = self.state.read();
                        (
                            st.settings.wave_allow_explicit,
                            st.settings.wave_child_safe,
                            st.settings.wave_incognito,
                            st.settings.wave_ai_reduced,
                            st.current_track.clone().into_iter().collect::<Vec<_>>(),
                        )
                    };
                    let (raw_yt, yt_ws) = self.fetch_yt_wave_tracks_staged(None, &next_seeds).await;
                    let next_tracks: Vec<Track> = blend_hybrid_wave_tracks(
                        Vec::new(),
                        raw_yt,
                        100,
                        &cur_track_slice,
                        allow_exp,
                        child_safe,
                        |t| cur_id.as_deref() == Some(t.id.as_str()) || block_filter.is_blocked(t),
                    );
                    if !next_tracks.is_empty() {
                        *self.yt_wave_state.write() = yt_ws;
                        *self.rotor.write() = None;
                        {
                            let mut st = self.state.write();
                            let keep_len = (st.queue_index + 1).min(st.queue.len());
                            st.truncate_queue(keep_len);
                            for tr in next_tracks {
                                st.push_queue_track(tr);
                            }
                            st.queue_revision = st.queue_revision.wrapping_add(1);
                            st.wave_title = format!("YouTube Волна · {label}");
                            st.wave_seeds = next_seeds;
                            st.wave_session_id = None;
                            st.wave_feedback_count = 0;
                            st.wave_incognito = incog;
                            st.wave_ai_reduced = ai_red;
                            st.wave_allow_explicit = st.settings.wave_allow_explicit;
                            st.wave_child_safe = st.settings.wave_child_safe;
                        }
                        self.publish_connect_queue_manifest();
                        self.clear_preload_sync();
                        self.broadcast_jam_state_if_host();
                        self.maybe_preload_next().await;
                        self.emit(CoreNotification::Toast(format!(
                            "Волна обновлена: {label}"
                        )));
                        return;
                    }
                }
                self.emit(CoreNotification::Toast(format!(
                    "Настроение и энергия: {label}"
                )));
            }
            return;
        }
        let Some(cli) = cli_opt else {
            return;
        };
        if let Err(err) = cli
            .rotor_station_settings2("user:onyourwave", primary, &diversity, &language)
            .await
        {
            tracing::warn!("set_wave_mood_energy_grid settings2 failed: {err:#}");
            self.emit(CoreNotification::Toast(format!(
                "Не удалось применить настройки волны: {err}"
            )));
            return;
        }

        // If a personal Rotor wave is already playing, seamlessly replace upcoming tracks
        // with the new mood/energy blend without cutting off the current song!
        if let Some((next_seeds, cur_id, recent_ids, _)) = active_wave_ctx {
            let block_filter = self.snapshot_wave_block_filter();
            let (allow_exp, child_safe, cur_track_slice) = {
                let st = self.state.read();
                (
                    st.settings.wave_allow_explicit,
                    st.settings.wave_child_safe,
                    st.current_track.clone().into_iter().collect::<Vec<_>>(),
                )
            };
            let opts = self.build_wave_options(
                next_seeds.clone(),
                cur_id.clone(),
                recent_ids,
                Vec::new(),
                None,
                None,
            );
            let incog = opts.incognito;
            let ai_red = opts.ai_content_reduced;
            let (ym_res, (yt_tracks, yt_ws)) = if yt_enabled && (1..=99).contains(&yt_percent) {
                tokio::join!(
                    cli.rotor_session_new_full(&opts),
                    self.fetch_yt_wave_tracks_staged(None, &next_seeds),
                )
            } else {
                (
                    cli.rotor_session_new_full(&opts).await,
                    (Vec::new(), crate::YtWaveSessionState::default()),
                )
            };
            if let Ok(resp) = ym_res {
                self.ingest_rotor_track_params(&resp.sequence);
                let ym_next: Vec<Track> = resp
                    .sequence
                    .into_iter()
                    .map(|s| s.track)
                    .filter(|t| cur_id.as_deref() != Some(t.id.as_str()))
                    .collect();
                let using_yt_blend = yt_enabled && yt_percent > 0 && !yt_tracks.is_empty();
                let next_tracks = if using_yt_blend {
                    blend_hybrid_wave_tracks(
                        ym_next,
                        yt_tracks,
                        yt_percent,
                        &cur_track_slice,
                        allow_exp,
                        child_safe,
                        |t| cur_id.as_deref() == Some(t.id.as_str()) || block_filter.is_blocked(t),
                    )
                } else {
                    filter_wave_tracks_policy(ym_next, allow_exp, child_safe, |t| {
                        cur_id.as_deref() == Some(t.id.as_str()) || block_filter.is_blocked(t)
                    })
                };
                if !next_tracks.is_empty() {
                    *self.yt_wave_state.write() = if using_yt_blend {
                        yt_ws
                    } else {
                        crate::YtWaveSessionState::default()
                    };
                    let wave_name = resp
                        .wave
                        .as_ref()
                        .map(|w| w.name.clone())
                        .filter(|n| !n.is_empty())
                        .unwrap_or_else(|| format!("Моя волна · {label}"));
                    let sid = resp.radio_session_id.clone();
                    let bid = resp.batch_id.clone();
                    let started_ev = RotorFeedbackPayload {
                        event: RotorFeedbackEvent {
                            event_type: "radioStarted".into(),
                            timestamp: Utc::now().to_rfc3339(),
                            track_id: cur_id,
                            total_played_seconds: None,
                        },
                        batch_id: bid.clone(),
                    };
                    *self.rotor.write() = Some(RotorState {
                        session_id: sid.clone(),
                        batch_id: bid,
                        seeds: next_seeds.clone(),
                        pending_feedbacks: Vec::new(),
                        history_feedbacks: vec![started_ev.clone()],
                    });
                    {
                        let mut st = self.state.write();
                        let keep_len = (st.queue_index + 1).min(st.queue.len());
                        st.truncate_queue(keep_len);
                        for tr in next_tracks {
                            st.push_queue_track(tr);
                        }
                        st.queue_revision = st.queue_revision.wrapping_add(1);
                        st.wave_title = wave_name;
                        st.wave_seeds = next_seeds;
                        st.wave_session_id = Some(sid.clone());
                        st.wave_feedback_count = 1;
                        st.wave_incognito = incog;
                        st.wave_ai_reduced = ai_red;
                        st.wave_allow_explicit = st.settings.wave_allow_explicit;
                        st.wave_child_safe = st.settings.wave_child_safe;
                    }
                    self.publish_connect_queue_manifest();
                    self.clear_preload_sync();
                    self.broadcast_jam_state_if_host();
                    self.maybe_preload_next().await;
                    if !incog {
                        let cli_fb = cli.clone();
                        self.rt_handle.spawn(async move {
                            let _ = cli_fb
                                .rotor_session_feedbacks_batch(&sid, std::slice::from_ref(&started_ev))
                                .await;
                        });
                    }
                    self.emit(CoreNotification::Toast(format!(
                        "Волна обновлена: {label}"
                    )));
                    return;
                }
            }
        }

        self.emit(CoreNotification::Toast(format!(
            "Настроение и энергия: {label}"
        )));
    }

    /// Reset cross-device Last Wave on Yandex servers (`POST /rotor/wave/last/reset`).
    pub async fn reset_last_wave(self: &Arc<Self>) {
        let Some(cli) = self.client() else { return };
        match cli.rotor_wave_last_reset().await {
            Ok(()) => {
                self.emit(CoreNotification::LastWaveUpdated(None));
                self.emit(CoreNotification::Toast("Последняя волна сброшена".into()));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!("Ошибка сброса: {e}")));
            }
        }
    }

    /// Start an infinite procedural Yandex Generative Neuromusic stream (`generative:focus`,
    /// `generative:relax`, `generative:energy`, `generative:lucky`).
    pub async fn start_generative_stream(self: &Arc<Self>, station_id: String) {
        self.record_user_action();
        if self.playback_target().is_remote() {
            self.emit(CoreNotification::Toast(
                "Нейромузыка доступна только на этом устройстве".into(),
            ));
            return;
        }
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast(
                if self.is_youtube_only() {
                    "Нейромузыка доступна только в режиме Яндекс Музыки"
                } else {
                    "Сначала войди в аккаунт"
                }
                .into(),
            ));
            return;
        };
        let resp = match cli.rotor_generative_stream(&station_id).await {
            Ok(r) => r,
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Ошибка запуска нейромузыки: {e}"
                )));
                return;
            }
        };
        if resp.stream.url.is_empty() {
            self.emit(CoreNotification::Toast("Пустой поток нейромузыки".into()));
            return;
        }
        let title = if resp.data.title.is_empty() {
            station_id.clone()
        } else {
            resp.data.title.clone()
        };
        let subtitle = if resp.data.subtitle.is_empty() {
            "Нейромузыка · бесконечный поток".to_string()
        } else {
            resp.data.subtitle.clone()
        };
        let synthetic = Track {
            id: station_id.clone(),
            title: title.clone(),
            artists: vec![Artist {
                id: String::new(),
                name: subtitle,
                ..Default::default()
            }],
            duration_ms: 0,
            cover_uri: resp.data.image_url.clone(),
            available: true,
            ..Default::default()
        };
        let req = PlayTrackRequest {
            track_id: station_id.clone(),
            media: TrackMediaInput::HlsStream {
                master_url: resp.stream.url.clone(),
                codec_hint: Some("mp3".into()),
            },
            duration_ms: 0,
            r128_lufs: None,
            r128_peak: None,
            start_playing: true,
            start_position_secs: 0.0,
            dj_analysis: None,
        };
        *self.rotor.write() = None;
        *self.yt_wave_state.write() = crate::YtWaveSessionState::default();
        self.clear_preload_sync();
        let incog = {
            let mut st = self.state.write();
            let incog = st.settings.wave_incognito;
            st.set_queue_with_fresh_ids(vec![synthetic.clone()]);
            st.queue_index = 0;
            st.queue_revision = st.queue_revision.wrapping_add(1);
            st.current_track = Some(synthetic.clone());
            st.is_buffering = true;
            st.is_playing = true;
            st.position_secs = 0.0;
            st.duration_secs = 0.0;
            st.quality_badge = "NEURO LIVE".into();
            st.wave_active = true;
            st.wave_generative_active = true;
            st.wave_title = format!("Нейромузыка: {title}");
            st.wave_seeds = vec![station_id.clone()];
            st.wave_session_id = None;
            st.wave_feedback_count = 0;
            st.wave_incognito = incog;
            st.shuffle = false;
            st.smart_shuffle = false;
            st.last_error = None;
            incog
        };
        if let Some(u) = synthetic.cover_url(300) {
            self.request_cover(u);
        }
        *self.active_track_req.write() = Some(req.clone());
        *self.next_track_req.write() = None;
        self.audio.send(AudioCommand::LoadTrack(req));
        self.publish_connect_queue_manifest();
        self.publish_connect_state();
        self.broadcast_jam_state_if_host();
        self.push_mpris_now().await;

        if !incog {
            let stream_id = resp.stream.id.clone();
            let st_id = station_id.clone();
            self.rt_handle.spawn(async move {
                let _ = cli
                    .rotor_generative_feedback(&st_id, &stream_id, "streamPlay")
                    .await;
            });
        }
        self.emit(CoreNotification::Toast(format!(
            "Нейромузыка «{title}» запущена"
        )));
    }

    /// Export all tracks in the current queue (including Wave tracks!) into a brand-new real
    /// Yandex Music playlist in 1 click.
    pub async fn save_queue_to_playlist(self: &Arc<Self>, title: String) {
        let clean_title = title.trim().to_string();
        if clean_title.is_empty() {
            return;
        }
        let tracks: Vec<Track> = {
            let st = self.state.read();
            st.queue
                .iter()
                .filter(|t| !t.id.starts_with("generative:"))
                .cloned()
                .collect()
        };
        if tracks.is_empty() {
            self.emit(CoreNotification::Toast("В очереди нет треков для сохранения".into()));
            return;
        }
        let save_as_hybrid = self.is_youtube_only()
            || self.client().is_none()
            || tracks.iter().any(Track::is_youtube);
        if save_as_hybrid {
            let rec = noctune_cache::HybridPlaylistRecord {
                id: format!("hybrid:{}", uuid::Uuid::new_v4()),
                kind: 0,
                title: clean_title.clone(),
                description: None,
                cover_url: tracks.first().and_then(|t| t.cover_url(300)),
                source_yt_playlist_id: None,
                tracks: tracks.clone(),
                updated_at: Utc::now().timestamp(),
            };
            match self.cache.save_hybrid_playlist(&rec) {
                Ok(saved) => {
                    let pl = saved.to_playlist();
                    let count = tracks.len();
                    {
                        let mut st = self.state.write();
                        st.playlists.retain(|p| !(p.owner_uid() == 0 && p.kind == pl.kind));
                        st.playlists.insert(0, pl);
                    }
                    self.mark_sync_dirty();
                    self.sync_mobile_browse_tree();
                    self.emit(CoreNotification::LibraryUpdated);
                    self.emit(CoreNotification::Toast(format!(
                        "Плейлист «{clean_title}» сохранён ({count} треков)"
                    )));
                }
                Err(e) => self.emit(CoreNotification::Toast(format!(
                    "Ошибка создания плейлиста: {e}"
                ))),
            }
            return;
        }
        let Some(cli) = self.client() else { return };
        match cli.create_playlist(&clean_title, "private").await {
            Ok(mut pl) => {
                let mut inserted = 0usize;
                let mut had_error = false;
                for chunk in tracks.chunks(50) {
                    let refs: Vec<(&str, Option<&str>)> = chunk
                        .iter()
                        .map(|t| (t.id.as_str(), t.album_id()))
                        .collect();
                    match cli
                        .playlist_add_tracks_batch(pl.kind, pl.revision, &refs, inserted)
                        .await
                    {
                        Ok(updated) => {
                            pl = updated;
                            inserted += chunk.len();
                        }
                        Err(e) => {
                            had_error = true;
                            self.emit(CoreNotification::Toast(format!(
                                "Добавлено {inserted} треков, затем ошибка: {e}"
                            )));
                            break;
                        }
                    }
                }
                self.sync_library().await;
                if !had_error {
                    self.emit(CoreNotification::Toast(format!(
                        "Плейлист «{clean_title}» создан ({inserted} треков)"
                    )));
                }
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Ошибка создания плейлиста: {e}"
                )));
            }
        }
    }

    // ─────────────────────────── Multivibe ("Моя волна на двоих") ───────────────────────────

    pub async fn refresh_multivibe_rooms(self: &Arc<Self>) {
        let Some(cli) = self.client() else { return };
        match cli.get_multivibe_rooms().await {
            Ok(rooms) => {
                self.state.write().multivibe_rooms = rooms.clone();
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
            }
            Err(e) => {
                tracing::warn!("refresh_multivibe_rooms failed: {e}");
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось загрузить совместные волны: {e}"
                )));
            }
        }
    }

    pub async fn create_multivibe_room(self: &Arc<Self>) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast(
                if self.is_youtube_only() {
                    "«Моя волна на двоих» доступна только в режиме Яндекс Музыки"
                } else {
                    "Сначала войди в аккаунт"
                }
                .into(),
            ));
            return;
        };
        match cli.create_multivibe_room().await {
            Ok(room) => {
                let rooms = cli.get_multivibe_rooms().await.unwrap_or_else(|_| {
                    let mut list = self.state.read().multivibe_rooms.clone();
                    if !list.iter().any(|r| r.id == room.id) {
                        list.insert(0, room.clone());
                    }
                    list
                });
                self.state.write().multivibe_rooms = rooms.clone();
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
                self.emit(CoreNotification::MultivibeRoomCreated(room));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось создать волну на двоих: {e}"
                )));
            }
        }
    }

    pub async fn enter_multivibe_room(self: &Arc<Self>, raw_input: String) {
        let Some(cli) = self.client() else {
            self.emit(CoreNotification::Toast(
                if self.is_youtube_only() {
                    "«Моя волна на двоих» доступна только в режиме Яндекс Музыки"
                } else {
                    "Сначала войди в аккаунт"
                }
                .into(),
            ));
            return;
        };
        let Some(room_id) = noctune_api::parse_multivibe_room_id(&raw_input) else {
            self.emit(CoreNotification::Toast(
                "Вставь ссылку вида https://music.yandex.ru/multivibe/... или UUID комнаты".into(),
            ));
            return;
        };
        match cli.enter_multivibe_room(&room_id).await {
            Ok(noctune_api::MultivibeEnterResult::Joined(room)) => {
                let room = *room;
                let name = room.display_name();
                let rooms = cli.get_multivibe_rooms().await.unwrap_or_else(|_| {
                    let mut list = self.state.read().multivibe_rooms.clone();
                    list.retain(|r| r.id != room.id);
                    list.insert(0, room.clone());
                    list
                });
                self.state.write().multivibe_rooms = rooms.clone();
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
                self.emit(CoreNotification::Toast(format!(
                    "Волны объединены: «{name}»!"
                )));
            }
            Ok(noctune_api::MultivibeEnterResult::Duplicate { existing_room_id }) => {
                let rooms = cli.get_multivibe_rooms().await.unwrap_or_default();
                let existing_name = rooms
                    .iter()
                    .find(|r| r.id == existing_room_id)
                    .map(|r| r.display_name());
                self.state.write().multivibe_rooms = rooms.clone();
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
                let msg = match existing_name {
                    Some(n) => format!("У тебя уже есть совместная волна «{n}»"),
                    None => "Ты уже объединил волны с этим другом".to_string(),
                };
                self.emit(CoreNotification::Toast(msg));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось объединить волны: {e}"
                )));
            }
        }
    }

    pub async fn rename_multivibe_room(self: &Arc<Self>, room_id: String, new_name: String) {
        let Some(cli) = self.client() else { return };
        let clean = new_name.trim().to_string();
        if clean.is_empty() {
            return;
        }
        match cli.rename_multivibe_room(&room_id, &clean).await {
            Ok(updated) => {
                let rooms = {
                    let mut st = self.state.write();
                    if let Some(slot) = st.multivibe_rooms.iter_mut().find(|r| r.id == room_id) {
                        *slot = updated;
                    }
                    st.multivibe_rooms.clone()
                };
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
                self.emit(CoreNotification::Toast(format!(
                    "Совместная волна переименована в «{clean}»"
                )));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось переименовать волну: {e}"
                )));
            }
        }
    }

    pub async fn exit_multivibe_room(self: &Arc<Self>, room_id: String) {
        let Some(cli) = self.client() else { return };
        match cli.exit_multivibe_room(&room_id).await {
            Ok(()) => {
                let rooms = {
                    let mut st = self.state.write();
                    st.multivibe_rooms.retain(|r| r.id != room_id);
                    st.multivibe_rooms.clone()
                };
                self.emit(CoreNotification::MultivibeRoomsLoaded(rooms));
                self.emit(CoreNotification::Toast("Ты вышел из совместной волны".into()));
            }
            Err(e) => {
                self.emit(CoreNotification::Toast(format!(
                    "Не удалось выйти из комнаты: {e}"
                )));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        blend_hybrid_wave_tracks, collect_recent_wave_queue_ids, filter_fresh_wave_tracks,
        filter_recovered_wave_tracks, mood_energy_grid_to_seeds, mood_energy_label,
        mood_energy_to_grid,
    };
    use std::collections::HashSet;
    use noctune_api::{auto_discover_token, RotorSessionNewOptions, NoctuneApiClient, Track};
    use noctune_audio::source::open_media_source;
    use noctune_audio::TrackMediaInput;

    fn mk_track(id: &str) -> Track {
        Track {
            id: id.into(),
            title: id.into(),
            available: true,
            ..Default::default()
        }
    }

    #[test]
    fn collect_recent_wave_queue_ids_is_chronological_and_deduplicates_latest() {
        let queue = vec![
            mk_track("q1"),
            mk_track("generative:focus"),
            mk_track("q2"),
            mk_track("q3"),
            mk_track("q2"), // played again later
        ];
        // history is DESC (newest first)
        let history = vec![mk_track("h_new"), mk_track("q1"), mk_track("h_old")];
        let ids = collect_recent_wave_queue_ids(&queue, &history, 10);
        // Queue items are newest, so h_old -> h_new -> q1 -> q3 -> q2
        assert_eq!(ids, vec!["h_old", "h_new", "q1", "q3", "q2"]);

        let capped = collect_recent_wave_queue_ids(&queue, &history, 3);
        assert_eq!(capped, vec!["q1", "q3", "q2"]);
    }

    #[test]
    fn filter_wave_tracks_dedupes_relaxes_history_and_recovers() {
        let existing: HashSet<String> = ["t1".into(), "t2".into()].into_iter().collect();
        let history: HashSet<String> = ["h1".into(), "h2".into()].into_iter().collect();

        // Pass 1: strict removes existing, history, blocked, and intra-batch dupes.
        let mut unavail = mk_track("u1");
        unavail.available = false;
        let batch = vec![
            mk_track("t1"),
            mk_track("h1"),
            unavail,
            mk_track("fresh1"),
            mk_track("fresh1"),
            mk_track("fresh2"),
        ];
        let res = filter_fresh_wave_tracks(batch, &existing, &history, |t| !t.available);
        assert_eq!(
            res.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["fresh1", "fresh2"]
        );

        // Pass 2: if all incoming are in history, relax history while keeping existing excluded.
        let only_hist = vec![mk_track("t1"), mk_track("h1"), mk_track("h1"), mk_track("h2")];
        let relaxed = filter_fresh_wave_tracks(only_hist, &existing, &history, |t| !t.available);
        assert_eq!(
            relaxed.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["h1", "h2"]
        );

        // If all incoming are already in queue, filter_fresh_wave_tracks returns empty (triggers recovery).
        let only_existing = vec![mk_track("t1"), mk_track("t2")];
        assert!(
            filter_fresh_wave_tracks(only_existing.clone(), &existing, &history, |t| !t.available)
                .is_empty()
        );

        // Recovery fallback excludes current_track_id and blocked tracks.
        let rec = filter_recovered_wave_tracks(
            only_existing,
            &existing,
            &history,
            Some("t1"),
            |t| !t.available,
        );
        assert_eq!(
            rec.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["t2"]
        );
    }

    #[test]
    fn mood_energy_grid_maps_corners_edges_and_center() {
        assert_eq!(
            mood_energy_grid_to_seeds(4, 4),
            ("active", vec!["settingMoodEnergy:active", "settingMoodEnergy:fun"])
        );
        assert_eq!(
            mood_energy_grid_to_seeds(1, 4),
            ("active", vec!["settingMoodEnergy:active", "settingMoodEnergy:sad"])
        );
        assert_eq!(
            mood_energy_grid_to_seeds(4, 1),
            ("calm", vec!["settingMoodEnergy:calm", "settingMoodEnergy:fun"])
        );
        assert_eq!(
            mood_energy_grid_to_seeds(1, 1),
            ("calm", vec!["settingMoodEnergy:calm", "settingMoodEnergy:sad"])
        );
        assert_eq!(mood_energy_grid_to_seeds(2, 2), ("all", vec![]));
        assert_eq!(mood_energy_grid_to_seeds(3, 3), ("all", vec![]));
        assert_eq!(mood_energy_grid_to_seeds(4, 3), ("fun", vec!["settingMoodEnergy:fun"]));
        assert_eq!(mood_energy_grid_to_seeds(1, 2), ("sad", vec!["settingMoodEnergy:sad"]));
        assert_eq!(mood_energy_label(4, 4), "Бодрое · Весёлое");
        assert_eq!(mood_energy_label(2, 2), "Баланс · Любое");

        for me in ["active", "fun", "calm", "sad", "all"] {
            let (m, e) = mood_energy_to_grid(me);
            assert_eq!(mood_energy_grid_to_seeds(m, e).0, me);
        }
    }

    #[tokio::test]
    #[ignore]
    async fn live_wave_999_api_and_hls_smoke_test() {
        let token = auto_discover_token().expect("OAuth token required");
        let cli = NoctuneApiClient::new(token, 0).expect("NoctuneApiClient::new");
        let neuro = cli
            .rotor_generative_stream("generative:focus")
            .await
            .expect("generative:focus");
        let stations = cli.rotor_stations_list().await.expect("stations/list");
        let dash = cli
            .rotor_stations_dashboard()
            .await
            .expect("stations/dashboard");
        let last = cli.rotor_wave_last().await.expect("wave/last");
        let info = cli
            .rotor_station_info("user:onyourwave")
            .await
            .expect("station/info");
        let sess = cli
            .rotor_session_new_full(&RotorSessionNewOptions {
                seeds: vec![
                    "micro-genre:shoegaze".into(),
                    "epoch:nineties".into(),
                    "settingDiversity:discover".into(),
                ],
                incognito: true,
                allow_explicit: true,
                ai_content_reduced: true,
                ..Default::default()
            })
            .await
            .expect("session/new");
        assert!(!sess.sequence.is_empty());
        let first_params = sess.sequence[0].track_parameters.clone();
        let cloned = cli
            .rotor_session_clone(&sess.radio_session_id, &[], &[], true, true, true)
            .await
            .expect("session/clone");
        assert!(!cloned.sequence.is_empty());
        assert!(stations.len() >= 600);
        eprintln!(
            "LIVE WAVE 999% OK: stations={}, dash={}, last={:?}, info_settings={:?}, first_params={:?}",
            stations.len(),
            dash.stations.len(),
            last.as_ref().map(|w| &w.name),
            info.as_ref().and_then(|i| i.settings.as_ref()),
            first_params,
        );

        let stream_url = neuro.stream.url.clone();
        let bytes_read = tokio::task::spawn_blocking(move || {
            let mut src = open_media_source(&TrackMediaInput::HlsStream {
                master_url: stream_url,
                codec_hint: Some("mp3".into()),
            })
            .expect("open HlsStream");
            let mut buf = vec![0u8; 32768];
            let n = src.read(&mut buf).expect("read demuxed mp3");
            assert!(n >= 4 && buf[0] == 0xFF && (buf[1] & 0xE0) == 0xE0);
            n
        })
        .await
        .unwrap();
        eprintln!("LIVE HLS NEUROMUSIC STREAM OK: demuxed {bytes_read} MP3 bytes cleanly!");
    }

    fn mk_artist_track(id: &str, artist: &str, title: &str, duration_ms: u64) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            duration_ms,
            available: true,
            artists: vec![noctune_api::Artist {
                id: "a1".into(),
                name: artist.into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn collect_recent_wave_queue_ids_skips_youtube_and_generative_tracks() {
        let queue = vec![
            mk_track("100"),
            mk_track("yt:vid1"),
            mk_track("generative:focus"),
            mk_track("200"),
        ];
        let history = vec![mk_track("yt:vid0"), mk_track("50")];
        let ids = collect_recent_wave_queue_ids(&queue, &history, 10);
        assert_eq!(ids, vec!["50", "100", "200"]);
    }

    #[test]
    fn blend_hybrid_wave_tracks_respects_ratio_and_deduplicates_canonically() {
        let ym = vec![
            mk_artist_track("1", "Daft Punk", "One More Time", 320_000),
            mk_artist_track("2", "Justice", "D.A.N.C.E.", 242_000),
            mk_artist_track("3", "Kavinsky", "Nightcall", 258_000),
            mk_artist_track("4", "Gesaffelstein", "Pursuit", 247_000),
        ];
        let yt = vec![
            // Duplicate of YM track "3" (same song within ±3s) -> MUST be deduplicated!
            mk_artist_track("yt:dup_nc", "Kavinsky", "Nightcall (Official Audio)", 259_000),
            // Already in history context -> MUST be deduplicated!
            mk_artist_track("yt:hist_dup", "M83", "Midnight City", 243_000),
            mk_artist_track("yt:u1", "Carpenter Brut", "Turbo Killer", 208_000),
            mk_artist_track("yt:u2", "Perturbator", "Future Club", 285_000),
        ];
        let context = vec![mk_artist_track("99", "M83", "Midnight City", 244_000)];

        // 0% YT -> only YM
        let zero = blend_hybrid_wave_tracks(
            ym.clone(),
            yt.clone(),
            0,
            &context,
            true,
            false,
            |_| false,
        );
        assert_eq!(
            zero.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["1", "2", "3", "4"]
        );

        // 100% YT -> only non-duplicate YT
        let hundred = blend_hybrid_wave_tracks(
            ym.clone(),
            yt.clone(),
            100,
            &context,
            true,
            false,
            |_| false,
        );
        assert_eq!(
            hundred.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["yt:dup_nc", "yt:u1", "yt:u2"]
        );

        // 50% mix -> alternates YM and unique YT, dropping yt:dup_nc and yt:hist_dup
        let fifty = blend_hybrid_wave_tracks(
            ym.clone(),
            yt.clone(),
            50,
            &context,
            true,
            false,
            |_| false,
        );
        let ids50: Vec<&str> = fifty.iter().map(|t| t.id.as_str()).collect();
        assert!(!ids50.contains(&"yt:dup_nc"), "canonical dup must be dropped");
        assert!(!ids50.contains(&"yt:hist_dup"), "history canonical dup must be dropped");
        assert_eq!(ids50, vec!["1", "yt:u1", "2", "yt:u2", "3", "4"]);

        // 25% mix -> 3 YM then 1 YT
        let twenty_five = blend_hybrid_wave_tracks(ym, yt, 25, &context, true, false, |_| false);
        let ids25: Vec<&str> = twenty_five.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids25, vec!["1", "2", "3", "yt:u1", "4", "yt:u2"]);
    }

    #[tokio::test]
    async fn resolve_yt_seed_video_id_prioritizes_explicit_seeds_over_current_track() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let (_guard, root) = crate::test_core_lock().await;
        let iso = root.join(format!("wave-seed-prio-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&iso).unwrap();

        let (core, _rx) = crate::PlayerCore::start_with_options(crate::PlayerCoreOptions {
            bus_suffix: Some("noctune_wave_seed_prio_test".into()),
            enable_tray: false,
            headless_audio: true,
            isolated_dir: Some(iso.clone()),
            provider_mode_override: Some(noctune_cache::MusicProviderMode::YoutubeOnly),
            ..Default::default()
        })
        .await
        .unwrap();

        let cur_track = Track::from_youtube(
            "CUR_TRACK_VID",
            "Current Song".into(),
            vec![noctune_api::Artist {
                id: "yt:UCcur".into(),
                name: "Current Artist".into(),
                ..Default::default()
            }],
            None,
            200_000,
            None,
            false,
        );
        core.state.write().current_track = Some(cur_track.clone());
        core.state.write().set_queue_with_fresh_ids(vec![cur_track.clone()]);

        let captured_bodies = std::sync::Arc::new(parking_lot::Mutex::new(Vec::<String>::new()));
        let captured_clone = std::sync::Arc::clone(&captured_bodies);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let search_body = serde_json::json!({
            "contents": {
                "tabbedSearchResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicShelfRenderer": {
                                            "title": { "runs": [{ "text": "Songs" }] },
                                            "contents": [{
                                                "musicResponsiveListItemRenderer": {
                                                    "playlistItemData": { "videoId": "GENRE_ROCK_VID" },
                                                    "flexColumns": [
                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Rock Anthem" }] } } },
                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Rock Band" }] } } }
                                                    ]
                                                }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        })
        .to_string();

        let artist_body = serde_json::json!({
            "header": {
                "musicImmersiveHeaderRenderer": {
                    "title": { "runs": [{ "text": "Target Artist" }] }
                }
            },
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{
                                        "musicShelfRenderer": {
                                            "title": { "runs": [{ "text": "Songs" }] },
                                            "contents": [{
                                                "musicResponsiveListItemRenderer": {
                                                    "playlistItemData": { "videoId": "ARTIST_TOP_VID" },
                                                    "flexColumns": [
                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Top Track" }] } } },
                                                        { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Target Artist" }] } } }
                                                    ]
                                                }
                                            }]
                                        }
                                    }]
                                }
                            }
                        }
                    }]
                }
            }
        })
        .to_string();

        let srv = tokio::spawn(async move {
            for _ in 0..8 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let cap = std::sync::Arc::clone(&captured_clone);
                let s_body = search_body.clone();
                let a_body = artist_body.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req_txt = String::from_utf8_lossy(&buf[..n]).to_string();
                    let body_part = req_txt.split("\r\n\r\n").nth(1).unwrap_or("").to_string();
                    cap.lock().push(body_part.clone());
                    let resp_body = if req_txt.contains("/browse") {
                        a_body
                    } else {
                        s_body
                    };
                    let hdr = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        resp_body.len()
                    );
                    let _ = sock.write_all(hdr.as_bytes()).await;
                    let _ = sock.write_all(resp_body.as_bytes()).await;
                });
            }
        });

        let mock_yt = noctune_ytmusic::YtMusicClient::with_endpoints(
            std::sync::Arc::clone(core.yt.router()),
            noctune_ytmusic::YtEndpointConfig::with_mock_base(format!("http://{addr}")),
        );
        mock_yt.set_visitor_data(Some("CgtMOCKVISITOR".into()));

        // 1. Explicit `track:yt:` seed overrides `cur_track` directly with zero network calls!
        let track_vid = core
            .resolve_yt_seed_video_id_with_client(
                &mock_yt,
                Some(&cur_track),
                &["track:yt:EXPLICIT_TRACK_VID".to_string()],
            )
            .await;
        assert_eq!(track_vid.as_deref(), Some("EXPLICIT_TRACK_VID"));

        // 2. Explicit `artist:yt:` seed fetches artist top track instead of returning `cur_track`!
        let art_vid = core
            .resolve_yt_seed_video_id_with_client(
                &mock_yt,
                Some(&cur_track),
                &["artist:yt:UCtarget123".to_string()],
            )
            .await;
        assert_eq!(art_vid.as_deref(), Some("ARTIST_TOP_VID"));

        // 3. Explicit `genre:allrock` + `settingLanguage:russian` overrides `cur_track` and maps slugs cleanly!
        captured_bodies.lock().clear();
        let genre_vid = core
            .resolve_yt_seed_video_id_with_client(
                &mock_yt,
                Some(&cur_track),
                &[
                    "genre:allrock".to_string(),
                    "settingLanguage:russian".to_string(),
                ],
            )
            .await;
        assert_eq!(genre_vid.as_deref(), Some("GENRE_ROCK_VID"));
        let sent = captured_bodies.lock().join(" ");
        assert!(sent.contains("rock"), "expected mapped 'rock' query, got: {sent}");
        assert!(sent.contains("russian music"), "expected mapped 'russian music', got: {sent}");
        assert!(!sent.contains("allrock"), "raw Yandex slug 'allrock' must never be sent");

        // 4. Generic `user:onyourwave` falls back to `cur_track` cleanly!
        let generic_vid = core
            .resolve_yt_seed_video_id_with_client(
                &mock_yt,
                Some(&cur_track),
                &["user:onyourwave".to_string()],
            )
            .await;
        assert_eq!(generic_vid.as_deref(), Some("CUR_TRACK_VID"));

        srv.abort();
        let _ = std::fs::remove_dir_all(&iso);
    }
}
