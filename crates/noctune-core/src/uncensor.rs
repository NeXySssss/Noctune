use parking_lot::RwLock;
use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;
use noctune_api::{
    Album, AlbumWithTracks, Artist, ArtistBriefInfo, LyricLine, LyricsInfo, NoctuneApiClient,
    Track, TrackLyrics,
};

const MAX_DURATION_DIFF_MS: u64 = 12_000;
const MAX_CACHE_ENTRIES: usize = 1000;
const MAX_LOCAL_SCAN_DEPTH: usize = 4;

/// Maximum manifest download / file size accepted by [`load_manifest`] (10 MiB).
pub const MAX_MANIFEST_BYTES: usize = 10 * 1024 * 1024;
/// Maximum lyrics download size accepted by [`fetch_manifest_lyrics`] (256 KiB).
pub const MAX_LYRICS_BYTES: usize = 256 * 1024;
/// Base ID for synthetic `F_ckCensor` tracks that do not exist in Yandex Music catalog.
pub const SYNTHETIC_TRACK_ID_BASE: u64 = 600_000_000_000_000;
/// Base ID for synthetic `F_ckCensor` albums that do not exist in Yandex Music catalog.
pub const SYNTHETIC_ALBUM_ID_BASE: u64 = 2_000_000_000;

/// Returns `true` when `id` is a synthetic `F_ckCensor` track ID (`>= SYNTHETIC_TRACK_ID_BASE`).
pub fn is_synthetic_track_id(id: &str) -> bool {
    let head = id.trim().split(':').next().unwrap_or("");
    !head.is_empty()
        && head.bytes().all(|b| b.is_ascii_digit())
        && head
            .parse::<u64>()
            .is_ok_and(|n| n >= SYNTHETIC_TRACK_ID_BASE)
}

/// Returns `true` when `id` is a synthetic `F_ckCensor` album ID (`>= SYNTHETIC_ALBUM_ID_BASE`).
pub fn is_synthetic_album_id(id: &str) -> bool {
    let trimmed = id.trim();
    !trimmed.is_empty()
        && trimmed.bytes().all(|b| b.is_ascii_digit())
        && trimmed
            .parse::<u64>()
            .is_ok_and(|n| n >= SYNTHETIC_ALBUM_ID_BASE)
}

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
        hint: "~3 400 треков · 84 альбома · 1 600 текстов · база F_ckCensor",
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

/// Track metadata override parsed from `sources[].tracks[id]`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ManifestTrackOverride {
    pub title: Option<String>,
    pub artists: Option<Vec<Artist>>,
    pub cover_uri: Option<String>,
    pub duration_ms: Option<u64>,
    pub lyrics_url: Option<String>,
    pub insertion_index: Option<i32>,
}

/// Album metadata and tracklist override parsed from `sources[].albums[id]`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ManifestAlbumOverride {
    pub title: Option<String>,
    pub artists: Option<Vec<Artist>>,
    pub cover_uri: Option<String>,
    pub release_date: Option<String>,
    pub year: Option<i32>,
    pub volumes: Option<Vec<Vec<String>>>,
    pub insertion_index: Option<i32>,
    pub replace_artists_in_volumes: bool,
}

/// Explicit release insertion position inside an artist's discography or popular tracks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestInsertion {
    pub release_id: String,
    pub index: i32,
}

/// Explicit track and album insertions for a single artist.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestArtistInsertions {
    pub tracks: Vec<ManifestInsertion>,
    pub albums: Vec<ManifestInsertion>,
}

/// Parsed replacement manifest following `list_v2.json` (`sources[].tracksStorages[]`,
/// `tracks`, `albums`, `artists`, `artistsInsertions`) or v1 `list.json` (`tracks` map).
#[derive(Debug, Clone, Default)]
pub struct ReplacementManifest {
    pub source_url: String,
    pub audio_urls: HashMap<String, Vec<String>>,
    pub audio_source_ids: HashMap<String, String>,
    pub track_durations: HashMap<String, u64>,
    pub track_overrides: HashMap<String, ManifestTrackOverride>,
    pub album_overrides: HashMap<String, ManifestAlbumOverride>,
    pub artist_popular: HashMap<String, Vec<String>>,
    pub artist_insertions: HashMap<String, ManifestArtistInsertions>,
    pub track_to_album: HashMap<String, String>,
    pub artist_albums: HashMap<String, Vec<String>>,
    pub artist_tracks: HashMap<String, Vec<String>>,
    pub allowed_loopback_origins: HashSet<String>,
}

impl ReplacementManifest {
    pub fn unique_track_count(&self) -> usize {
        let mut keys: HashSet<&str> = self.audio_urls.keys().map(String::as_str).collect();
        keys.extend(self.audio_source_ids.keys().map(String::as_str));
        keys.len()
    }

    pub fn restored_album_count(&self) -> usize {
        self.album_overrides
            .values()
            .filter(|a| a.title.as_deref().is_some_and(|t| !t.trim().is_empty()))
            .count()
    }

    pub fn restored_lyrics_count(&self) -> usize {
        self.track_overrides
            .values()
            .filter(|t| t.lyrics_url.as_deref().is_some_and(|u| !u.trim().is_empty()))
            .count()
    }

    pub fn has_any_content(&self) -> bool {
        !self.audio_urls.is_empty()
            || !self.audio_source_ids.is_empty()
            || !self.track_overrides.is_empty()
            || !self.album_overrides.is_empty()
            || !self.artist_popular.is_empty()
            || !self.artist_insertions.is_empty()
    }

    pub fn has_audio_replacement(&self, track_id: &str) -> bool {
        self.audio_urls
            .get(track_id)
            .is_some_and(|u| !u.is_empty())
            || self.audio_source_ids.contains_key(track_id)
    }

    pub fn duration_ms_for(&self, track_id: &str) -> Option<u64> {
        self.track_durations
            .get(track_id)
            .copied()
            .filter(|&ms| ms > 0)
            .or_else(|| {
                self.track_overrides
                    .get(track_id)
                    .and_then(|ov| ov.duration_ms)
                    .filter(|&ms| ms > 0)
            })
    }

    pub fn lyrics_url_for(&self, track_id: &str) -> Option<&str> {
        self.track_overrides
            .get(track_id)
            .and_then(|ov| ov.lyrics_url.as_deref())
            .filter(|u| !u.trim().is_empty())
    }

    pub fn rebuild_indexes(&mut self) {
        self.track_to_album.clear();
        self.artist_albums.clear();
        self.artist_tracks.clear();

        let mut album_ids: Vec<&String> = self.album_overrides.keys().collect();
        album_ids.sort_by(|a, b| {
            let a_titled = self
                .album_overrides
                .get(*a)
                .and_then(|ov| ov.title.as_deref())
                .is_some_and(|t| !t.trim().is_empty());
            let b_titled = self
                .album_overrides
                .get(*b)
                .and_then(|ov| ov.title.as_deref())
                .is_some_and(|t| !t.trim().is_empty());
            b_titled.cmp(&a_titled).then_with(|| a.cmp(b))
        });

        let mut artist_album_sets: HashMap<String, HashSet<String>> = HashMap::new();
        for aid in album_ids {
            let Some(ov) = self.album_overrides.get(aid) else {
                continue;
            };
            if let Some(volumes) = &ov.volumes {
                for disc in volumes {
                    for tid in disc {
                        self.track_to_album
                            .entry(tid.clone())
                            .or_insert_with(|| aid.clone());
                    }
                }
            }
            if ov.title.as_deref().is_some_and(|t| !t.trim().is_empty())
                && let Some(artists) = &ov.artists
            {
                for artist in artists {
                    if !artist.id.trim().is_empty() {
                        artist_album_sets
                            .entry(artist.id.clone())
                            .or_default()
                            .insert(aid.clone());
                    }
                }
            }
        }

        for (artist_id, set) in artist_album_sets {
            let mut list: Vec<String> = set.into_iter().collect();
            list.sort_by(|a, b| {
                let ov_a = self.album_overrides.get(a);
                let ov_b = self.album_overrides.get(b);
                let key_a = (
                    ov_a.and_then(|o| o.year).unwrap_or(0),
                    ov_a.and_then(|o| o.release_date.as_deref()).unwrap_or(""),
                    a.as_str(),
                );
                let key_b = (
                    ov_b.and_then(|o| o.year).unwrap_or(0),
                    ov_b.and_then(|o| o.release_date.as_deref()).unwrap_or(""),
                    b.as_str(),
                );
                key_b.cmp(&key_a)
            });
            self.artist_albums.insert(artist_id, list);
        }

        let mut artist_track_candidates: HashMap<String, Vec<String>> = HashMap::new();
        let mut track_ids: Vec<&String> = self.track_overrides.keys().collect();
        track_ids.sort();
        for tid in track_ids {
            let Some(ov) = self.track_overrides.get(tid) else {
                continue;
            };
            if ov.title.as_deref().is_none_or(|t| t.trim().is_empty()) {
                continue;
            }
            if let Some(artists) = &ov.artists {
                for artist in artists {
                    if !artist.id.trim().is_empty() {
                        artist_track_candidates
                            .entry(artist.id.clone())
                            .or_default()
                            .push(tid.clone());
                    }
                }
            }
        }

        let mut all_artists: HashSet<String> =
            artist_track_candidates.keys().cloned().collect();
        all_artists.extend(self.artist_popular.keys().cloned());
        for artist_id in all_artists {
            let mut ordered = Vec::new();
            let mut seen = HashSet::new();
            if let Some(pop) = self.artist_popular.get(&artist_id) {
                for tid in pop {
                    if self
                        .track_overrides
                        .get(tid)
                        .and_then(|o| o.title.as_deref())
                        .is_some_and(|t| !t.trim().is_empty())
                        && seen.insert(tid.clone())
                    {
                        ordered.push(tid.clone());
                    }
                }
            }
            if let Some(cands) = artist_track_candidates.get(&artist_id) {
                for tid in cands {
                    if seen.insert(tid.clone()) {
                        ordered.push(tid.clone());
                    }
                }
            }
            if !ordered.is_empty() {
                self.artist_tracks.insert(artist_id, ordered);
            }
        }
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
        for (tid, dur) in other.track_durations {
            if dur > 0 {
                self.track_durations.entry(tid).or_insert(dur);
            }
        }
        for (tid, ov) in other.track_overrides {
            let dst = self.track_overrides.entry(tid).or_default();
            if dst.title.is_none() {
                dst.title = ov.title;
            }
            if dst.artists.is_none() {
                dst.artists = ov.artists;
            }
            if dst.cover_uri.is_none() {
                dst.cover_uri = ov.cover_uri;
            }
            if dst.duration_ms.is_none() {
                dst.duration_ms = ov.duration_ms;
            }
            if dst.lyrics_url.is_none() {
                dst.lyrics_url = ov.lyrics_url;
            }
            if dst.insertion_index.is_none() {
                dst.insertion_index = ov.insertion_index;
            }
        }
        for (aid, ov) in other.album_overrides {
            let dst = self.album_overrides.entry(aid).or_default();
            if dst.title.is_none() {
                dst.title = ov.title;
            }
            if dst.artists.is_none() {
                dst.artists = ov.artists;
            }
            if dst.cover_uri.is_none() {
                dst.cover_uri = ov.cover_uri;
            }
            if dst.release_date.is_none() {
                dst.release_date = ov.release_date;
            }
            if dst.year.is_none() {
                dst.year = ov.year;
            }
            if dst.volumes.is_none() {
                dst.volumes = ov.volumes;
            }
            if dst.insertion_index.is_none() {
                dst.insertion_index = ov.insertion_index;
            }
            if ov.replace_artists_in_volumes {
                dst.replace_artists_in_volumes = true;
            }
        }
        for (artist_id, pop) in other.artist_popular {
            let dst = self.artist_popular.entry(artist_id).or_default();
            for tid in pop {
                if !dst.iter().any(|existing| existing == &tid) {
                    dst.push(tid);
                }
            }
        }
        for (artist_id, ins) in other.artist_insertions {
            let dst = self.artist_insertions.entry(artist_id).or_default();
            for item in ins.tracks {
                push_unique_insertion(&mut dst.tracks, item);
            }
            for item in ins.albums {
                push_unique_insertion(&mut dst.albums, item);
            }
        }
        self.allowed_loopback_origins
            .extend(other.allowed_loopback_origins);
        self.rebuild_indexes();
    }

    pub fn apply_track_override(&self, track: &mut Track) {
        if self.has_audio_replacement(&track.id) {
            track.available = true;
            track.error = None;
        }
        if let Some(ov) = self.track_overrides.get(&track.id) {
            if let Some(title) = ov.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                track.title = title.to_string();
            }
            if let Some(artists) = ov.artists.as_ref().filter(|a| !a.is_empty()) {
                track.artists = artists.clone();
            }
            if let Some(cover) = ov
                .cover_uri
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                track.cover_uri = Some(cover.to_string());
            }
            if let Some(dur) = ov.duration_ms.filter(|&ms| ms > 0) {
                track.duration_ms = dur;
            }
            if let Some(url) = ov
                .lyrics_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let synced = url
                    .split(['?', '#'])
                    .next()
                    .unwrap_or(url)
                    .to_ascii_lowercase()
                    .ends_with(".lrc");
                let info = track.lyrics_info.get_or_insert_with(LyricsInfo::default);
                if synced {
                    info.has_available_sync_lyrics = true;
                }
                info.has_available_text_lyrics = true;
            }
        }
        if track.duration_ms == 0
            && let Some(dur) = self.duration_ms_for(&track.id)
        {
            track.duration_ms = dur;
        }
        if track.albums.is_empty()
            && let Some(album_id) = self.track_to_album.get(&track.id)
            && let Some(summary) = self.build_album_summary(album_id)
        {
            if track
                .cover_uri
                .as_deref()
                .is_none_or(|c| c.trim().is_empty())
                && let Some(ref cov) = summary.cover_uri
            {
                track.cover_uri = Some(cov.clone());
            }
            track.albums.push(summary);
        }
    }

    pub fn build_album_summary(&self, album_id: &str) -> Option<Album> {
        let ov = self.album_overrides.get(album_id)?;
        let title = ov.title.as_deref().map(str::trim).filter(|s| !s.is_empty())?;
        let track_count = ov
            .volumes
            .as_ref()
            .map(|vols| vols.iter().map(Vec::len).sum::<usize>() as u32);
        Some(Album {
            id: album_id.to_string(),
            title: title.to_string(),
            year: ov.year,
            release_date: ov.release_date.clone(),
            available: Some(true),
            track_count,
            cover_uri: ov.cover_uri.clone(),
            artists: ov.artists.clone().unwrap_or_default(),
            ..Default::default()
        })
    }

    pub fn apply_album_override(&self, album: &mut Album) {
        let Some(ov) = self.album_overrides.get(&album.id) else {
            return;
        };
        album.available = Some(true);
        if let Some(title) = ov.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            album.title = title.to_string();
        }
        if let Some(artists) = ov.artists.as_ref().filter(|a| !a.is_empty()) {
            album.artists = artists.clone();
        }
        if let Some(cover) = ov
            .cover_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            album.cover_uri = Some(cover.to_string());
        }
        if ov.release_date.is_some() {
            album.release_date = ov.release_date.clone();
        }
        if ov.year.is_some() {
            album.year = ov.year;
        }
        if let Some(volumes) = &ov.volumes {
            let count = volumes.iter().map(Vec::len).sum::<usize>() as u32;
            if count > 0 {
                album.track_count = Some(count);
            }
        }
    }

    pub fn build_synthetic_track(
        &self,
        track_id: &str,
        album_ctx: Option<&Album>,
        replace_artists_from_album: bool,
    ) -> Option<Track> {
        let ov = self.track_overrides.get(track_id);
        let has_audio = self.has_audio_replacement(track_id);
        let title = ov
            .and_then(|o| o.title.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if title.is_none() && !has_audio {
            return None;
        }
        let mut track = Track {
            id: track_id.to_string(),
            title: title.unwrap_or(track_id).to_string(),
            duration_ms: self.duration_ms_for(track_id).unwrap_or(0),
            available: has_audio || ov.is_some(),
            ..Default::default()
        };
        if let Some(alb) = album_ctx {
            if track.cover_uri.is_none() {
                track.cover_uri = alb.cover_uri.clone();
            }
            if track.artists.is_empty() && !alb.artists.is_empty() {
                track.artists = alb.artists.clone();
            }
            track.albums.push(alb.clone());
        }
        self.apply_track_override(&mut track);
        if replace_artists_from_album
            && let Some(alb) = album_ctx
            && !alb.artists.is_empty()
        {
            track.artists = alb.artists.clone();
        }
        Some(track)
    }

    pub fn collect_missing_ym_track_ids_for_album(
        &self,
        album_id: &str,
        existing_ids: &HashSet<String>,
    ) -> Vec<String> {
        let Some(ov) = self.album_overrides.get(album_id) else {
            return Vec::new();
        };
        let Some(volumes) = &ov.volumes else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        for disc in volumes {
            for tid in disc {
                if !is_synthetic_track_id(tid)
                    && !existing_ids.contains(tid)
                    && seen.insert(tid.clone())
                {
                    out.push(tid.clone());
                }
            }
        }
        out
    }

    pub fn patch_album_with_tracks(
        &self,
        mut alb: AlbumWithTracks,
        fetched_tracks: &HashMap<String, Track>,
    ) -> AlbumWithTracks {
        let Some(ov) = self.album_overrides.get(&alb.id) else {
            for disc in &mut alb.volumes {
                for t in disc {
                    self.apply_track_override(t);
                }
            }
            return alb;
        };

        alb.available = Some(true);
        if let Some(title) = ov.title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            alb.title = title.to_string();
        }
        if let Some(artists) = ov.artists.as_ref().filter(|a| !a.is_empty()) {
            alb.artists = artists.clone();
        }
        if let Some(cover) = ov
            .cover_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            alb.cover_uri = Some(cover.to_string());
        }
        if ov.release_date.is_some() {
            alb.release_date = ov.release_date.clone();
        }
        if ov.year.is_some() {
            alb.year = ov.year;
        }

        let summary = Album {
            id: alb.id.clone(),
            title: alb.title.clone(),
            year: alb.year,
            release_date: alb.release_date.clone(),
            album_type: alb.album_type.clone(),
            version: alb.version.clone(),
            available: Some(true),
            meta_type: alb.meta_type.clone(),
            likes_count: alb.likes_count,
            genre: alb.genre.clone(),
            cover_uri: alb.cover_uri.clone(),
            og_image: alb.og_image.clone(),
            artists: alb.artists.clone(),
            content_warning: alb.content_warning.clone(),
            ..Default::default()
        };

        let mut existing: HashMap<String, Track> = HashMap::new();
        for disc in &alb.volumes {
            for t in disc {
                existing.entry(t.id.clone()).or_insert_with(|| t.clone());
            }
        }

        if let Some(volumes) = &ov.volumes {
            let mut new_volumes = Vec::with_capacity(volumes.len());
            for disc in volumes {
                let mut tracks = Vec::with_capacity(disc.len());
                for tid in disc {
                    let resolved = if let Some(mut t) = existing.get(tid).cloned() {
                        self.apply_track_override(&mut t);
                        if t.albums.is_empty() {
                            t.albums.push(summary.clone());
                        }
                        if t.cover_uri
                            .as_deref()
                            .is_none_or(|c| c.trim().is_empty())
                        {
                            t.cover_uri = summary.cover_uri.clone();
                        }
                        if ov.replace_artists_in_volumes && !summary.artists.is_empty() {
                            t.artists = summary.artists.clone();
                        }
                        Some(t)
                    } else if let Some(mut t) = fetched_tracks.get(tid).cloned() {
                        self.apply_track_override(&mut t);
                        if t.albums.is_empty() {
                            t.albums.push(summary.clone());
                        }
                        if t.cover_uri
                            .as_deref()
                            .is_none_or(|c| c.trim().is_empty())
                        {
                            t.cover_uri = summary.cover_uri.clone();
                        }
                        if ov.replace_artists_in_volumes && !summary.artists.is_empty() {
                            t.artists = summary.artists.clone();
                        }
                        Some(t)
                    } else {
                        self.build_synthetic_track(
                            tid,
                            Some(&summary),
                            ov.replace_artists_in_volumes,
                        )
                    };
                    if let Some(t) = resolved {
                        tracks.push(t);
                    }
                }
                new_volumes.push(tracks);
            }
            alb.volumes = new_volumes;
        } else {
            for disc in &mut alb.volumes {
                for t in disc {
                    self.apply_track_override(t);
                    if ov.replace_artists_in_volumes && !summary.artists.is_empty() {
                        t.artists = summary.artists.clone();
                    }
                }
            }
        }
        alb
    }

    pub fn build_album_with_tracks(
        &self,
        album_id: &str,
        fetched_tracks: &HashMap<String, Track>,
    ) -> Option<AlbumWithTracks> {
        let summary = self.build_album_summary(album_id)?;
        let stub = AlbumWithTracks {
            id: summary.id,
            title: summary.title,
            year: summary.year,
            release_date: summary.release_date,
            available: Some(true),
            cover_uri: summary.cover_uri,
            artists: summary.artists,
            ..Default::default()
        };
        Some(self.patch_album_with_tracks(stub, fetched_tracks))
    }

    fn has_track_override_title(&self, track_id: &str) -> bool {
        self.track_overrides
            .get(track_id)
            .and_then(|ov| ov.title.as_deref())
            .is_some_and(|t| !t.trim().is_empty())
    }

    pub fn collect_artist_missing_ym_ids(
        &self,
        artist_id: &str,
        existing_album_ids: &HashSet<String>,
        existing_track_ids: &HashSet<String>,
    ) -> (Vec<String>, Vec<String>) {
        let mut missing_albums = Vec::new();
        let mut seen_a = HashSet::new();
        let mut missing_tracks = Vec::new();
        let mut seen_t = HashSet::new();

        if let Some(ins) = self.artist_insertions.get(artist_id) {
            for item in &ins.albums {
                let id = &item.release_id;
                if !is_synthetic_album_id(id)
                    && !existing_album_ids.contains(id)
                    && self.build_album_summary(id).is_none()
                    && seen_a.insert(id.clone())
                {
                    missing_albums.push(id.clone());
                }
            }
            for item in &ins.tracks {
                let id = &item.release_id;
                if !is_synthetic_track_id(id)
                    && !existing_track_ids.contains(id)
                    && !self.has_track_override_title(id)
                    && seen_t.insert(id.clone())
                {
                    missing_tracks.push(id.clone());
                }
            }
        }
        if let Some(pop) = self.artist_popular.get(artist_id) {
            for id in pop {
                if !is_synthetic_track_id(id)
                    && !existing_track_ids.contains(id)
                    && !self.has_track_override_title(id)
                    && seen_t.insert(id.clone())
                {
                    missing_tracks.push(id.clone());
                }
            }
        }
        (missing_albums, missing_tracks)
    }

    pub fn apply_artist_restoration(
        &self,
        info: &mut ArtistBriefInfo,
        fetched_albums: &HashMap<String, Album>,
        fetched_tracks: &HashMap<String, Track>,
    ) {
        let artist_id = info.artist.id.clone();
        for alb in &mut info.albums {
            self.apply_album_override(alb);
        }
        for alb in &mut info.last_releases {
            self.apply_album_override(alb);
        }
        for tr in &mut info.popular_tracks {
            self.apply_track_override(tr);
        }

        let insertions = self.artist_insertions.get(&artist_id);
        let mut album_ids_present: HashSet<String> =
            info.albums.iter().map(|a| a.id.clone()).collect();
        let mut inserted_album_ids: HashSet<String> = HashSet::new();

        if let Some(ins) = insertions {
            let mut pos_ins: Vec<&ManifestInsertion> =
                ins.albums.iter().filter(|i| i.index >= 0).collect();
            pos_ins.sort_by_key(|i| i.index);
            let mut neg_ins: Vec<&ManifestInsertion> =
                ins.albums.iter().filter(|i| i.index < 0).collect();
            neg_ins.sort_by_key(|i| i.index);

            for item in pos_ins.into_iter().chain(neg_ins) {
                let id = &item.release_id;
                if album_ids_present.contains(id) {
                    continue;
                }
                let resolved = self.build_album_summary(id).or_else(|| {
                    fetched_albums.get(id).cloned().map(|mut a| {
                        self.apply_album_override(&mut a);
                        a
                    })
                });
                if let Some(alb) = resolved {
                    let at = resolve_insertion_index(item.index, info.albums.len());
                    album_ids_present.insert(alb.id.clone());
                    inserted_album_ids.insert(alb.id.clone());
                    info.albums.insert(at, alb);
                }
            }
        }

        if let Some(extra_aids) = self.artist_albums.get(&artist_id) {
            let mut extra = Vec::new();
            for aid in extra_aids {
                if album_ids_present.contains(aid) || inserted_album_ids.contains(aid) {
                    continue;
                }
                if let Some(alb) = self.build_album_summary(aid) {
                    album_ids_present.insert(alb.id.clone());
                    extra.push(alb);
                }
            }
            if !extra.is_empty() {
                info.albums.extend(extra);
                if insertions.is_none_or(|i| i.albums.is_empty()) {
                    info.albums
                        .sort_by_key(|a| std::cmp::Reverse(a.release_sort_key()));
                }
            }
        }

        if info.last_releases.is_empty() && !info.albums.is_empty() {
            let mut latest = info.albums.clone();
            latest.sort_by_key(|a| std::cmp::Reverse(a.release_sort_key()));
            latest.truncate(4);
            info.last_releases = latest;
        }
        if let Some(pager) = info.albums_pager.as_mut() {
            pager.total = pager.total.max(info.albums.len() as u32);
        }

        // Popular tracks restoration: explicit `popular` in order -> `insertions.tracks` -> fallback `artist_tracks` (cap 20)
        let mut track_ids_present: HashSet<String> =
            info.popular_tracks.iter().map(|t| t.id.clone()).collect();
        let resolve_track = |tid: &str| -> Option<Track> {
            fetched_tracks
                .get(tid)
                .cloned()
                .map(|mut t| {
                    self.apply_track_override(&mut t);
                    t
                })
                .or_else(|| self.build_synthetic_track(tid, None, false))
        };

        if let Some(pop_ids) = self.artist_popular.get(&artist_id) {
            let mut rebuilt = Vec::new();
            let mut seen = HashSet::new();
            for tid in pop_ids {
                if !seen.insert(tid.clone()) {
                    continue;
                }
                let found = info
                    .popular_tracks
                    .iter()
                    .find(|t| &t.id == tid)
                    .cloned()
                    .or_else(|| resolve_track(tid));
                if let Some(t) = found {
                    rebuilt.push(t);
                }
            }
            for t in info.popular_tracks.drain(..) {
                if seen.insert(t.id.clone()) {
                    rebuilt.push(t);
                }
            }
            info.popular_tracks = rebuilt;
            track_ids_present = info.popular_tracks.iter().map(|t| t.id.clone()).collect();
        }

        if let Some(ins) = insertions {
            let mut pos_ins: Vec<&ManifestInsertion> =
                ins.tracks.iter().filter(|i| i.index >= 0).collect();
            pos_ins.sort_by_key(|i| i.index);
            let mut neg_ins: Vec<&ManifestInsertion> =
                ins.tracks.iter().filter(|i| i.index < 0).collect();
            neg_ins.sort_by_key(|i| i.index);

            for item in pos_ins.into_iter().chain(neg_ins) {
                let id = &item.release_id;
                if track_ids_present.contains(id) {
                    continue;
                }
                if let Some(tr) = resolve_track(id) {
                    let at = resolve_insertion_index(item.index, info.popular_tracks.len());
                    track_ids_present.insert(tr.id.clone());
                    info.popular_tracks.insert(at, tr);
                }
            }
        }

        if let Some(fallback_tids) = self.artist_tracks.get(&artist_id) {
            for tid in fallback_tids {
                if info.popular_tracks.len() >= 20 {
                    break;
                }
                if track_ids_present.contains(tid) {
                    continue;
                }
                if let Some(tr) = resolve_track(tid) {
                    track_ids_present.insert(tr.id.clone());
                    info.popular_tracks.push(tr);
                }
            }
        }
    }

    pub fn search_restored(
        &self,
        query: &str,
        max_tracks: usize,
        max_albums: usize,
    ) -> (Vec<Track>, Vec<Album>) {
        let tokens: Vec<String> = query
            .split_whitespace()
            .map(|t| t.trim().to_lowercase())
            .filter(|t| !t.is_empty())
            .collect();
        if tokens.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let full_query = tokens.join(" ");

        let mut scored_tracks: Vec<(u8, Track)> = Vec::new();
        if max_tracks > 0 {
            for (tid, ov) in &self.track_overrides {
                let Some(raw_title) = ov.title.as_deref().map(str::trim).filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let title_lower = raw_title.to_lowercase();
                let artist_lower = ov
                    .artists
                    .as_ref()
                    .map(|arts| {
                        arts.iter()
                            .map(|a| a.name.to_lowercase())
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                let rank = match_rank(&full_query, &tokens, &title_lower, &artist_lower);
                if let Some(r) = rank
                    && let Some(tr) = self.build_synthetic_track(tid, None, false)
                {
                    scored_tracks.push((r, tr));
                }
            }
            scored_tracks.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
            scored_tracks.truncate(max_tracks);
        }

        let mut scored_albums: Vec<(u8, Album)> = Vec::new();
        if max_albums > 0 {
            for (aid, ov) in &self.album_overrides {
                let Some(raw_title) = ov.title.as_deref().map(str::trim).filter(|s| !s.is_empty())
                else {
                    continue;
                };
                let title_lower = raw_title.to_lowercase();
                let artist_lower = ov
                    .artists
                    .as_ref()
                    .map(|arts| {
                        arts.iter()
                            .map(|a| a.name.to_lowercase())
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                let rank = match_rank(&full_query, &tokens, &title_lower, &artist_lower);
                if let Some(r) = rank
                    && let Some(alb) = self.build_album_summary(aid)
                {
                    scored_albums.push((r, alb));
                }
            }
            scored_albums.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.id.cmp(&b.1.id)));
            scored_albums.truncate(max_albums);
        }

        (
            scored_tracks.into_iter().map(|(_, t)| t).collect(),
            scored_albums.into_iter().map(|(_, a)| a).collect(),
        )
    }
}

fn match_rank(full_query: &str, tokens: &[String], title_lower: &str, artist_lower: &str) -> Option<u8> {
    let combined = if artist_lower.is_empty() {
        title_lower.to_string()
    } else {
        format!("{artist_lower} {title_lower}")
    };
    if !tokens.iter().all(|tok| combined.contains(tok)) {
        return None;
    }
    if title_lower == full_query {
        Some(0)
    } else if title_lower.starts_with(full_query) {
        Some(1)
    } else if !artist_lower.is_empty() && tokens.iter().all(|tok| artist_lower.contains(tok)) {
        Some(2)
    } else {
        Some(3)
    }
}

fn resolve_insertion_index(idx: i32, len: usize) -> usize {
    if idx >= 0 {
        (idx as usize).min(len)
    } else {
        let offset = (-(i64::from(idx)) - 1).max(0) as usize;
        len.saturating_sub(offset)
    }
}

fn push_unique_insertion(list: &mut Vec<ManifestInsertion>, item: ManifestInsertion) {
    if !list.iter().any(|existing| existing.release_id == item.release_id) {
        list.push(item);
    }
}

fn push_unique_url(map: &mut HashMap<String, Vec<String>>, id: String, url: String) {
    let urls = map.entry(id).or_default();
    if !urls.iter().any(|existing| existing == &url) {
        urls.push(url);
    }
}

fn is_forbidden_ipv4(ip4: Ipv4Addr) -> bool {
    let octets = ip4.octets();
    ip4.is_loopback()
        || ip4.is_unspecified()
        || octets[0] == 0
        || ip4.is_link_local()
        || ip4.is_private()
        || ip4.is_documentation()
        || ip4.is_broadcast()
        || ip4.is_multicast()
        || matches!(octets, [100, 64..=127, _, _])
        || matches!(octets, [198, 18..=19, _, _])
}

fn is_forbidden_ipv6(ip6: Ipv6Addr) -> bool {
    if let Some(mapped) = ip6.to_ipv4_mapped() {
        return is_forbidden_ipv4(mapped);
    }
    ip6.is_loopback()
        || ip6.is_unspecified()
        || ip6.is_unicast_link_local()
        || ip6.is_unique_local()
        || ip6.is_multicast()
}

fn is_loopback_host(raw_host: &str) -> bool {
    let host = raw_host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host == "localhost" || host.ends_with(".localhost") || host == "::1" {
        return true;
    }
    if let Ok(ip4) = host.parse::<Ipv4Addr>() {
        return ip4.is_loopback();
    }
    if let Ok(ip6) = host.parse::<Ipv6Addr>() {
        return ip6.is_loopback() || ip6.to_ipv4_mapped().is_some_and(|ip4| ip4.is_loopback());
    }
    false
}

fn is_forbidden_host(raw_host: &str) -> bool {
    let host = raw_host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host.is_empty()
        || is_loopback_host(&host)
        || host == "0.0.0.0"
        || host == "::"
    {
        return true;
    }
    if let Ok(ip4) = host.parse::<Ipv4Addr>() {
        return is_forbidden_ipv4(ip4);
    }
    if let Ok(ip6) = host.parse::<Ipv6Addr>() {
        return is_forbidden_ipv6(ip6);
    }
    false
}

fn split_authority_host_port(authority: &str) -> Option<(&str, Option<u16>)> {
    if authority.contains('\\') {
        return None;
    }
    let host_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, hp)| hp);
    if let Some(rest) = host_port.strip_prefix('[') {
        let (host, after) = rest.split_once(']')?;
        if host.is_empty() {
            return None;
        }
        if after.is_empty() {
            Some((host, None))
        } else if let Some(port_s) = after.strip_prefix(':') {
            if port_s.is_empty() || !port_s.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let port = port_s.parse::<u16>().ok()?;
            Some((host, Some(port)))
        } else {
            None
        }
    } else {
        match host_port.rsplit_once(':') {
            Some((h, port_s)) if !h.contains(':') => {
                if port_s.is_empty() || !port_s.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let port = port_s.parse::<u16>().ok()?;
                Some((h, Some(port)))
            }
            Some(_) => Some((host_port, None)),
            None => Some((host_port, None)),
        }
    }
}

fn url_authority_has_backslash(raw: &str) -> bool {
    let Some((_, after_scheme)) = raw.split_once("://") else {
        return raw.split(['/', '?', '#']).next().is_some_and(|a| a.contains('\\'));
    };
    after_scheme
        .split(['/', '?', '#'])
        .next()
        .is_some_and(|a| a.contains('\\'))
}

/// Extract normalized lowercase `"{scheme}://{host}:{port}"` strictly from an explicit
/// `http://` or `https://` URL (never bare hostnames or local file paths).
fn extract_http_origin(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let (scheme_raw, _) = trimmed.split_once("://")?;
    let scheme = if scheme_raw.eq_ignore_ascii_case("http") {
        "http"
    } else if scheme_raw.eq_ignore_ascii_case("https") {
        "https"
    } else {
        return None;
    };
    if url_authority_has_backslash(trimmed) {
        return None;
    }
    let parsed = reqwest::Url::parse(trimmed).ok()?;
    let host_raw = parsed.host_str()?;
    let host_clean = host_raw
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.')
        .to_ascii_lowercase();
    if host_clean.is_empty() {
        return None;
    }
    let port = parsed
        .port_or_known_default()
        .unwrap_or(if scheme == "https" { 443 } else { 80 });
    if host_clean.contains(':') {
        Some(format!("{scheme}://[{host_clean}]:{port}"))
    } else {
        Some(format!("{scheme}://{host_clean}:{port}"))
    }
}

fn allowed_loopback_origin_from_source(source_url: &str) -> Option<String> {
    let origin = extract_http_origin(source_url)?;
    let (_, after_scheme) = origin.split_once("://")?;
    let (host, _) = split_authority_host_port(after_scheme)?;
    is_loopback_host(host).then_some(origin)
}

fn normalize_safe_manifest_url_for_origin(
    raw: &str,
    allowed_loopback_origin: Option<&str>,
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_ascii_control() || c.is_whitespace())
    {
        return None;
    }
    let normalized = if trimmed.contains("://") {
        let (scheme, _) = trimmed.split_once("://")?;
        if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
            return None;
        }
        trimmed.to_string()
    } else {
        let lower = trimmed.to_ascii_lowercase();
        for forbidden in ["javascript:", "data:", "file:", "blob:", "vbscript:", "ftp:"] {
            if lower.starts_with(forbidden) {
                return None;
            }
        }
        format!("https://{}", trimmed.trim_start_matches('/'))
    };

    if url_authority_has_backslash(&normalized) {
        return None;
    }
    let parsed = reqwest::Url::parse(&normalized).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?;
    if is_forbidden_host(host) {
        let same_loopback_origin = is_loopback_host(host)
            && allowed_loopback_origin.is_some()
            && extract_http_origin(parsed.as_str()).as_deref() == allowed_loopback_origin;
        if !same_loopback_origin {
            return None;
        }
    }
    Some(parsed.to_string())
}

#[cfg(test)]
fn normalize_safe_manifest_url(raw: &str) -> Option<String> {
    normalize_safe_manifest_url_for_origin(raw, None)
}

fn normalize_cover_uri_for_origin(
    raw: &str,
    allowed_loopback_origin: Option<&str>,
) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_ascii_control() || c.is_whitespace())
    {
        return None;
    }
    if trimmed.contains("://") {
        return normalize_safe_manifest_url_for_origin(trimmed, allowed_loopback_origin);
    }
    let lower = trimmed.to_ascii_lowercase();
    for forbidden in ["javascript:", "data:", "file:", "blob:", "vbscript:", "ftp:"] {
        if lower.starts_with(forbidden) {
            return None;
        }
    }
    let host_part = trimmed.split(['/', '?', '#']).next().unwrap_or("");
    if host_part.contains('\\') {
        return None;
    }
    let (host, _) = split_authority_host_port(host_part)?;
    if is_forbidden_host(host) {
        return None;
    }
    Some(trimmed.to_string())
}

fn append_version_query(url: &str, v: &str) -> String {
    let clean_v = v.trim();
    if clean_v.is_empty() {
        return url.to_string();
    }
    if url.contains('?') {
        format!("{url}&v={clean_v}")
    } else {
        format!("{url}?v={clean_v}")
    }
}

fn parse_year_from_release_date(release_date: &str) -> Option<i32> {
    let head = release_date.trim().get(..4)?;
    if !head.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year: i32 = head.parse().ok()?;
    (1900..=2100).contains(&year).then_some(year)
}

fn parse_artists_array(val: Option<&serde_json::Value>) -> Option<Vec<Artist>> {
    let arr = val?.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let id = item.get("id").and_then(json_id_string).unwrap_or_default();
        if let Some(name) = name {
            out.push(Artist {
                id,
                name: name.to_string(),
                ..Default::default()
            });
        }
    }
    (!out.is_empty()).then_some(out)
}

fn parse_volumes_array(val: Option<&serde_json::Value>) -> Option<Vec<Vec<String>>> {
    let discs = val?.as_array()?;
    let mut out = Vec::with_capacity(discs.len());
    for disc in discs {
        let Some(items) = disc.as_array() else {
            continue;
        };
        let mut ids = Vec::with_capacity(items.len());
        for item in items {
            if let Some(id) =
                json_id_string(item).or_else(|| item.get("id").and_then(json_id_string))
            {
                ids.push(id);
            }
        }
        out.push(ids);
    }
    (!out.is_empty()).then_some(out)
}

fn json_id_string(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn json_i32(v: &serde_json::Value) -> Option<i32> {
    v.as_i64().and_then(|n| i32::try_from(n).ok())
}

fn json_u64_pos(v: &serde_json::Value) -> Option<u64> {
    v.as_u64().filter(|&n| n > 0)
}

/// Parse a `list_v2.json` (`sources[]`) or v1 `list.json` (`tracks` map) replacement manifest.
pub fn parse_list_v2_manifest(json_str: &str, source_url: String) -> anyhow::Result<ReplacementManifest> {
    let root: serde_json::Value = serde_json::from_str(json_str)
        .map_err(|e| anyhow::anyhow!("Некорректный JSON манифеста: {e}"))?;

    let allowed_loopback_origin = allowed_loopback_origin_from_source(&source_url);
    let allowed_origin_ref = allowed_loopback_origin.as_deref();
    let mut manifest = ReplacementManifest {
        source_url,
        ..Default::default()
    };
    if let Some(ref origin) = allowed_loopback_origin {
        manifest.allowed_loopback_origins.insert(origin.clone());
    }

    if let Some(sources) = root.get("sources").and_then(|v| v.as_array()) {
        for src in sources {
            if let Some(tracks_obj) = src.get("tracks").and_then(|v| v.as_object()) {
                for (tid, val) in tracks_obj {
                    let fc = val.get("__fckCensor");
                    if let Some(alt_id) = fc
                        .and_then(|f| f.get("audioSourceId"))
                        .and_then(json_id_string)
                    {
                        manifest
                            .audio_source_ids
                            .entry(tid.clone())
                            .or_insert(alt_id);
                    }

                    let title = val
                        .get("title")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let artists = parse_artists_array(val.get("artists"));
                    let cover_uri = val
                        .get("coverUri")
                        .and_then(|v| v.as_str())
                        .and_then(|u| normalize_cover_uri_for_origin(u, allowed_origin_ref));
                    let duration_ms = val.get("durationMs").and_then(json_u64_pos);
                    let lyrics_url = fc
                        .and_then(|f| f.get("lyrics"))
                        .and_then(|v| v.as_str())
                        .and_then(|u| normalize_safe_manifest_url_for_origin(u, allowed_origin_ref));
                    let insertion_index = fc
                        .and_then(|f| f.get("insertionIndex"))
                        .and_then(json_i32);

                    if let Some(dur) = duration_ms {
                        manifest.track_durations.entry(tid.clone()).or_insert(dur);
                    }

                    let has_meta = title.is_some()
                        || artists.is_some()
                        || cover_uri.is_some()
                        || duration_ms.is_some()
                        || lyrics_url.is_some()
                        || insertion_index.is_some();
                    if has_meta {
                        if let Some(idx) = insertion_index
                            && let Some(ref arts) = artists
                        {
                            for artist in arts {
                                if !artist.id.trim().is_empty() {
                                    let entry = manifest
                                        .artist_insertions
                                        .entry(artist.id.clone())
                                        .or_default();
                                    push_unique_insertion(
                                        &mut entry.tracks,
                                        ManifestInsertion {
                                            release_id: tid.clone(),
                                            index: idx,
                                        },
                                    );
                                }
                            }
                        }

                        let ov = manifest.track_overrides.entry(tid.clone()).or_default();
                        if ov.title.is_none() {
                            ov.title = title;
                        }
                        if ov.artists.is_none() {
                            ov.artists = artists;
                        }
                        if ov.cover_uri.is_none() {
                            ov.cover_uri = cover_uri;
                        }
                        if ov.duration_ms.is_none() {
                            ov.duration_ms = duration_ms;
                        }
                        if ov.lyrics_url.is_none() {
                            ov.lyrics_url = lyrics_url;
                        }
                        if ov.insertion_index.is_none() {
                            ov.insertion_index = insertion_index;
                        }
                    }
                }
            }

            if let Some(albums_obj) = src.get("albums").and_then(|v| v.as_object()) {
                for (aid, val) in albums_obj {
                    let fc = val.get("__fckCensor");
                    let title = val
                        .get("title")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let artists = parse_artists_array(val.get("artists"));
                    let cover_uri = val
                        .get("coverUri")
                        .and_then(|v| v.as_str())
                        .and_then(|u| normalize_cover_uri_for_origin(u, allowed_origin_ref));
                    let release_date = val
                        .get("releaseDate")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string);
                    let year = val
                        .get("year")
                        .and_then(json_i32)
                        .or_else(|| release_date.as_deref().and_then(parse_year_from_release_date));
                    let volumes = parse_volumes_array(val.get("volumes"));
                    let insertion_index = fc
                        .and_then(|f| f.get("insertionIndex"))
                        .and_then(json_i32);
                    let replace_artists_in_volumes = fc
                        .and_then(|f| f.get("replaceArtistsInAlbumVolumes"))
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false);

                    if let Some(idx) = insertion_index
                        && let Some(ref arts) = artists
                    {
                        for artist in arts {
                            if !artist.id.trim().is_empty() {
                                let entry = manifest
                                    .artist_insertions
                                    .entry(artist.id.clone())
                                    .or_default();
                                push_unique_insertion(
                                    &mut entry.albums,
                                    ManifestInsertion {
                                        release_id: aid.clone(),
                                        index: idx,
                                    },
                                );
                            }
                        }
                    }

                    let ov = manifest.album_overrides.entry(aid.clone()).or_default();
                    if ov.title.is_none() {
                        ov.title = title;
                    }
                    if ov.artists.is_none() {
                        ov.artists = artists;
                    }
                    if ov.cover_uri.is_none() {
                        ov.cover_uri = cover_uri;
                    }
                    if ov.release_date.is_none() {
                        ov.release_date = release_date;
                    }
                    if ov.year.is_none() {
                        ov.year = year;
                    }
                    if ov.volumes.is_none() {
                        ov.volumes = volumes;
                    }
                    if ov.insertion_index.is_none() {
                        ov.insertion_index = insertion_index;
                    }
                    if replace_artists_in_volumes {
                        ov.replace_artists_in_volumes = true;
                    }
                }
            }

            if let Some(artists_obj) = src.get("artists").and_then(|v| v.as_object()) {
                for (artist_id, val) in artists_obj {
                    if let Some(pop_arr) = val
                        .get("__fckCensor")
                        .and_then(|f| f.get("popular"))
                        .and_then(|v| v.as_array())
                    {
                        let entry = manifest
                            .artist_popular
                            .entry(artist_id.clone())
                            .or_default();
                        for item in pop_arr {
                            if let Some(tid) = json_id_string(item)
                                && !entry.iter().any(|existing| existing == &tid)
                            {
                                entry.push(tid);
                            }
                        }
                    }
                }
            }

            if let Some(ins_obj) = src.get("artistsInsertions").and_then(|v| v.as_object()) {
                for (artist_id, val) in ins_obj {
                    let entry = manifest
                        .artist_insertions
                        .entry(artist_id.clone())
                        .or_default();
                    if let Some(arr) = val.get("tracks").and_then(|v| v.as_array()) {
                        for item in arr {
                            if let (Some(release_id), Some(index)) = (
                                item.get("releaseId").and_then(json_id_string),
                                item.get("index").and_then(json_i32),
                            ) {
                                push_unique_insertion(
                                    &mut entry.tracks,
                                    ManifestInsertion { release_id, index },
                                );
                            }
                        }
                    }
                    if let Some(arr) = val.get("albums").and_then(|v| v.as_array()) {
                        for item in arr {
                            if let (Some(release_id), Some(index)) = (
                                item.get("releaseId").and_then(json_id_string),
                                item.get("index").and_then(json_i32),
                            ) {
                                push_unique_insertion(
                                    &mut entry.albums,
                                    ManifestInsertion { release_id, index },
                                );
                            }
                        }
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
                                if let Some(dur) = item.get("durationMs").and_then(json_u64_pos) {
                                    manifest.track_durations.entry(id.clone()).or_insert(dur);
                                }
                                let mut raw_url = tmpl.replace("%%", &id);
                                if let Some(ver) = item.get("v").and_then(json_id_string) {
                                    raw_url = append_version_query(&raw_url, &ver);
                                }
                                if let Some(url) =
                                    normalize_safe_manifest_url_for_origin(&raw_url, allowed_origin_ref)
                                {
                                    push_unique_url(&mut manifest.audio_urls, id, url);
                                }
                            }
                        }
                    }

                    if let Some(repl_obj) = storage.get("tracks").and_then(|v| v.as_object()) {
                        for (tid, repl) in repl_obj {
                            if let Some(dur) = repl.get("durationMs").and_then(json_u64_pos) {
                                manifest.track_durations.entry(tid.clone()).or_insert(dur);
                            }
                            let raw_val = json_id_string(repl)
                                .or_else(|| repl.get("url").and_then(json_id_string));
                            if let Some(raw) = raw_val {
                                let mut combined = if !raw.contains("://") {
                                    if let Some(tmpl) = url_template {
                                        tmpl.replace("%%", &raw)
                                    } else {
                                        raw
                                    }
                                } else {
                                    raw
                                };
                                if let Some(ver) = repl.get("v").and_then(json_id_string) {
                                    combined = append_version_query(&combined, &ver);
                                }
                                if let Some(resolved) =
                                    normalize_safe_manifest_url_for_origin(&combined, allowed_origin_ref)
                                {
                                    push_unique_url(&mut manifest.audio_urls, tid.clone(), resolved);
                                }
                            }
                        }
                    }
                }
            }
        }
        manifest.rebuild_indexes();
        return Ok(manifest);
    }

    if let Some(tracks_obj) = root.get("tracks").and_then(|v| v.as_object()) {
        for (tid, val) in tracks_obj {
            let raw_val =
                json_id_string(val).or_else(|| val.get("url").and_then(json_id_string));
            if let Some(raw) = raw_val
                && let Some(resolved) =
                    normalize_safe_manifest_url_for_origin(&raw, allowed_origin_ref)
            {
                push_unique_url(&mut manifest.audio_urls, tid.clone(), resolved);
            }
        }
        manifest.rebuild_indexes();
        return Ok(manifest);
    }

    Err(anyhow::anyhow!(
        "Неизвестный формат манифеста (ожидается list_v2.json или list.json)"
    ))
}

async fn read_response_text_bounded(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> anyhow::Result<String> {
    if let Some(len) = resp.content_length()
        && len > max_bytes as u64
    {
        anyhow::bail!("Ответ превышает лимит размера ({len} > {max_bytes} байт)");
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            anyhow::bail!("Ответ превышает лимит размера ({max_bytes} байт)");
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf).map_err(|e| anyhow::anyhow!("Некорректный UTF-8 ответа: {e}"))
}

fn build_safe_manifest_http_client(
    allowed_origin: Option<String>,
) -> Option<reqwest::Client> {
    crate::init_tls_crypto_provider();
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("too many redirects");
        }
        let next = attempt.url().as_str();
        let next_origin = extract_http_origin(next);
        let matched_origin = next_origin
            .as_deref()
            .filter(|o| allowed_origin.as_deref() == Some(*o));
        if normalize_safe_manifest_url_for_origin(next, matched_origin).is_none()
            && matched_origin.is_none()
        {
            return attempt.error("blocked redirect target");
        }
        attempt.follow()
    });
    reqwest::Client::builder()
        .redirect(policy)
        .timeout(Duration::from_secs(15))
        .build()
        .ok()
}

fn remote_safe_manifest_http_client() -> Option<&'static reqwest::Client> {
    static CLIENT: OnceLock<Option<reqwest::Client>> = OnceLock::new();
    CLIENT.get_or_init(|| build_safe_manifest_http_client(None)).as_ref()
}

/// Fetch and parse lyrics from a manifest lyrics URL (`.lrc` or plain text) with bounded reads.
/// Same-origin loopback URLs are allowed ONLY when listed in `allowed_loopback_origins`.
pub async fn fetch_manifest_lyrics_for_manifest(
    http: &reqwest::Client,
    track_id: &str,
    url: &str,
    allowed_loopback_origins: &HashSet<String>,
) -> Option<TrackLyrics> {
    let _ = http;
    let url_origin = extract_http_origin(url);
    let matched_loopback = url_origin
        .as_deref()
        .filter(|o| allowed_loopback_origins.contains(*o))
        .map(str::to_string);
    let safe_url = normalize_safe_manifest_url_for_origin(url, matched_loopback.as_deref())?;
    let resp = if let Some(origin) = matched_loopback {
        let client = build_safe_manifest_http_client(Some(origin))?;
        client
            .get(&safe_url)
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
    } else {
        let client = remote_safe_manifest_http_client()?;
        client
            .get(&safe_url)
            .timeout(Duration::from_secs(8))
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?
    };
    let text = read_response_text_bounded(resp, MAX_LYRICS_BYTES)
        .await
        .ok()?;
    let synced_lines = crate::library::parse_lrc_lines(&text);
    if !synced_lines.is_empty() {
        return Some(TrackLyrics {
            track_id: track_id.to_string(),
            synced: true,
            lines: synced_lines,
            writers: Vec::new(),
        });
    }
    let plain_lines: Vec<LyricLine> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| LyricLine {
            time_secs: 0.0,
            text: l.to_string(),
        })
        .collect();
    if plain_lines.is_empty() {
        None
    } else {
        Some(TrackLyrics {
            track_id: track_id.to_string(),
            synced: false,
            lines: plain_lines,
            writers: Vec::new(),
        })
    }
}

/// Fetch and parse lyrics from a remote manifest lyrics URL (strictly blocks loopback/SSRF).
pub async fn fetch_manifest_lyrics(
    http: &reqwest::Client,
    track_id: &str,
    url: &str,
) -> Option<TrackLyrics> {
    fetch_manifest_lyrics_for_manifest(http, track_id, url, &HashSet::new()).await
}

/// Load a `list_v2.json` replacement manifest from an HTTP(S) URL or local JSON file path.
pub async fn load_manifest(http: &reqwest::Client, url_or_path: &str) -> anyhow::Result<ReplacementManifest> {
    let src = url_or_path.trim();
    if src.is_empty() {
        return Ok(ReplacementManifest::default());
    }
    let raw = if src.starts_with("http://") || src.starts_with("https://") {
        let _ = http;
        let same_origin = extract_http_origin(src);
        let safe_http = build_safe_manifest_http_client(same_origin)
            .ok_or_else(|| anyhow::anyhow!("Не удалось инициализировать HTTP-клиент манифеста"))?;
        let resp = safe_http
            .get(src)
            .timeout(Duration::from_secs(15))
            .send()
            .await?
            .error_for_status()?;
        read_response_text_bounded(resp, MAX_MANIFEST_BYTES).await?
    } else {
        let path = if let Some(rest) = src.strip_prefix("~/") {
            dirs::home_dir()
                .map(|h| h.join(rest))
                .unwrap_or_else(|| PathBuf::from(src))
        } else {
            PathBuf::from(src)
        };
        let meta = tokio::fs::metadata(&path).await?;
        if meta.len() > MAX_MANIFEST_BYTES as u64 {
            anyhow::bail!(
                "Локальный манифест превышает лимит размера ({} > {MAX_MANIFEST_BYTES} байт)",
                meta.len()
            );
        }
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
    let found = match tokio::time::timeout(
        Duration::from_secs(4),
        cli.search(&query, "track", 0),
    )
    .await
    {
        Ok(Ok(resp)) => resp
            .tracks
            .into_iter()
            .flat_map(|bucket| bucket.results)
            .find(|candidate| is_explicit_twin(track, candidate)),
        Ok(Err(err)) => {
            tracing::debug!("uncensor search failed for track {}: {err}", track.id);
            return (track.clone(), None);
        }
        Err(_) => {
            tracing::debug!("uncensor search timed out for track {}", track.id);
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
        let decoded = decoded_storage.as_str();
        let bytes = decoded.as_bytes();
        // Strip single leading `/` on Windows drive-letter URIs like `file:///C:/Users/...`.
        if bytes.len() >= 3
            && bytes[0] == b'/'
            && bytes[1].is_ascii_alphabetic()
            && bytes[2] == b':'
            && (bytes.len() == 3 || bytes[3] == b'/' || bytes[3] == b'\\')
        {
            &decoded[1..]
        } else {
            decoded
        }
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
    let mut depth = 0usize;
    let mut open_idx = None;
    for (idx, ch) in s.char_indices().rev() {
        if ch == close {
            depth += 1;
        } else if ch == open {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                open_idx = Some(idx);
                break;
            }
        }
    }
    let open_idx = open_idx?;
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
        // Nested parenthetical suffix matches outer group without leaving unmatched '('.
        assert_eq!(base_title("Title (Live (Clean))"), "title");
        assert_eq!(
            base_title("Title (Live (Acoustic))"),
            "title (live (acoustic))"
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
        assert_eq!(
            normalize_local_path_input("file:///C:/Users/Test/Music/song.flac"),
            PathBuf::from("C:/Users/Test/Music/song.flac")
        );
        assert_eq!(
            normalize_local_path_input("file://localhost/c%3A/Users/Test/song.flac"),
            PathBuf::from("c:/Users/Test/song.flac")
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

    #[test]
    fn url_safety_and_synthetic_ids_validate_strictly() {
        assert!(is_synthetic_track_id("600000000000001"));
        assert!(is_synthetic_track_id("600000000000042:2000000001"));
        assert!(!is_synthetic_track_id("599999999999999"));
        assert!(!is_synthetic_track_id("yt:abc123"));
        assert!(!is_synthetic_track_id(""));

        assert!(is_synthetic_album_id("2000000000"));
        assert!(is_synthetic_album_id("2000000084"));
        assert!(!is_synthetic_album_id("1999999999"));
        assert!(!is_synthetic_album_id("yt:MPREb_123"));

        for bad in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/plain,hello",
            "http://localhost/list_v2.json",
            "https://sub.localhost/a.mp3",
            "http://127.0.0.1:8080/track.mp3",
            "http://127.0.0.1\\@evil.com/secret",
            "http://169.254.169.254\\@evil.com/latest/meta-data",
            "http://10.0.0.1/internal",
            "http://172.16.0.1/internal",
            "http://192.168.1.1/internal",
            "http://100.64.0.1/cgnat",
            "http://[fc00::1]/ula",
            "http://[::ffff:127.0.0.1]/mapped",
            "http://[::ffff:169.254.169.254]/mapped-meta",
            "http://255.255.255.255/bcast",
            "http://224.0.0.1/mcast",
            "http://0.0.0.0/track.mp3",
            "http://[::1]:9000/track.mp3",
            "http://169.254.169.254/latest/meta-data",
            "http://127.0.0.1:abc/track.mp3",
            "http://example.com:99999/track.mp3",
            "https://example.com/has space.mp3",
        ] {
            assert!(
                normalize_safe_manifest_url(bad).is_none(),
                "expected rejection for {bad}"
            );
        }
        assert!(normalize_cover_uri_for_origin("[::1]:8080/x", None).is_none());
        assert!(normalize_cover_uri_for_origin("127.0.0.1\\@evil.com/x", None).is_none());
        assert!(normalize_cover_uri_for_origin("127.0.0.1:abc/x", None).is_none());
        assert!(split_authority_host_port("127.0.0.1:abc").is_none());
        assert!(split_authority_host_port("example.com:").is_none());
        assert!(normalize_cover_uri_for_origin("avatars.yandex.net/get-music-content/1/abc/%%", None).is_some());

        for good in [
            "https://example.com/a.mp3",
            "cdn.example/tracks/%%",
            "https://hf.example/track?id=1",
            "http://mirror2.example/list_v2.json",
        ] {
            assert!(
                normalize_safe_manifest_url(good).is_some(),
                "expected acceptance for {good}"
            );
        }
    }

    #[test]
    fn parse_full_fkcensor_list_v2_manifest_and_merge_priority() {
        let json = r#"{
            "sources": [{
                "tracksStorages": [{
                    "urlTemplate": "cdn.example/tracks/%%",
                    "trackIds": [
                        { "id": 600000000000001, "durationMs": 185000, "v": 2 },
                        "25168291"
                    ],
                    "tracks": {
                        "700": { "url": "https://cdn.example/700.mp3?sig=1", "durationMs": 210000, "v": 3 },
                        "999": "http://127.0.0.1/evil.mp3"
                    }
                }],
                "tracks": {
                    "600000000000001": {
                        "title": "Запрещённый Трек",
                        "artists": [{ "id": 42, "name": "Тестовый Артист" }],
                        "durationMs": 185000,
                        "__fckCensor": {
                            "lyrics": "https://cdn.example/lyrics/600000000000001.lrc?v=1",
                            "insertionIndex": 0
                        }
                    },
                    "600000000000002": {
                        "title": "Midnight Echo",
                        "artists": [{ "id": 42, "name": "Тестовый Артист" }],
                        "__fckCensor": {
                            "lyrics": "https://cdn.example/lyrics/2.txt",
                            "insertionIndex": -1
                        }
                    },
                    "25168291": {
                        "title": "Revived Track",
                        "artists": [{ "id": 42, "name": "Тестовый Артист" }],
                        "__fckCensor": {
                            "lyrics": "file:///etc/passwd"
                        }
                    }
                },
                "albums": {
                    "2000000001": {
                        "title": "Синтетический Альбом",
                        "artists": [{ "id": 42, "name": "Тестовый Артист" }],
                        "coverUri": "avatars.yandex.net/get-music-content/1/abc/%%",
                        "releaseDate": "2023-05-10T00:00:00+00:00",
                        "volumes": [[{ "id": 600000000000001 }, 25168291]],
                        "__fckCensor": {
                            "insertionIndex": 0,
                            "replaceArtistsInAlbumVolumes": true
                        }
                    },
                    "1000": {
                        "title": "Частичный Альбом",
                        "artists": [{ "id": 42, "name": "Тестовый Артист" }],
                        "releaseDate": "2021-01-01",
                        "volumes": [["10", "600000000000002"]],
                        "__fckCensor": {
                            "replaceArtistsInAlbumVolumes": true
                        }
                    }
                },
                "artists": {
                    "42": {
                        "__fckCensor": {
                            "popular": [600000000000002, 25168291]
                        }
                    }
                },
                "artistsInsertions": {
                    "42": {
                        "tracks": [{ "index": 1, "releaseId": "25168291" }],
                        "albums": [{ "index": -1, "releaseId": "1000" }]
                    }
                }
            }]
        }"#;

        let mut m =
            parse_list_v2_manifest(json, "https://example.com/list_v2.json".into()).unwrap();
        assert_eq!(m.restored_album_count(), 2);
        assert_eq!(m.restored_lyrics_count(), 2);
        assert!(!m.audio_urls.contains_key("999"));
        assert_eq!(
            m.audio_urls.get("600000000000001").map(Vec::as_slice),
            Some(&["https://cdn.example/tracks/600000000000001?v=2".to_string()][..])
        );
        assert_eq!(
            m.audio_urls.get("700").map(Vec::as_slice),
            Some(&["https://cdn.example/700.mp3?sig=1&v=3".to_string()][..])
        );
        assert_eq!(m.duration_ms_for("600000000000001"), Some(185_000));
        assert_eq!(
            m.lyrics_url_for("600000000000001"),
            Some("https://cdn.example/lyrics/600000000000001.lrc?v=1")
        );
        assert!(m.lyrics_url_for("25168291").is_none());

        // Merge priority keeps first manifest metadata intact
        let secondary = parse_list_v2_manifest(
            r#"{
                "sources": [{
                    "tracks": {
                        "600000000000001": {
                            "title": "Перезаписанное Название",
                            "durationMs": 999999
                        }
                    }
                }]
            }"#,
            "https://mirror2.example/list_v2.json".into(),
        )
        .unwrap();
        m.merge_from(secondary);
        assert_eq!(
            m.track_overrides["600000000000001"].title.as_deref(),
            Some("Запрещённый Трек")
        );
        assert_eq!(m.duration_ms_for("600000000000001"), Some(185_000));

        // apply_track_override: revival + lyrics_info + album cover inheritance
        let mut revived = Track {
            id: "600000000000001".into(),
            available: false,
            error: Some("no-rights".into()),
            ..Default::default()
        };
        m.apply_track_override(&mut revived);
        assert!(revived.available);
        assert!(revived.error.is_none());
        assert_eq!(revived.title, "Запрещённый Трек");
        assert_eq!(revived.duration_ms, 185_000);
        assert_eq!(
            revived.lyrics_info,
            Some(LyricsInfo {
                has_available_sync_lyrics: true,
                has_available_text_lyrics: true,
            })
        );
        assert_eq!(revived.albums.len(), 1);
        assert_eq!(revived.albums[0].id, "2000000001");
        assert_eq!(
            revived.cover_uri.as_deref(),
            Some("avatars.yandex.net/get-music-content/1/abc/%%")
        );

        // Synthetic album reconstruction
        let synth_alb = m.build_album_with_tracks("2000000001", &HashMap::new()).unwrap();
        assert_eq!(synth_alb.title, "Синтетический Альбом");
        assert_eq!(synth_alb.year, Some(2023));
        assert_eq!(synth_alb.all_tracks().len(), 2);

        // Partial album reconstruction with fetched YM track & replace_artists_in_volumes
        let existing_ym = make_track("10", "Existing", "99", "Old Artist", 120_000, true, None);
        let stub = AlbumWithTracks {
            id: "1000".into(),
            title: "Old Title".into(),
            volumes: vec![vec![]],
            ..Default::default()
        };
        let mut fetched = HashMap::new();
        fetched.insert("10".into(), existing_ym);
        let patched = m.patch_album_with_tracks(stub, &fetched);
        assert_eq!(patched.title, "Частичный Альбом");
        assert_eq!(patched.volumes[0].len(), 2);
        assert_eq!(patched.volumes[0][0].id, "10");
        assert_eq!(patched.volumes[0][0].artists[0].name, "Тестовый Артист");
        assert_eq!(patched.volumes[0][1].id, "600000000000002");

        // Artist discography restoration: positive/negative indexes + popular + fallback
        let mut brief = ArtistBriefInfo {
            artist: Artist {
                id: "42".into(),
                name: "Тестовый Артист".into(),
                ..Default::default()
            },
            albums: vec![Album {
                id: "existing-alb".into(),
                title: "Существующий".into(),
                year: Some(2020),
                ..Default::default()
            }],
            popular_tracks: vec![make_track("base-t", "Base", "42", "Тестовый Артист", 100_000, true, None)],
            albums_pager: Some(noctune_api::Pager {
                page: 0,
                per_page: 20,
                total: 1,
            }),
            ..Default::default()
        };
        m.apply_artist_restoration(&mut brief, &HashMap::new(), &HashMap::new());
        assert_eq!(brief.albums.len(), 3);
        assert_eq!(brief.albums[0].id, "2000000001"); // index 0
        assert_eq!(brief.albums[1].id, "existing-alb");
        assert_eq!(brief.albums[2].id, "1000"); // index -1
        assert!(!brief.last_releases.is_empty());
        assert_eq!(brief.albums_pager.as_ref().unwrap().total, 3);
        // Insertion index 0 places 600000000000001 first, followed by popular order [600000000000002, 25168291]
        assert_eq!(brief.popular_tracks[0].id, "600000000000001");
        assert_eq!(brief.popular_tracks[1].id, "600000000000002");
        assert_eq!(brief.popular_tracks[2].id, "25168291");
        assert_eq!(brief.popular_tracks[3].id, "base-t");

        // Cyrillic & Latin search_restored
        let (tr_ru, alb_ru) = m.search_restored("запрещённый", 10, 10);
        assert_eq!(tr_ru.len(), 1);
        assert_eq!(tr_ru[0].id, "600000000000001");
        assert!(alb_ru.is_empty());

        let (tr_en, _) = m.search_restored("midnight echo", 10, 10);
        assert_eq!(tr_en.len(), 1);
        assert_eq!(tr_en[0].id, "600000000000002");

        let (_, alb_found) = m.search_restored("синтетический альбом", 10, 10);
        assert_eq!(alb_found.len(), 1);
        assert_eq!(alb_found[0].id, "2000000001");
    }

    #[test]
    fn loopback_urls_allowed_only_for_exact_same_origin() {
        let json = r#"{
            "sources": [{
                "tracksStorages": [{
                    "urlTemplate": "http://127.0.0.1:8080/audio/%%.wav",
                    "trackIds": [1],
                    "tracks": {
                        "2": "http://127.0.0.1:17834/now-playing",
                        "3": "http://169.254.169.254/meta"
                    }
                }]
            }]
        }"#;

        // Remote manifest rejects all loopback/link-local
        let remote = parse_list_v2_manifest(json, "https://example.com/list_v2.json".into()).unwrap();
        assert!(remote.audio_urls.is_empty());
        assert!(remote.allowed_loopback_origins.is_empty());

        // Local file manifest rejects all loopback/link-local
        let local_file = parse_list_v2_manifest(json, "/tmp/list_v2.json".into()).unwrap();
        assert!(local_file.audio_urls.is_empty());
        assert!(local_file.allowed_loopback_origins.is_empty());

        // Loopback manifest allows exact same scheme+host+port ONLY
        let loopback = parse_list_v2_manifest(json, "http://127.0.0.1:8080/list_v2.json".into()).unwrap();
        assert_eq!(
            loopback.audio_urls.get("1").map(Vec::as_slice),
            Some(&["http://127.0.0.1:8080/audio/1.wav".to_string()][..])
        );
        assert!(!loopback.audio_urls.contains_key("2"));
        assert!(!loopback.audio_urls.contains_key("3"));
        assert!(loopback
            .allowed_loopback_origins
            .contains("http://127.0.0.1:8080"));
    }

    #[test]
    fn artist_restoration_fetches_and_prefers_real_ym_metadata_over_storage_stub() {
        let json = r#"{
            "sources": [{
                "tracksStorages": [{
                    "urlTemplate": "https://cdn.example/tracks/%%.mp3",
                    "trackIds": [12345]
                }],
                "artists": {
                    "42": {
                        "__fckCensor": {
                            "popular": [12345]
                        }
                    }
                }
            }]
        }"#;
        let m = parse_list_v2_manifest(json, "https://example.com/list_v2.json".into()).unwrap();
        let (_, missing_tracks) = m.collect_artist_missing_ym_ids("42", &HashSet::new(), &HashSet::new());
        assert_eq!(missing_tracks, vec!["12345".to_string()]);

        let mut fetched = HashMap::new();
        fetched.insert(
            "12345".to_string(),
            make_track("12345", "Real Song Title", "42", "Artist", 210_000, false, None),
        );
        let mut brief = ArtistBriefInfo {
            artist: Artist {
                id: "42".into(),
                name: "Artist".into(),
                ..Default::default()
            },
            ..Default::default()
        };
        m.apply_artist_restoration(&mut brief, &HashMap::new(), &fetched);
        assert_eq!(brief.popular_tracks.len(), 1);
        assert_eq!(brief.popular_tracks[0].title, "Real Song Title");
        assert!(brief.popular_tracks[0].available);
    }

    #[tokio::test]
    #[ignore = "live network smoke test against real FkCensorData list_v2.json"]
    async fn live_fkcensor_manifest_parses_all_sections() {
        let http = reqwest::Client::new();
        let m = load_manifest(&http, KNOWN_UNCENSOR_MANIFESTS[0].url)
            .await
            .unwrap();
        let tracks = m.unique_track_count();
        let titled_albums = m.restored_album_count();
        let total_albums = m.album_overrides.len();
        let lyrics = m.restored_lyrics_count();
        let sample_album = m.build_album_with_tracks("2000000001", &HashMap::new());
        let (stry_tracks, stry_albums) = m.search_restored("Стрыкало", 5, 5);
        println!(
            "FkCensorData: tracks={tracks}, total_albums={total_albums} (titled={titled_albums}), lyrics={lyrics}, sample_2000000001={:?}, search(Стрыкало)=({} tracks, {} albums)",
            sample_album.as_ref().map(|a| (&a.title, a.all_tracks().len())),
            stry_tracks.len(),
            stry_albums.len()
        );
        assert!(tracks > 3000, "expected >3000 tracks, got {tracks}");
        assert!(total_albums > 80, "expected >80 total album overrides, got {total_albums}");
        assert!(titled_albums >= 30, "expected >=30 titled albums, got {titled_albums}");
        assert!(lyrics > 1500, "expected >1500 lyrics, got {lyrics}");
    }
}
