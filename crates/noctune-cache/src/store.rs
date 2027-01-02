use crate::settings::{cache_dir, data_dir};
use anyhow::Result;
use chrono::Utc;
use parking_lot::{Mutex, RwLock};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use noctune_api::{Album, Artist, Playlist, Track};

const KV_RESTORED_LIKED_TRACKS: &str = "restored_liked_tracks_json";
const KV_RESTORED_LIKED_ALBUMS: &str = "restored_liked_albums_json";

#[derive(Debug, Clone)]
pub struct OfflineEntry {
    pub track_id: String,
    pub file_path: PathBuf,
    pub codec: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PlayEventRecord {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub duration_secs: f64,
    pub played_secs: f64,
    pub skipped: bool,
    pub bpm: Option<f32>,
    pub played_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CanonicalLinkKind {
    Fallback,
    Uncut,
    Manual,
    Version,
}

impl CanonicalLinkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fallback => "fallback",
            Self::Uncut => "uncut",
            Self::Manual => "manual",
            Self::Version => "version",
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "fallback" => Some(Self::Fallback),
            "uncut" => Some(Self::Uncut),
            "manual" => Some(Self::Manual),
            "version" => Some(Self::Version),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanonicalTrackLink {
    pub ym_track_id: String,
    pub yt_video_id: String,
    pub isrc: Option<String>,
    pub norm_artist: String,
    pub norm_title: String,
    pub ym_duration_ms: u64,
    pub yt_duration_ms: u64,
    pub link_kind: CanonicalLinkKind,
    pub yt_codec: Option<String>,
    pub yt_bitrate_kbps: Option<u32>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HybridPlaylistRecord {
    pub id: String,
    #[serde(default)]
    pub kind: u64,
    pub title: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub cover_url: Option<String>,
    #[serde(default)]
    pub source_yt_playlist_id: Option<String>,
    #[serde(default)]
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub updated_at: i64,
}

impl HybridPlaylistRecord {
    pub fn to_playlist(&self) -> Playlist {
        let kind = if self.kind > 0 {
            self.kind
        } else {
            fnv1a_64_nonzero(&self.id)
        };
        Playlist {
            uid: 0,
            kind,
            title: self.title.clone(),
            description: self.description.clone(),
            track_count: self.tracks.len() as u32,
            revision: self.updated_at,
            visibility: Some("private".to_string()),
            cover: self.cover_url.as_ref().map(|u| noctune_api::Cover {
                uri: Some(u.clone()),
                items_uri: Vec::new(),
            }),
            og_image: self.cover_url.clone(),
            owner: Some(noctune_api::PlaylistOwner {
                uid: 0,
                login: String::new(),
                name: Some("Гибридный плейлист".to_string()),
            }),
            tracks: self
                .tracks
                .iter()
                .map(|t| noctune_api::PlaylistTrackEntry {
                    id: t.id.clone(),
                    track: Some(t.clone()),
                })
                .collect(),
        }
    }
}

pub fn fnv1a_64_nonzero(id: &str) -> u64 {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    let mut hash = FNV_OFFSET;
    for &b in id.as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    // Keep within positive signed 64-bit integer range (1..=i64::MAX) for lossless SQLite INTEGER storage.
    let masked = hash & 0x7fff_ffff_ffff_ffff;
    if masked == 0 { 1 } else { masked }
}

pub struct CacheStore {
    conn: Mutex<Connection>,
    covers_dir: PathBuf,
    offline_dir: PathBuf,
    http: reqwest::Client,
    /// In-memory O(1) index of 24-char hex stems currently materialized in `covers_dir`.
    cover_index: RwLock<HashSet<String>>,
}

impl CacheStore {
    fn init_schema(conn: &Connection) -> Result<()> {
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             PRAGMA cache_size=-1024;
             PRAGMA mmap_size=0;
             PRAGMA temp_store=MEMORY;
             PRAGMA wal_autocheckpoint=100;
             CREATE TABLE IF NOT EXISTS kv_meta (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS tracks (
                 id TEXT PRIMARY KEY,
                 json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS liked_tracks (
                 pos INTEGER PRIMARY KEY,
                 track_id TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS playlists (
                 owner_uid INTEGER NOT NULL,
                 kind INTEGER NOT NULL,
                 json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL,
                 PRIMARY KEY (owner_uid, kind)
             );
             CREATE TABLE IF NOT EXISTS history (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 track_id TEXT NOT NULL,
                 played_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS offline_tracks (
                 track_id TEXT PRIMARY KEY,
                 file_path TEXT NOT NULL,
                 codec TEXT NOT NULL,
                 size_bytes INTEGER NOT NULL,
                 downloaded_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS play_events (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 track_id TEXT NOT NULL,
                 title TEXT NOT NULL,
                 artist TEXT NOT NULL,
                 duration_secs REAL NOT NULL,
                 played_secs REAL NOT NULL,
                 skipped INTEGER NOT NULL,
                 bpm REAL,
                 played_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_play_events_played_at
                 ON play_events (played_at DESC);
             CREATE INDEX IF NOT EXISTS idx_play_events_track_played_at
                 ON play_events (track_id, played_at);
             CREATE TABLE IF NOT EXISTS track_tags (
                 track_id TEXT NOT NULL,
                 tag TEXT NOT NULL,
                 PRIMARY KEY (track_id, tag)
             );
             CREATE TABLE IF NOT EXISTS track_ratings (
                 track_id TEXT PRIMARY KEY,
                 rating INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS canonical_track_links (
                 ym_track_id TEXT NOT NULL,
                 yt_video_id TEXT NOT NULL,
                 isrc TEXT,
                 norm_artist TEXT NOT NULL,
                 norm_title TEXT NOT NULL,
                 ym_duration_ms INTEGER NOT NULL DEFAULT 0,
                 yt_duration_ms INTEGER NOT NULL DEFAULT 0,
                 link_kind TEXT NOT NULL DEFAULT 'fallback',
                 yt_codec TEXT,
                 yt_bitrate_kbps INTEGER,
                 updated_at INTEGER NOT NULL,
                 PRIMARY KEY (ym_track_id, link_kind)
             );
             CREATE INDEX IF NOT EXISTS idx_canonical_links_yt
                 ON canonical_track_links (yt_video_id);
             CREATE INDEX IF NOT EXISTS idx_canonical_links_isrc
                 ON canonical_track_links (isrc);
             CREATE TABLE IF NOT EXISTS hybrid_playlists (
                 id TEXT PRIMARY KEY,
                 kind INTEGER NOT NULL UNIQUE,
                 title TEXT NOT NULL,
                 description TEXT,
                 cover_url TEXT,
                 source_yt_playlist_id TEXT,
                 tracks_json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS yt_liked_tracks (
                 track_id TEXT PRIMARY KEY,
                 position INTEGER NOT NULL,
                 json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS yt_liked_albums (
                 album_id TEXT PRIMARY KEY,
                 json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS yt_liked_artists (
                 artist_id TEXT PRIMARY KEY,
                 json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS yt_saved_playlists (
                 playlist_id TEXT PRIMARY KEY,
                 kind INTEGER NOT NULL,
                 json TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_yt_saved_playlists_kind
                 ON yt_saved_playlists (kind);",
        )?;
        Ok(())
    }

    pub fn open() -> Result<Self> {
        let ddir = data_dir();
        let cdir = cache_dir().join("covers");
        let odir = ddir.join("offline");
        std::fs::create_dir_all(&ddir)?;
        std::fs::create_dir_all(&cdir)?;
        std::fs::create_dir_all(&odir)?;

        let db_path = ddir.join("library.db");
        let conn = Connection::open(db_path)?;
        Self::init_schema(&conn)?;

        noctune_api::init_tls_crypto_provider();
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(12))
            .build()?;

        let cover_index = scan_cover_index(&cdir);

        Ok(Self {
            conn: Mutex::new(conn),
            covers_dir: cdir,
            offline_dir: odir,
            http,
            cover_index: RwLock::new(cover_index),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_schema(&conn)?;

        noctune_api::init_tls_crypto_provider();
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(12))
            .build()?;

        Ok(Self {
            conn: Mutex::new(conn),
            covers_dir: PathBuf::new(),
            offline_dir: PathBuf::new(),
            http,
            cover_index: RwLock::new(HashSet::new()),
        })
    }

    pub fn offline_dir(&self) -> &PathBuf {
        &self.offline_dir
    }

    pub fn trim_memory(&self) {
        let conn = self.conn.lock();
        let _ = conn.execute_batch(
            "PRAGMA shrink_memory;
             PRAGMA wal_checkpoint(PASSIVE);",
        );
    }

    pub fn get_meta(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock();
        conn.query_row("SELECT value FROM kv_meta WHERE key = ?1", [key], |r| r.get(0))
            .ok()
    }

    pub fn get_track(&self, id: &str) -> Option<Track> {
        let conn = self.conn.lock();
        conn.query_row("SELECT json FROM tracks WHERE id = ?1", [id], |r| {
            r.get::<_, String>(0)
        })
        .ok()
        .and_then(|json| serde_json::from_str::<Track>(&json).ok())
    }

    pub fn upsert_tracks(&self, tracks: &[Track]) -> Result<()> {
        let now = Utc::now().timestamp();
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO tracks (id, json, updated_at) VALUES (?1, ?2, ?3)",
            )?;
            for t in tracks {
                if let Ok(j) = serde_json::to_string(t) {
                    stmt.execute(params![t.id, j, now])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn save_liked_tracks(&self, revision: i64, tracks: &[Track]) -> Result<()> {
        self.upsert_tracks(tracks)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM liked_tracks", [])?;
        {
            let mut stmt =
                tx.prepare("INSERT INTO liked_tracks (pos, track_id) VALUES (?1, ?2)")?;
            for (idx, t) in tracks.iter().enumerate() {
                stmt.execute(params![idx as i64, t.id])?;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO kv_meta (key, value) VALUES ('likes_revision', ?1)",
            params![revision.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn load_liked_tracks(&self) -> (i64, Vec<Track>) {
        let rev = self
            .get_meta("likes_revision")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let conn = self.conn.lock();
        let mut out = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT t.json FROM liked_tracks l JOIN tracks t ON l.track_id = t.id ORDER BY l.pos ASC",
        )
            && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for json in rows.flatten() {
                    if let Ok(t) = serde_json::from_str::<Track>(&json) {
                        out.push(t);
                    }
                }
            }
        (rev, out)
    }

    pub fn load_yt_liked_tracks(&self) -> Vec<Track> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        if let Ok(mut stmt) =
            conn.prepare("SELECT json FROM yt_liked_tracks ORDER BY position ASC")
            && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
        {
            for json in rows.flatten() {
                if let Ok(t) = serde_json::from_str::<Track>(&json) {
                    out.push(t);
                }
            }
        }
        out
    }

    pub fn save_yt_liked_tracks(&self, tracks: &[Track]) -> Result<()> {
        let now = Utc::now().timestamp();
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM yt_liked_tracks", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO yt_liked_tracks (track_id, position, json, updated_at)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for (idx, t) in tracks.iter().enumerate() {
                if t.id.trim().is_empty() {
                    continue;
                }
                let j = serde_json::to_string(t)?;
                stmt.execute(params![t.id, idx as i64, j, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_yt_liked_albums(&self) -> Vec<Album> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        if let Ok(mut stmt) =
            conn.prepare("SELECT json FROM yt_liked_albums ORDER BY updated_at DESC, rowid ASC")
            && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
        {
            for json in rows.flatten() {
                if let Ok(alb) = serde_json::from_str::<Album>(&json) {
                    out.push(alb);
                }
            }
        }
        out
    }

    pub fn save_yt_liked_albums(&self, albums: &[Album]) -> Result<()> {
        let now = Utc::now().timestamp();
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM yt_liked_albums", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO yt_liked_albums (album_id, json, updated_at)
                 VALUES (?1, ?2, ?3)",
            )?;
            for alb in albums {
                if alb.id.trim().is_empty() {
                    continue;
                }
                let j = serde_json::to_string(alb)?;
                stmt.execute(params![alb.id, j, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_yt_liked_album(&self, album: &Album) -> Result<()> {
        if album.id.trim().is_empty() {
            anyhow::bail!("yt liked album id cannot be empty");
        }
        let now = Utc::now().timestamp();
        let j = serde_json::to_string(album)?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO yt_liked_albums (album_id, json, updated_at)
             VALUES (?1, ?2, ?3)",
            params![album.id, j, now],
        )?;
        Ok(())
    }

    pub fn delete_yt_liked_album(&self, album_id: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute("DELETE FROM yt_liked_albums WHERE album_id = ?1", [album_id])?;
        Ok(())
    }

    pub fn load_restored_liked_tracks(&self) -> Vec<Track> {
        self.get_meta(KV_RESTORED_LIKED_TRACKS)
            .and_then(|json| serde_json::from_str::<Vec<Track>>(&json).ok())
            .unwrap_or_default()
    }

    pub fn save_restored_liked_tracks(&self, tracks: &[Track]) -> Result<()> {
        let json = serde_json::to_string(tracks)?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO kv_meta (key, value) VALUES (?1, ?2)",
            params![KV_RESTORED_LIKED_TRACKS, json],
        )?;
        Ok(())
    }

    pub fn load_restored_liked_albums(&self) -> Vec<Album> {
        self.get_meta(KV_RESTORED_LIKED_ALBUMS)
            .and_then(|json| serde_json::from_str::<Vec<Album>>(&json).ok())
            .unwrap_or_default()
    }

    pub fn save_restored_liked_albums(&self, albums: &[Album]) -> Result<()> {
        let json = serde_json::to_string(albums)?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO kv_meta (key, value) VALUES (?1, ?2)",
            params![KV_RESTORED_LIKED_ALBUMS, json],
        )?;
        Ok(())
    }

    pub fn load_yt_liked_artists(&self) -> Vec<Artist> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        if let Ok(mut stmt) =
            conn.prepare("SELECT json FROM yt_liked_artists ORDER BY updated_at DESC, rowid ASC")
            && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
        {
            for json in rows.flatten() {
                if let Ok(art) = serde_json::from_str::<Artist>(&json) {
                    out.push(art);
                }
            }
        }
        out
    }

    pub fn save_yt_liked_artists(&self, artists: &[Artist]) -> Result<()> {
        let now = Utc::now().timestamp();
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM yt_liked_artists", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO yt_liked_artists (artist_id, json, updated_at)
                 VALUES (?1, ?2, ?3)",
            )?;
            for art in artists {
                if art.id.trim().is_empty() {
                    continue;
                }
                let j = serde_json::to_string(art)?;
                stmt.execute(params![art.id, j, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_yt_liked_artist(&self, artist: &Artist) -> Result<()> {
        if artist.id.trim().is_empty() {
            anyhow::bail!("yt liked artist id cannot be empty");
        }
        let now = Utc::now().timestamp();
        let j = serde_json::to_string(artist)?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO yt_liked_artists (artist_id, json, updated_at)
             VALUES (?1, ?2, ?3)",
            params![artist.id, j, now],
        )?;
        Ok(())
    }

    pub fn delete_yt_liked_artist(&self, artist_id: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM yt_liked_artists WHERE artist_id = ?1",
            [artist_id],
        )?;
        Ok(())
    }

    pub fn load_yt_saved_playlists(&self) -> Vec<Playlist> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT json FROM yt_saved_playlists ORDER BY updated_at DESC, rowid ASC",
        ) && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
        {
            for json in rows.flatten() {
                if let Ok(pl) = serde_json::from_str::<Playlist>(&json) {
                    out.push(pl);
                }
            }
        }
        out
    }

    pub fn upsert_yt_saved_playlist(&self, playlist_id: &str, pl: &Playlist) -> Result<()> {
        if playlist_id.trim().is_empty() {
            anyhow::bail!("yt saved playlist id cannot be empty");
        }
        let now = Utc::now().timestamp();
        let j = serde_json::to_string(pl)?;
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO yt_saved_playlists (playlist_id, kind, json, updated_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![playlist_id, pl.kind as i64, j, now],
        )?;
        Ok(())
    }

    pub fn delete_yt_saved_playlist_by_kind(&self, kind: u64) -> Result<bool> {
        let conn = self.conn.lock();
        let affected = conn.execute(
            "DELETE FROM yt_saved_playlists WHERE kind = ?1",
            [kind as i64],
        )?;
        Ok(affected > 0)
    }

    pub fn save_playlists(&self, playlists: &[Playlist]) -> Result<()> {
        let now = Utc::now().timestamp();
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM playlists", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO playlists (owner_uid, kind, json, updated_at) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for p in playlists {
                if let Ok(j) = serde_json::to_string(p) {
                    stmt.execute(params![p.owner_uid() as i64, p.kind as i64, j, now])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_playlists(&self) -> Vec<Playlist> {
        let mut out = Vec::new();
        let mut seen_keys: HashSet<(u64, u64)> = HashSet::new();
        {
            let conn = self.conn.lock();
            if let Ok(mut stmt) = conn.prepare("SELECT json FROM playlists ORDER BY rowid ASC")
                && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
            {
                for json in rows.flatten() {
                    if let Ok(p) = serde_json::from_str::<Playlist>(&json) {
                        seen_keys.insert((p.owner_uid(), p.kind));
                        out.push(p);
                    }
                }
            }
        }
        for rec in self.load_hybrid_playlists() {
            let pl = rec.to_playlist();
            if seen_keys.insert((pl.owner_uid(), pl.kind)) {
                out.push(pl);
            }
        }
        out
    }

    pub fn save_hybrid_playlist(&self, record: &HybridPlaylistRecord) -> Result<HybridPlaylistRecord> {
        if record.id.trim().is_empty() {
            anyhow::bail!("hybrid playlist id cannot be empty");
        }
        let now = if record.updated_at > 0 {
            record.updated_at
        } else {
            Utc::now().timestamp()
        };
        let tracks_json = serde_json::to_string(&record.tracks)?;
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;

        if !record.tracks.is_empty() {
            let mut stmt = tx.prepare(
                "INSERT OR REPLACE INTO tracks (id, json, updated_at) VALUES (?1, ?2, ?3)",
            )?;
            for t in &record.tracks {
                if let Ok(j) = serde_json::to_string(t) {
                    stmt.execute(params![t.id, j, now])?;
                }
            }
        }

        // Preserve existing kind for an already-stored hybrid playlist ID unless a non-zero
        // collision-free kind was explicitly provided.
        let existing_kind: Option<u64> = match tx.query_row(
            "SELECT kind FROM hybrid_playlists WHERE id = ?1",
            [&record.id],
            |r| r.get::<_, i64>(0),
        ) {
            Ok(k) => u64::try_from(k).ok().filter(|&k| k > 0),
            Err(rusqlite::Error::QueryReturnedNoRows) => None,
            Err(err) => return Err(err.into()),
        };

        let mut candidate = if record.kind > 0 && record.kind <= i64::MAX as u64 {
            record.kind
        } else if let Some(k) = existing_kind {
            k
        } else {
            fnv1a_64_nonzero(&record.id)
        };

        loop {
            let collides: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM hybrid_playlists WHERE kind = ?1 AND id != ?2)",
                    params![candidate as i64, record.id],
                    |r| r.get::<_, i64>(0),
                )
                .map(|v| v != 0)?;
            if !collides {
                break;
            }
            candidate = if candidate >= i64::MAX as u64 {
                1
            } else {
                candidate + 1
            };
        }

        tx.execute(
            "INSERT INTO hybrid_playlists
             (id, kind, title, description, cover_url, source_yt_playlist_id, tracks_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET
                 kind = excluded.kind,
                 title = excluded.title,
                 description = excluded.description,
                 cover_url = excluded.cover_url,
                 source_yt_playlist_id = excluded.source_yt_playlist_id,
                 tracks_json = excluded.tracks_json,
                 updated_at = excluded.updated_at",
            params![
                record.id,
                candidate as i64,
                record.title,
                record.description,
                record.cover_url,
                record.source_yt_playlist_id,
                tracks_json,
                now
            ],
        )?;
        tx.commit()?;

        Ok(HybridPlaylistRecord {
            id: record.id.clone(),
            kind: candidate,
            title: record.title.clone(),
            description: record.description.clone(),
            cover_url: record.cover_url.clone(),
            source_yt_playlist_id: record.source_yt_playlist_id.clone(),
            tracks: record.tracks.clone(),
            updated_at: now,
        })
    }

    pub fn get_hybrid_playlist(&self, id: &str) -> Option<HybridPlaylistRecord> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, kind, title, description, cover_url, source_yt_playlist_id, tracks_json, updated_at
             FROM hybrid_playlists WHERE id = ?1",
            [id],
            row_to_hybrid_playlist,
        )
        .ok()
    }

    pub fn get_hybrid_playlist_by_kind(&self, kind: u64) -> Option<HybridPlaylistRecord> {
        let Ok(kind_i64) = i64::try_from(kind) else {
            return None;
        };
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT id, kind, title, description, cover_url, source_yt_playlist_id, tracks_json, updated_at
             FROM hybrid_playlists WHERE kind = ?1",
            [kind_i64],
            row_to_hybrid_playlist,
        )
        .ok()
    }

    pub fn load_hybrid_playlists(&self) -> Vec<HybridPlaylistRecord> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT id, kind, title, description, cover_url, source_yt_playlist_id, tracks_json, updated_at
             FROM hybrid_playlists ORDER BY updated_at DESC, rowid DESC",
        ) && let Ok(rows) = stmt.query_map([], row_to_hybrid_playlist)
        {
            for res in rows {
                match res {
                    Ok(rec) => out.push(rec),
                    Err(err) => tracing::warn!("Skipping unreadable hybrid playlist row: {err}"),
                }
            }
        }
        out
    }

    pub fn add_track_to_hybrid_playlist(
        &self,
        id: &str,
        track: Track,
    ) -> Result<HybridPlaylistRecord> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut rec = match tx.query_row(
            "SELECT id, kind, title, description, cover_url, source_yt_playlist_id, tracks_json, updated_at
             FROM hybrid_playlists WHERE id = ?1",
            [id],
            row_to_hybrid_playlist,
        ) {
            Ok(rec) => rec,
            Err(rusqlite::Error::QueryReturnedNoRows) => {
                anyhow::bail!("hybrid playlist not found: {id}");
            }
            Err(err) => return Err(err.into()),
        };
        let now = Utc::now().timestamp();
        let track_json = serde_json::to_string(&track)?;
        tx.execute(
            "INSERT OR REPLACE INTO tracks (id, json, updated_at) VALUES (?1, ?2, ?3)",
            params![track.id, track_json, now],
        )?;
        if !rec.tracks.iter().any(|t| t.id == track.id) {
            rec.tracks.push(track);
        }
        rec.updated_at = now;
        let tracks_json = serde_json::to_string(&rec.tracks)?;
        tx.execute(
            "UPDATE hybrid_playlists SET tracks_json = ?1, updated_at = ?2 WHERE id = ?3",
            params![tracks_json, now, rec.id],
        )?;
        tx.commit()?;
        Ok(rec)
    }

    pub fn delete_hybrid_playlist(&self, id: &str) -> Result<bool> {
        let conn = self.conn.lock();
        let affected = conn.execute("DELETE FROM hybrid_playlists WHERE id = ?1", [id])?;
        Ok(affected > 0)
    }

    pub fn upsert_canonical_link(&self, link: &CanonicalTrackLink) -> Result<()> {
        let conn = self.conn.lock();
        let updated_at = if link.updated_at > 0 {
            link.updated_at
        } else {
            Utc::now().timestamp()
        };
        conn.execute(
            "INSERT OR REPLACE INTO canonical_track_links
             (ym_track_id, yt_video_id, isrc, norm_artist, norm_title, ym_duration_ms, yt_duration_ms, link_kind, yt_codec, yt_bitrate_kbps, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                link.ym_track_id,
                link.yt_video_id,
                link.isrc,
                link.norm_artist,
                link.norm_title,
                link.ym_duration_ms as i64,
                link.yt_duration_ms as i64,
                link.link_kind.as_str(),
                link.yt_codec,
                link.yt_bitrate_kbps.map(i64::from),
                updated_at
            ],
        )?;
        Ok(())
    }

    pub fn get_canonical_link_for_ym(
        &self,
        ym_track_id: &str,
        kind: Option<CanonicalLinkKind>,
    ) -> Option<CanonicalTrackLink> {
        let conn = self.conn.lock();
        if let Some(k) = kind {
            conn.query_row(
                "SELECT ym_track_id, yt_video_id, isrc, norm_artist, norm_title, ym_duration_ms, yt_duration_ms, link_kind, yt_codec, yt_bitrate_kbps, updated_at
                 FROM canonical_track_links
                 WHERE ym_track_id = ?1 AND link_kind = ?2",
                params![ym_track_id, k.as_str()],
                row_to_canonical_link,
            )
            .ok()
        } else {
            conn.query_row(
                "SELECT ym_track_id, yt_video_id, isrc, norm_artist, norm_title, ym_duration_ms, yt_duration_ms, link_kind, yt_codec, yt_bitrate_kbps, updated_at
                 FROM canonical_track_links
                 WHERE ym_track_id = ?1
                 ORDER BY CASE link_kind
                     WHEN 'manual' THEN 0
                     WHEN 'uncut' THEN 1
                     WHEN 'fallback' THEN 2
                     WHEN 'version' THEN 3
                     ELSE 4
                 END ASC, updated_at DESC
                 LIMIT 1",
                [ym_track_id],
                row_to_canonical_link,
            )
            .ok()
        }
    }

    pub fn get_canonical_link_for_yt(&self, yt_video_id: &str) -> Option<CanonicalTrackLink> {
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT ym_track_id, yt_video_id, isrc, norm_artist, norm_title, ym_duration_ms, yt_duration_ms, link_kind, yt_codec, yt_bitrate_kbps, updated_at
             FROM canonical_track_links
             WHERE yt_video_id = ?1
             ORDER BY CASE link_kind
                 WHEN 'manual' THEN 0
                 WHEN 'uncut' THEN 1
                 WHEN 'fallback' THEN 2
                 WHEN 'version' THEN 3
                 ELSE 4
             END ASC, updated_at DESC
             LIMIT 1",
            [yt_video_id],
            row_to_canonical_link,
        )
        .ok()
    }

    pub fn delete_canonical_link(
        &self,
        ym_track_id: &str,
        kind: Option<CanonicalLinkKind>,
    ) -> Result<()> {
        let conn = self.conn.lock();
        if let Some(k) = kind {
            conn.execute(
                "DELETE FROM canonical_track_links WHERE ym_track_id = ?1 AND link_kind = ?2",
                params![ym_track_id, k.as_str()],
            )?;
        } else {
            conn.execute(
                "DELETE FROM canonical_track_links WHERE ym_track_id = ?1",
                [ym_track_id],
            )?;
        }
        Ok(())
    }

    pub fn record_history(&self, track: &Track) -> Result<()> {
        self.upsert_tracks(std::slice::from_ref(track))?;
        let now = Utc::now().timestamp();
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO history (track_id, played_at) VALUES (?1, ?2)",
            params![track.id, now],
        )?;
        // Keep latest 300 entries
        conn.execute(
            "DELETE FROM history WHERE id NOT IN (SELECT id FROM history ORDER BY id DESC LIMIT 300)",
            [],
        )?;
        Ok(())
    }

    pub fn load_history(&self, limit: usize) -> Vec<Track> {
        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        let conn = self.conn.lock();
        let mut out = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT t.json
             FROM (
                 SELECT h.track_id, MAX(h.id) AS latest_id
                 FROM history h
                 JOIN tracks t2 ON h.track_id = t2.id
                 GROUP BY h.track_id
                 ORDER BY latest_id DESC
                 LIMIT ?1
             ) latest
             JOIN tracks t ON latest.track_id = t.id
             ORDER BY latest.latest_id DESC",
        ) && let Ok(rows) = stmt.query_map([limit_i64], |r| r.get::<_, String>(0))
        {
            for json in rows.flatten() {
                if let Ok(t) = serde_json::from_str::<Track>(&json) {
                    out.push(t);
                }
            }
        }
        out
    }

    pub fn save_offline_track(
        &self,
        track: &Track,
        file_path: PathBuf,
        codec: &str,
        size_bytes: u64,
    ) -> Result<()> {
        self.upsert_tracks(std::slice::from_ref(track))?;
        let now = Utc::now().timestamp();
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO offline_tracks (track_id, file_path, codec, size_bytes, downloaded_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                track.id,
                file_path.to_string_lossy().to_string(),
                codec,
                size_bytes as i64,
                now
            ],
        )?;
        Ok(())
    }

    pub fn get_offline_track(&self, track_id: &str) -> Option<OfflineEntry> {
        let entry = {
            let conn = self.conn.lock();
            conn.query_row(
                "SELECT track_id, file_path, codec, size_bytes FROM offline_tracks WHERE track_id = ?1",
                [track_id],
                |r| {
                    Ok(OfflineEntry {
                        track_id: r.get(0)?,
                        file_path: PathBuf::from(r.get::<_, String>(1)?),
                        codec: r.get(2)?,
                        size_bytes: r.get::<_, i64>(3)?.max(0) as u64,
                    })
                },
            )
            .ok()
        }?;
        entry.file_path.exists().then_some(entry)
    }

    pub fn list_offline_tracks(&self) -> Vec<(Track, OfflineEntry)> {
        let rows: Vec<(String, OfflineEntry)> = {
            let conn = self.conn.lock();
            let mut collected = Vec::new();
            if let Ok(mut stmt) = conn.prepare(
                "SELECT t.json, o.track_id, o.file_path, o.codec, o.size_bytes
                 FROM offline_tracks o JOIN tracks t ON o.track_id = t.id
                 ORDER BY o.downloaded_at DESC",
            ) && let Ok(iter) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    OfflineEntry {
                        track_id: r.get(1)?,
                        file_path: PathBuf::from(r.get::<_, String>(2)?),
                        codec: r.get(3)?,
                        size_bytes: r.get::<_, i64>(4)?.max(0) as u64,
                    },
                ))
            }) {
                collected.extend(iter.flatten());
            }
            collected
        };
        let mut out = Vec::new();
        for (json, entry) in rows {
            if entry.file_path.exists()
                && let Ok(t) = serde_json::from_str::<Track>(&json)
            {
                out.push((t, entry));
            }
        }
        out
    }

    pub fn remove_offline_track(&self, track_id: &str) -> Result<()> {
        if let Some(entry) = self.get_offline_track(track_id)
            && let Err(error) = std::fs::remove_file(&entry.file_path)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error.into());
        }
        let conn = self.conn.lock();
        conn.execute("DELETE FROM offline_tracks WHERE track_id = ?1", [track_id])?;
        Ok(())
    }

    fn cover_cache_stem(url: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(url.as_bytes());
        let hash = hex::encode(hasher.finalize());
        hash[..24].to_owned()
    }

    pub fn cover_cache_path(&self, url: &str) -> PathBuf {
        let stem = Self::cover_cache_stem(url);
        self.covers_dir.join(format!("{stem}.jpg"))
    }

    /// Lock-free-fast O(1) lookup for already-cached covers without hitting the filesystem.
    pub fn existing_cover_path(&self, url: &str) -> Option<PathBuf> {
        if self.covers_dir.as_os_str().is_empty() {
            return None;
        }
        let stem = Self::cover_cache_stem(url);
        if self.cover_index.read().contains(&stem) {
            Some(self.covers_dir.join(format!("{stem}.jpg")))
        } else {
            None
        }
    }

    fn cover_stem_from_path(path: &Path) -> Option<&str> {
        let stem = path
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.strip_suffix(".jpg"))?;
        (stem.len() == 24 && stem.bytes().all(|c| c.is_ascii_hexdigit())).then_some(stem)
    }

    /// Evict a missing or corrupt cover file by disk path from the in-memory index and remove
    /// any corrupt file in `covers_dir` so future requests re-download it.
    pub fn invalidate_cover_path(&self, path: &Path) {
        if let Some(stem) = Self::cover_stem_from_path(path) {
            self.cover_index.write().remove(stem);
            if !self.covers_dir.as_os_str().is_empty() {
                let cached = self.covers_dir.join(format!("{stem}.jpg"));
                let _ = std::fs::remove_file(&cached);
                if path != cached && path.starts_with(&self.covers_dir) {
                    let _ = std::fs::remove_file(path);
                }
            }
        } else if !self.covers_dir.as_os_str().is_empty() && path.starts_with(&self.covers_dir) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Evict a cached cover by URL from the in-memory index and remove the file on disk if present.
    pub fn invalidate_cover(&self, url: &str) {
        let stem = Self::cover_cache_stem(url);
        self.cover_index.write().remove(&stem);
        if !self.covers_dir.as_os_str().is_empty() {
            let path = self.covers_dir.join(format!("{stem}.jpg"));
            let _ = std::fs::remove_file(path);
        }
    }

    /// Validate and atomically persist raw cover image bytes into `covers_dir`, updating `cover_index`.
    pub async fn store_cover_bytes(&self, url: &str, bytes: &[u8]) -> Result<PathBuf> {
        if self.covers_dir.as_os_str().is_empty() {
            anyhow::bail!("covers directory is not configured");
        }
        if !is_valid_image_bytes(bytes) {
            anyhow::bail!("cover response is not a valid image ({} bytes)", bytes.len());
        }
        tokio::fs::create_dir_all(&self.covers_dir).await?;
        let stem = Self::cover_cache_stem(url);
        let path = self.covers_dir.join(format!("{stem}.jpg"));
        let tmp = self
            .covers_dir
            .join(format!("{stem}.{}.tmp", uuid::Uuid::new_v4().simple()));
        tokio::fs::write(&tmp, bytes).await?;
        if let Err(err) = tokio::fs::rename(&tmp, &path).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(err.into());
        }
        self.cover_index.write().insert(stem);
        Ok(path)
    }

    /// Download cover image to disk cache if missing and return its local path.
    pub async fn ensure_cover_cached(&self, url: &str) -> Result<PathBuf> {
        const MAX_COVER_BYTES: usize = 10 * 1024 * 1024;
        if self.covers_dir.as_os_str().is_empty() {
            anyhow::bail!("covers directory is not configured");
        }
        let stem = Self::cover_cache_stem(url);
        let path = self.covers_dir.join(format!("{stem}.jpg"));
        match tokio::fs::File::open(&path).await {
            Ok(mut file) => {
                use tokio::io::AsyncReadExt;
                let mut head = [0u8; 16];
                if file.read_exact(&mut head).await.is_ok() && is_valid_image_bytes(&head) {
                    if !self.cover_index.read().contains(&stem) {
                        self.cover_index.write().insert(stem);
                    }
                    return Ok(path);
                }
                drop(file);
                let _ = tokio::fs::remove_file(&path).await;
                if self.cover_index.read().contains(&stem) {
                    self.cover_index.write().remove(&stem);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if self.cover_index.read().contains(&stem) {
                    self.cover_index.write().remove(&stem);
                }
            }
            Err(e) => {
                tracing::warn!("Cannot open cached cover {}: {e}", path.display());
                if self.cover_index.read().contains(&stem) {
                    self.cover_index.write().remove(&stem);
                }
            }
        }
        let mut resp = self.http.get(url).send().await?.error_for_status()?;
        if let Some(len) = resp.content_length()
            && len > MAX_COVER_BYTES as u64
        {
            anyhow::bail!("cover response too large ({len} bytes)");
        }
        let initial_cap = resp
            .content_length()
            .and_then(|l| usize::try_from(l).ok())
            .map(|l| l.min(64 * 1024))
            .unwrap_or(0);
        let mut bytes = Vec::with_capacity(initial_cap);
        while let Some(chunk) = resp.chunk().await? {
            if bytes.len().saturating_add(chunk.len()) > MAX_COVER_BYTES {
                anyhow::bail!("cover response exceeded max size ({MAX_COVER_BYTES} bytes)");
            }
            bytes.extend_from_slice(&chunk);
        }
        self.store_cover_bytes(url, &bytes).await
    }

    pub fn cache_usage_bytes(&self) -> (u64, u64) {
        let covers = dir_size(&self.covers_dir);
        let offline = dir_size(&self.offline_dir);
        (covers, offline)
    }

    /// Trim completed artwork only. Downloads and in-progress writes are never candidates.
    pub fn trim_cover_cache(&self, budget: u64) -> Result<HashSet<PathBuf>> {
        let mut files = Vec::new();
        let mut total = 0u64;
        for entry in std::fs::read_dir(&self.covers_dir)? {
            let entry = match entry {
                Ok(e) => e,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            let path = entry.path();
            let Some(name) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".jpg"))
            else {
                continue;
            };
            if name.len() != 24 || !name.bytes().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            if !meta.is_file() {
                continue;
            }
            let modified = match meta.modified() {
                Ok(t) => t,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            total = total.saturating_add(meta.len());
            files.push((modified, path, meta.len()));
        }
        let mut removed = HashSet::new();
        if total > budget {
            files.sort_unstable();
            for (_, path, size) in files {
                if total <= budget { break; }
                match std::fs::remove_file(&path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        tracing::warn!("Cannot evict cover: {e}");
                        continue;
                    }
                }
                removed.insert(path);
                total = total.saturating_sub(size);
            }
        }
        if !removed.is_empty() {
            let mut idx = self.cover_index.write();
            for p in &removed {
                if let Some(stem) = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_suffix(".jpg"))
                {
                    idx.remove(stem);
                }
            }
        }
        Ok(removed)
    }

    pub fn clear_cover_cache(&self) -> Result<()> {
        if let Ok(entries) = std::fs::read_dir(&self.covers_dir) {
            for e in entries.flatten() {
                let _ = std::fs::remove_file(e.path());
            }
        }
        self.cover_index.write().clear();
        Ok(())
    }

    /// Clear account-scoped library/history cache on logout so switching accounts never shows
    /// stale data from the previous user.
    pub fn clear_account_data(&self) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM liked_tracks", [])?;
        tx.execute("DELETE FROM playlists", [])?;
        tx.execute("DELETE FROM history", [])?;
        tx.execute("DELETE FROM kv_meta WHERE key = 'likes_revision'", [])?;
        tx.execute(
            "DELETE FROM kv_meta WHERE key IN (?1, ?2)",
            params![KV_RESTORED_LIKED_TRACKS, KV_RESTORED_LIKED_ALBUMS],
        )?;
        prune_orphan_tracks_tx(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Remove all downloaded offline tracks and their files from disk.
    pub fn clear_all_offline_tracks(&self) -> Result<usize> {
        let paths: Vec<PathBuf> = {
            let conn = self.conn.lock();
            let mut stmt = conn.prepare("SELECT file_path FROM offline_tracks")?;
            stmt.query_map([], |r| r.get::<_, String>(0))?
                .flatten()
                .map(PathBuf::from)
                .collect()
        };
        let count = paths.len();
        for p in paths {
            let _ = std::fs::remove_file(p);
        }
        if let Ok(entries) = std::fs::read_dir(&self.offline_dir) {
            for e in entries.flatten() {
                let _ = std::fs::remove_file(e.path());
            }
        }
        let conn = self.conn.lock();
        conn.execute("DELETE FROM offline_tracks", [])?;
        Ok(count)
    }

    pub fn record_play_event(&self, ev: &PlayEventRecord) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT INTO play_events (track_id, title, artist, duration_secs, played_secs, skipped, bpm, played_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                ev.track_id,
                ev.title,
                ev.artist,
                ev.duration_secs,
                ev.played_secs,
                if ev.skipped { 1i64 } else { 0i64 },
                ev.bpm.map(|v| v as f64),
                ev.played_at,
            ],
        )?;
        Ok(())
    }

    pub fn load_play_events(&self, since_ts: i64, limit: usize) -> Vec<PlayEventRecord> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT track_id, title, artist, duration_secs, played_secs, skipped, bpm, played_at
             FROM play_events
             WHERE played_at >= ?1
             ORDER BY played_at DESC, id DESC
             LIMIT ?2",
        )
            && let Ok(rows) = stmt.query_map(params![since_ts, limit as i64], |r| {
                Ok(PlayEventRecord {
                    track_id: r.get(0)?,
                    title: r.get(1)?,
                    artist: r.get(2)?,
                    duration_secs: r.get(3)?,
                    played_secs: r.get(4)?,
                    skipped: r.get::<_, i64>(5)? != 0,
                    bpm: r.get::<_, Option<f64>>(6)?.map(|v| v as f32),
                    played_at: r.get(7)?,
                })
            }) {
                for ev in rows.flatten() {
                    out.push(ev);
                }
            }
        out
    }

    /// Load every recorded play event sorted chronologically (used for cloud sync chunking).
    pub fn load_all_play_events(&self) -> Vec<PlayEventRecord> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT track_id, title, artist, duration_secs, played_secs, skipped, bpm, played_at
             FROM play_events
             ORDER BY played_at ASC, id ASC",
        ) && let Ok(rows) = stmt.query_map([], |r| {
            Ok(PlayEventRecord {
                track_id: r.get(0)?,
                title: r.get(1)?,
                artist: r.get(2)?,
                duration_secs: r.get(3)?,
                played_secs: r.get(4)?,
                skipped: r.get::<_, i64>(5)? != 0,
                bpm: r.get::<_, Option<f64>>(6)?.map(|v| v as f32),
                played_at: r.get(7)?,
            })
        }) {
            for ev in rows.flatten() {
                out.push(ev);
            }
        }
        out
    }

    /// Append-only set union of play events keyed by `(track_id, played_at)`.
    /// Never overwrites or deletes local history; returns the number of newly inserted events.
    pub fn merge_play_events(&self, incoming: &[PlayEventRecord]) -> Result<usize> {
        if incoming.is_empty() {
            return Ok(0);
        }
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut inserted = 0usize;
        {
            let mut exists_stmt = tx.prepare(
                "SELECT EXISTS(SELECT 1 FROM play_events WHERE track_id = ?1 AND played_at = ?2)",
            )?;
            let mut ins = tx.prepare(
                "INSERT INTO play_events (track_id, title, artist, duration_secs, played_secs, skipped, bpm, played_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for ev in incoming {
                if ev.track_id.trim().is_empty() || ev.played_at <= 0 {
                    continue;
                }
                let exists: bool = exists_stmt
                    .query_row(params![ev.track_id, ev.played_at], |r| r.get::<_, i64>(0))
                    .map(|v| v != 0)?;
                if !exists {
                    ins.execute(params![
                        ev.track_id,
                        ev.title,
                        ev.artist,
                        ev.duration_secs,
                        ev.played_secs,
                        if ev.skipped { 1i64 } else { 0i64 },
                        ev.bpm.map(|v| v as f64),
                        ev.played_at,
                    ])?;
                    inserted += 1;
                }
            }
        }
        tx.commit()?;
        Ok(inserted)
    }

    /// Non-destructive merge of remote track tags (set union) and missing/valid ratings.
    pub fn merge_tags_and_ratings(
        &self,
        tags: &HashMap<String, Vec<String>>,
        ratings: &HashMap<String, u8>,
    ) -> Result<usize> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        let mut changed = 0usize;
        {
            let mut tag_stmt = tx.prepare(
                "INSERT OR IGNORE INTO track_tags (track_id, tag) VALUES (?1, ?2)",
            )?;
            for (tid, list) in tags {
                for tag in list {
                    let trimmed = tag.trim();
                    if !trimmed.is_empty() {
                        changed += tag_stmt.execute(params![tid, trimmed])?;
                    }
                }
            }
        }
        {
            let mut up_stmt = tx.prepare(
                "INSERT OR IGNORE INTO track_ratings (track_id, rating) VALUES (?1, ?2)",
            )?;
            for (tid, &rating) in ratings {
                if (1..=5).contains(&rating) {
                    changed += up_stmt.execute(params![tid, rating as i64])?;
                }
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn add_track_tag(&self, track_id: &str, tag: &str) -> Result<()> {
        let trimmed = tag.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR IGNORE INTO track_tags (track_id, tag) VALUES (?1, ?2)",
            params![track_id, trimmed],
        )?;
        Ok(())
    }

    pub fn remove_track_tag(&self, track_id: &str, tag: &str) -> Result<()> {
        let trimmed = tag.trim();
        let conn = self.conn.lock();
        conn.execute(
            "DELETE FROM track_tags WHERE track_id = ?1 AND tag = ?2",
            params![track_id, trimmed],
        )?;
        Ok(())
    }

    pub fn load_all_tags(&self) -> HashMap<String, Vec<String>> {
        let conn = self.conn.lock();
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        if let Ok(mut stmt) =
            conn.prepare("SELECT track_id, tag FROM track_tags ORDER BY track_id ASC, tag ASC")
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            }) {
                for (tid, tag) in rows.flatten() {
                    out.entry(tid).or_default().push(tag);
                }
            }
        out
    }

    pub fn set_track_rating(&self, track_id: &str, rating: u8) -> Result<()> {
        let conn = self.conn.lock();
        if rating == 0 {
            conn.execute("DELETE FROM track_ratings WHERE track_id = ?1", [track_id])?;
        } else {
            let clamped = rating.min(5) as i64;
            conn.execute(
                "INSERT OR REPLACE INTO track_ratings (track_id, rating) VALUES (?1, ?2)",
                params![track_id, clamped],
            )?;
        }
        Ok(())
    }

    pub fn load_all_ratings(&self) -> HashMap<String, u8> {
        let conn = self.conn.lock();
        let mut out: HashMap<String, u8> = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT track_id, rating FROM track_ratings")
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            }) {
                for (tid, rating) in rows.flatten() {
                    if (1..=5).contains(&rating) {
                        out.insert(tid, rating as u8);
                    }
                }
            }
        out
    }

    pub fn import_tags_and_ratings(
        &self,
        tags: &HashMap<String, Vec<String>>,
        ratings: &HashMap<String, u8>,
    ) -> Result<()> {
        let mut conn = self.conn.lock();
        let tx = conn.transaction()?;
        {
            tx.execute("DELETE FROM track_tags", [])?;
            let mut tag_stmt = tx.prepare(
                "INSERT OR IGNORE INTO track_tags (track_id, tag) VALUES (?1, ?2)",
            )?;
            for (tid, list) in tags {
                for tag in list {
                    let trimmed = tag.trim();
                    if !trimmed.is_empty() {
                        tag_stmt.execute(params![tid, trimmed])?;
                    }
                }
            }
        }
        {
            tx.execute("DELETE FROM track_ratings", [])?;
            let mut up_stmt = tx.prepare(
                "INSERT OR REPLACE INTO track_ratings (track_id, rating) VALUES (?1, ?2)",
            )?;
            for (tid, &rating) in ratings {
                if rating > 0 {
                    up_stmt.execute(params![tid, rating.min(5) as i64])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }
}

fn row_to_canonical_link(r: &rusqlite::Row<'_>) -> rusqlite::Result<CanonicalTrackLink> {
    let kind_str: String = r.get(7)?;
    let link_kind = CanonicalLinkKind::from_str(&kind_str).unwrap_or(CanonicalLinkKind::Fallback);
    Ok(CanonicalTrackLink {
        ym_track_id: r.get(0)?,
        yt_video_id: r.get(1)?,
        isrc: r.get(2)?,
        norm_artist: r.get(3)?,
        norm_title: r.get(4)?,
        ym_duration_ms: r.get::<_, i64>(5)?.max(0) as u64,
        yt_duration_ms: r.get::<_, i64>(6)?.max(0) as u64,
        link_kind,
        yt_codec: r.get(8)?,
        yt_bitrate_kbps: r
            .get::<_, Option<i64>>(9)?
            .and_then(|v| u32::try_from(v).ok()),
        updated_at: r.get(10)?,
    })
}

fn prune_orphan_tracks_tx(tx: &rusqlite::Transaction<'_>) -> Result<usize> {
    let mut keep_ids: HashSet<String> = HashSet::new();
    {
        let mut stmt = tx.prepare("SELECT tracks_json FROM hybrid_playlists")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for res in rows {
            let json = res?;
            match serde_json::from_str::<Vec<Track>>(&json) {
                Ok(tracks) => {
                    for t in tracks {
                        keep_ids.insert(t.id);
                    }
                }
                Err(err) => {
                    tracing::warn!("Skipping track pruning to avoid dropping unreadable hybrid playlist refs: {err}");
                    return Ok(0);
                }
            }
        }
    }
    let candidates: Vec<String> = {
        let mut stmt = tx.prepare(
            "SELECT t.id FROM tracks t
             WHERE NOT EXISTS (SELECT 1 FROM liked_tracks l WHERE l.track_id = t.id)
               AND NOT EXISTS (SELECT 1 FROM history h WHERE h.track_id = t.id)
               AND NOT EXISTS (SELECT 1 FROM offline_tracks o WHERE o.track_id = t.id)
               AND NOT EXISTS (SELECT 1 FROM track_tags tg WHERE tg.track_id = t.id)
               AND NOT EXISTS (SELECT 1 FROM track_ratings tr WHERE tr.track_id = t.id)
               AND NOT EXISTS (SELECT 1 FROM yt_liked_tracks yt WHERE yt.track_id = t.id)
               AND NOT EXISTS (SELECT 1 FROM canonical_track_links c WHERE c.ym_track_id = t.id)",
        )?;
        stmt.query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut deleted = 0usize;
    let mut del = tx.prepare("DELETE FROM tracks WHERE id = ?1")?;
    for id in candidates {
        if !keep_ids.contains(&id) {
            deleted += del.execute([id])?;
        }
    }
    Ok(deleted)
}

fn row_to_hybrid_playlist(r: &rusqlite::Row<'_>) -> rusqlite::Result<HybridPlaylistRecord> {
    let kind = r.get::<_, i64>(1)?.max(0) as u64;
    let tracks_json: String = r.get(6)?;
    let tracks = serde_json::from_str::<Vec<Track>>(&tracks_json).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Text, Box::new(e))
    })?;
    Ok(HybridPlaylistRecord {
        id: r.get(0)?,
        kind,
        title: r.get(2)?,
        description: r.get(3)?,
        cover_url: r.get(4)?,
        source_yt_playlist_id: r.get(5)?,
        tracks,
        updated_at: r.get(7)?,
    })
}

fn is_noise_bracket_segment(inner: &str) -> bool {
    let t = inner.trim();
    if t.is_empty() {
        return true;
    }
    t == "feat"
        || t == "ft"
        || t.starts_with("feat.")
        || t.starts_with("feat ")
        || t.starts_with("ft.")
        || t.starts_with("ft ")
        || t.starts_with("featuring ")
        || matches!(
            t,
            "explicit"
                | "clean"
                | "original"
                | "original mix"
                | "original version"
                | "original edit"
                | "official audio"
                | "official video"
                | "official music video"
                | "official lyric video"
                | "lyric video"
                | "lyrics"
                | "audio"
                | "hq"
                | "hd"
                | "4k"
        )
}

fn strip_noise_brackets(lower: &str) -> String {
    let chars: Vec<char> = lower.chars().collect();
    let mut out = String::with_capacity(lower.len());
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '(' || ch == '[' {
            let close = if ch == '(' { ')' } else { ']' };
            let mut j = i + 1;
            let mut found = None;
            while j < chars.len() {
                if chars[j] == close {
                    found = Some(j);
                    break;
                }
                if chars[j] == '(' || chars[j] == '[' {
                    break;
                }
                j += 1;
            }
            if let Some(end_idx) = found {
                let inner: String = chars[(i + 1)..end_idx].iter().collect();
                if is_noise_bracket_segment(&inner) {
                    out.push(' ');
                    i = end_idx + 1;
                    continue;
                }
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

pub fn normalize_match_text(raw: &str) -> String {
    let lower = raw.to_lowercase().replace('ё', "е");
    let stripped = strip_noise_brackets(&lower);
    let mut cleaned = String::with_capacity(stripped.len());
    for ch in stripped.chars() {
        if ch.is_alphanumeric() {
            cleaned.push(ch);
        } else {
            cleaned.push(' ');
        }
    }
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_version_marker(word: &str) -> bool {
    matches!(
        word,
        "live"
            | "remix"
            | "rmx"
            | "slowed"
            | "reverb"
            | "sped"
            | "speed"
            | "nightcore"
            | "daycore"
            | "acoustic"
            | "unplugged"
            | "instrumental"
            | "karaoke"
            | "cover"
            | "demo"
            | "remaster"
            | "remastered"
            | "edit"
            | "mix"
            | "mixdown"
            | "extended"
            | "club"
            | "radio"
            | "vip"
            | "bootleg"
            | "mashup"
            | "flip"
            | "rework"
            | "refix"
            | "reprise"
            | "version"
            | "ver"
            | "session"
            | "sessions"
            | "concert"
            | "orchestral"
            | "symphonic"
            | "piano"
            | "strings"
            | "dub"
            | "acapella"
            | "acappella"
            | "capella"
            | "cappella"
            | "chopped"
            | "screwed"
            | "8d"
            | "lofi"
            | "phonk"
            | "bass"
            | "boosted"
            | "bonus"
            | "deluxe"
            | "intro"
            | "outro"
            | "interlude"
            | "skit"
            | "mono"
            | "stereo"
            | "лайв"
            | "живой"
            | "ремикс"
            | "акустика"
            | "акустическая"
            | "инструментал"
            | "инструментальная"
            | "караоке"
            | "кавер"
            | "минус"
            | "концерт"
            | "демо"
            | "версия"
            | "эдит"
            | "микс"
            | "ремастер"
            | "слоу"
            | "медленно"
            | "ускоренная"
            | "пиано"
            | "реприза"
            | "бонус"
            | "интро"
            | "аутро"
    )
}

fn is_word_subsequence(haystack: &str, needle: &str) -> bool {
    let hay_words: Vec<&str> = haystack.split_whitespace().collect();
    let ndl_words: Vec<&str> = needle.split_whitespace().collect();
    if ndl_words.is_empty() || ndl_words.len() >= hay_words.len() {
        return false;
    }
    if !hay_words.starts_with(ndl_words.as_slice()) {
        return false;
    }
    let tail = &hay_words[ndl_words.len()..];
    matches!(tail[0], "feat" | "ft" | "featuring") && !tail.iter().any(|w| is_version_marker(w))
}

fn split_artist_segments(raw: &str) -> Vec<String> {
    let lower = raw.to_lowercase().replace('ё', "е");
    let mut normalized = lower;
    for sep in [" feat. ", " feat ", " ft. ", " ft ", " featuring ", " / ", " & ", ";", ","] {
        normalized = normalized.replace(sep, "\n");
    }
    normalized
        .lines()
        .map(normalize_match_text)
        .filter(|s| !s.is_empty())
        .collect()
}

fn significant_artist_tokens(norm_artist: &str) -> Vec<&str> {
    let filtered: Vec<&str> = norm_artist
        .split_whitespace()
        .filter(|&w| {
            !matches!(
                w,
                "the"
                    | "a"
                    | "an"
                    | "and"
                    | "feat"
                    | "ft"
                    | "featuring"
                    | "with"
                    | "x"
                    | "topic"
                    | "official"
                    | "vevo"
                    | "music"
                    | "records"
            )
        })
        .collect();
    if filtered.is_empty() {
        norm_artist.split_whitespace().collect()
    } else {
        filtered
    }
}

fn artist_segment_matches(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let ta = significant_artist_tokens(a);
    let tb = significant_artist_tokens(b);
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    let a_in_b = ta.iter().all(|t| tb.contains(t));
    let b_in_a = tb.iter().all(|t| ta.contains(t));
    if a_in_b || b_in_a {
        return true;
    }
    // Handle concatenated YouTube channel names like "drakevevo" vs "drake".
    if ta.len() == 1 && tb.len() == 1 {
        let (x, y) = (ta[0], tb[0]);
        for (short, long) in [(x, y), (y, x)] {
            if short.chars().count() >= 4
                && let Some(suffix) = long.strip_prefix(short)
                && matches!(suffix, "vevo" | "official" | "music" | "topic")
            {
                return true;
            }
        }
    }
    false
}

/// Produce a canonical artist key stripping YouTube channel noise (`- Topic`, `VEVO`,
/// `Official`, `Music`, `Records`, concatenated suffixes like `drakevevo`) for Hybrid dedup.
pub fn canonical_artist_key(raw: &str) -> String {
    let norm = normalize_match_text(raw);
    if norm.is_empty() {
        return String::new();
    }
    let tokens = significant_artist_tokens(&norm);
    let cleaned: Vec<&str> = tokens
        .into_iter()
        .map(|tok| {
            for suffix in ["vevo", "official", "music", "topic"] {
                if let Some(stem) = tok.strip_suffix(suffix)
                    && stem.chars().count() >= 4
                {
                    return stem;
                }
            }
            tok
        })
        .collect();
    cleaned.join(" ")
}

#[allow(clippy::too_many_arguments)]
pub fn is_canonical_track_match(
    ym_artist: &str,
    ym_title: &str,
    ym_duration_ms: u64,
    ym_isrc: Option<&str>,
    yt_artist: &str,
    yt_title: &str,
    yt_duration_ms: u64,
    yt_isrc: Option<&str>,
) -> bool {
    if let (Some(a), Some(b)) = (ym_isrc, yt_isrc) {
        let a = a.trim();
        let b = b.trim();
        if !a.is_empty() && !b.is_empty() && a.eq_ignore_ascii_case(b) {
            return true;
        }
    }

    if ym_duration_ms > 0
        && yt_duration_ms > 0
        && ym_duration_ms.abs_diff(yt_duration_ms) > 3_000
    {
        return false;
    }

    let norm_ym_title = normalize_match_text(ym_title);
    let norm_yt_title = normalize_match_text(yt_title);
    if norm_ym_title.is_empty() || norm_yt_title.is_empty() {
        return false;
    }
    let title_matches = norm_ym_title == norm_yt_title
        || is_word_subsequence(&norm_ym_title, &norm_yt_title)
        || is_word_subsequence(&norm_yt_title, &norm_ym_title);
    if !title_matches {
        return false;
    }

    let segs_ym = split_artist_segments(ym_artist);
    let segs_yt = split_artist_segments(yt_artist);
    if segs_ym.is_empty() || segs_yt.is_empty() {
        return false;
    }
    segs_ym
        .iter()
        .any(|a| segs_yt.iter().any(|b| artist_segment_matches(a, b)))
}

fn is_valid_image_bytes(b: &[u8]) -> bool {
    if b.len() < 16 {
        return false;
    }
    (b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF)
        || (b[0] == 0x89 && b[1] == 0x50 && b[2] == 0x4E && b[3] == 0x47)
        || (&b[0..4] == b"RIFF" && &b[8..12] == b"WEBP")
        || (&b[0..4] == b"GIF8")
}

fn scan_cover_index(covers_dir: &std::path::Path) -> HashSet<String> {
    let mut set = HashSet::new();
    if let Ok(entries) = std::fs::read_dir(covers_dir) {
        for e in entries.flatten() {
            let path = e.path();
            let Some(stem) = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".jpg"))
            else {
                continue;
            };
            if stem.len() == 24
                && stem.bytes().all(|c| c.is_ascii_hexdigit())
                && e.metadata().is_ok_and(|m| m.is_file() && m.len() >= 16)
            {
                set.insert(stem.to_owned());
            }
        }
    }
    set
}

fn dir_size(path: &std::path::Path) -> u64 {
    let mut sum = 0u64;
    if let Ok(entries) = std::fs::read_dir(path) {
        for e in entries.flatten() {
            if let Ok(m) = e.metadata() {
                sum += m.len();
            }
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::{CacheStore, PlayEventRecord};
    use std::collections::HashMap;

    #[test]
    fn cover_budget_preserves_downloads_and_partial_files() -> anyhow::Result<()> {
        let dir = std::env::temp_dir().join(format!("ym-art-{}", uuid::Uuid::new_v4()));
        let mut store = CacheStore::open_in_memory()?;
        store.covers_dir = dir.join("covers");
        store.offline_dir = dir.join("offline");
        std::fs::create_dir_all(&store.covers_dir)?;
        std::fs::create_dir_all(&store.offline_dir)?;
        let old = store.cover_cache_path("old");
        let new = store.cover_cache_path("new");
        let partial = old.with_extension("tmp");
        let other = store.covers_dir.join("custom.jpg");
        let download = store.offline_dir.join("song.flac");
        for file in [&old, &new, &partial, &other, &download] {
            std::fs::write(file, b"data")?;
        }
        std::fs::OpenOptions::new().write(true).open(&old)?.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(86400))?;
        assert!(store.trim_cover_cache(8)?.is_empty());
        assert!(store.trim_cover_cache(4)?.contains(&old));
        assert!(!old.exists() && new.exists());
        assert!(store.trim_cover_cache(0)?.contains(&new));
        assert!(partial.exists() && other.exists() && download.exists());
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn play_events_record_filter_and_limit() {
        let store = CacheStore::open_in_memory().unwrap();
        let ev1 = PlayEventRecord {
            track_id: "t1".into(),
            title: "Song One".into(),
            artist: "Artist A".into(),
            duration_secs: 200.0,
            played_secs: 195.0,
            skipped: false,
            bpm: Some(124.5),
            played_at: 1000,
        };
        let ev2 = PlayEventRecord {
            track_id: "t2".into(),
            title: "Song Two".into(),
            artist: "Artist B".into(),
            duration_secs: 180.0,
            played_secs: 12.0,
            skipped: true,
            bpm: None,
            played_at: 2000,
        };
        let ev3 = PlayEventRecord {
            track_id: "t3".into(),
            title: "Song Three".into(),
            artist: "Artist A".into(),
            duration_secs: 240.0,
            played_secs: 240.0,
            skipped: false,
            bpm: Some(98.0),
            played_at: 3000,
        };
        store.record_play_event(&ev1).unwrap();
        store.record_play_event(&ev2).unwrap();
        store.record_play_event(&ev3).unwrap();

        let all = store.load_play_events(0, 10);
        assert_eq!(all.len(), 3);
        assert_eq!(all[0], ev3);
        assert_eq!(all[1], ev2);
        assert_eq!(all[2], ev1);

        let since = store.load_play_events(2000, 10);
        assert_eq!(since.len(), 2);
        assert_eq!(since[0].track_id, "t3");
        assert_eq!(since[1].track_id, "t2");

        let limited = store.load_play_events(0, 1);
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].track_id, "t3");

        assert_eq!(store.load_all_play_events().len(), 3);
        let ev4 = PlayEventRecord {
            track_id: "t4".into(),
            title: "Song Four".into(),
            artist: "Artist C".into(),
            duration_secs: 210.0,
            played_secs: 205.0,
            skipped: false,
            bpm: Some(132.0),
            played_at: 4000,
        };
        let added = store.merge_play_events(&[ev1, ev4.clone()]).unwrap();
        assert_eq!(added, 1);
        assert_eq!(store.load_all_play_events().len(), 4);
        assert_eq!(store.merge_play_events(&[ev4]).unwrap(), 0);
    }

    #[test]
    fn track_tags_crud_and_dedupe() {
        let store = CacheStore::open_in_memory().unwrap();
        store.add_track_tag("t1", "gym").unwrap();
        store.add_track_tag("t1", "ambient").unwrap();
        store.add_track_tag("t1", "gym").unwrap(); // duplicate ignored
        store.add_track_tag("t1", "   ").unwrap(); // blank ignored
        store.add_track_tag("t2", "focus").unwrap();

        let tags = store.load_all_tags();
        assert_eq!(tags.get("t1").unwrap(), &vec!["ambient".to_string(), "gym".to_string()]);
        assert_eq!(tags.get("t2").unwrap(), &vec!["focus".to_string()]);

        store.remove_track_tag("t1", "gym").unwrap();
        let after = store.load_all_tags();
        assert_eq!(after.get("t1").unwrap(), &vec!["ambient".to_string()]);
    }

    #[test]
    fn track_ratings_upsert_delete_and_import() {
        let store = CacheStore::open_in_memory().unwrap();
        store.set_track_rating("t1", 4).unwrap();
        store.set_track_rating("t2", 5).unwrap();
        assert_eq!(store.load_all_ratings().get("t1"), Some(&4));
        assert_eq!(store.load_all_ratings().get("t2"), Some(&5));

        // Upsert updates existing rating
        store.set_track_rating("t1", 2).unwrap();
        assert_eq!(store.load_all_ratings().get("t1"), Some(&2));

        // Rating 0 deletes row
        store.set_track_rating("t1", 0).unwrap();
        assert!(!store.load_all_ratings().contains_key("t1"));

        // Import batch of tags and ratings
        let mut tags = HashMap::new();
        tags.insert("t3".to_string(), vec!["rock".to_string(), "classic".to_string()]);
        let mut ratings = HashMap::new();
        ratings.insert("t3".to_string(), 5);
        ratings.insert("t2".to_string(), 0); // clears t2 rating
        store.import_tags_and_ratings(&tags, &ratings).unwrap();

        let all_tags = store.load_all_tags();
        assert_eq!(
            all_tags.get("t3").unwrap(),
            &vec!["classic".to_string(), "rock".to_string()]
        );
        let all_ratings = store.load_all_ratings();
        assert_eq!(all_ratings.get("t3"), Some(&5));
        assert!(!all_ratings.contains_key("t2"));
    }

    #[test]
    fn sqlite_memory_pragmas_and_trim_work() {
        let store = CacheStore::open_in_memory().unwrap();
        {
            let conn = store.conn.lock();
            let cache_size: i64 = conn
                .query_row("PRAGMA cache_size", [], |r| r.get(0))
                .unwrap();
            assert_eq!(cache_size, -1024);
            let wal_auto: i64 = conn
                .query_row("PRAGMA wal_autocheckpoint", [], |r| r.get(0))
                .unwrap();
            assert_eq!(wal_auto, 100);
        }
        store.trim_memory();
    }

    #[test]
    fn cover_index_resolves_cached_covers_and_updates_on_trim_and_clear() {
        let dir = std::env::temp_dir().join(format!(
            "noctune-cover-idx-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = CacheStore::open_in_memory().unwrap();
        store.covers_dir = dir.clone();

        let url = "https://avatars.yandex.net/get-music-content/1/test/200x200";
        assert!(store.existing_cover_path(url).is_none());

        // Corrupt/truncated (<16 bytes) files and directories must be ignored by scan_cover_index
        let tiny_url = "https://avatars.yandex.net/get-music-content/1/tiny/200x200";
        let tiny_path = store.cover_cache_path(tiny_url);
        std::fs::write(&tiny_path, b"short").unwrap();
        let dir_url = "https://avatars.yandex.net/get-music-content/1/dir/200x200";
        let dir_path = store.cover_cache_path(dir_url);
        std::fs::create_dir_all(&dir_path).unwrap();

        let path = store.cover_cache_path(url);
        std::fs::write(&path, [0xFF, 0xD8, 0xFF, 0xE0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]).unwrap();
        store.cover_index = super::RwLock::new(super::scan_cover_index(&dir));
        assert_eq!(store.existing_cover_path(url), Some(path.clone()));
        assert!(store.existing_cover_path(tiny_url).is_none());
        assert!(store.existing_cover_path(dir_url).is_none());

        // invalidate_cover_path removes both index entry and corrupt file on disk
        store.invalidate_cover_path(&path);
        assert!(store.existing_cover_path(url).is_none());
        assert!(!path.exists());

        // invalidate_cover removes both index entry and file by URL
        std::fs::write(&path, [0xFF, 0xD8, 0xFF, 0xE0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]).unwrap();
        store.cover_index = super::RwLock::new(super::scan_cover_index(&dir));
        assert_eq!(store.existing_cover_path(url), Some(path.clone()));
        store.invalidate_cover(url);
        assert!(store.existing_cover_path(url).is_none());
        assert!(!path.exists());

        std::fs::write(&path, [0xFF, 0xD8, 0xFF, 0xE0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]).unwrap();
        store.cover_index = super::RwLock::new(super::scan_cover_index(&dir));
        let evicted = store.trim_cover_cache(0).unwrap();
        assert!(evicted.contains(&path));
        assert!(store.existing_cover_path(url).is_none());

        std::fs::write(&path, [0xFF, 0xD8, 0xFF, 0xE0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]).unwrap();
        store.cover_index = super::RwLock::new(super::scan_cover_index(&dir));
        assert_eq!(store.existing_cover_path(url), Some(path));
        store.clear_cover_cache().unwrap();
        assert!(store.existing_cover_path(url).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn canonical_track_links_crud_priority_and_reverse_lookup() {
        use super::{CanonicalLinkKind, CanonicalTrackLink};
        let store = CacheStore::open_in_memory().unwrap();

        let fallback = CanonicalTrackLink {
            ym_track_id: "1001".into(),
            yt_video_id: "vid_fallback".into(),
            isrc: Some("USRC12345678".into()),
            norm_artist: "artist".into(),
            norm_title: "song".into(),
            ym_duration_ms: 210_000,
            yt_duration_ms: 211_000,
            link_kind: CanonicalLinkKind::Fallback,
            yt_codec: Some("aac".into()),
            yt_bitrate_kbps: Some(256),
            updated_at: 100,
        };
        let version = CanonicalTrackLink {
            yt_video_id: "vid_live".into(),
            link_kind: CanonicalLinkKind::Version,
            updated_at: 300,
            ..fallback.clone()
        };
        let uncut = CanonicalTrackLink {
            yt_video_id: "vid_uncut".into(),
            link_kind: CanonicalLinkKind::Uncut,
            updated_at: 200,
            ..fallback.clone()
        };
        let manual = CanonicalTrackLink {
            yt_video_id: "vid_manual".into(),
            link_kind: CanonicalLinkKind::Manual,
            updated_at: 50,
            ..fallback.clone()
        };

        store.upsert_canonical_link(&version).unwrap();
        assert_eq!(
            store.get_canonical_link_for_ym("1001", None).unwrap().yt_video_id,
            "vid_live"
        );

        store.upsert_canonical_link(&fallback).unwrap();
        // Fallback outranks Version regardless of updated_at
        assert_eq!(
            store.get_canonical_link_for_ym("1001", None).unwrap().yt_video_id,
            "vid_fallback"
        );

        store.upsert_canonical_link(&uncut).unwrap();
        // Uncut outranks Fallback
        assert_eq!(
            store.get_canonical_link_for_ym("1001", None).unwrap().yt_video_id,
            "vid_uncut"
        );

        store.upsert_canonical_link(&manual).unwrap();
        // Manual outranks Uncut, Fallback, Version
        assert_eq!(
            store.get_canonical_link_for_ym("1001", None).unwrap().yt_video_id,
            "vid_manual"
        );

        // Specific kind lookup
        assert_eq!(
            store
                .get_canonical_link_for_ym("1001", Some(CanonicalLinkKind::Fallback))
                .unwrap()
                .yt_video_id,
            "vid_fallback"
        );

        // Reverse YT lookup (for Cross-Karaoke)
        let rev = store.get_canonical_link_for_yt("vid_uncut").unwrap();
        assert_eq!(rev.ym_track_id, "1001");
        assert_eq!(rev.link_kind, CanonicalLinkKind::Uncut);

        // Delete specific kind vs delete all
        store
            .delete_canonical_link("1001", Some(CanonicalLinkKind::Manual))
            .unwrap();
        assert_eq!(
            store.get_canonical_link_for_ym("1001", None).unwrap().yt_video_id,
            "vid_uncut"
        );
        store.delete_canonical_link("1001", None).unwrap();
        assert!(store.get_canonical_link_for_ym("1001", None).is_none());
        assert!(store.get_canonical_link_for_yt("vid_uncut").is_none());
    }

    #[test]
    fn canonical_matching_normalizes_and_checks_bounds() {
        use super::{is_canonical_track_match, normalize_match_text};

        assert_eq!(
            normalize_match_text("Ёлка — Прованс (feat. Гость) [Explicit] (Original)"),
            "елка прованс"
        );
        assert_eq!(
            normalize_match_text("Track Title (Clean) [Official Audio]"),
            "track title"
        );
        // Preserve meaningful version markers like Live/Remix/Slowed
        assert_eq!(normalize_match_text("Song (Live)"), "song live");

        // Exact ±3000ms boundary
        assert!(is_canonical_track_match(
            "Ёлка",
            "Прованс (Original)",
            200_000,
            None,
            "Елка - Topic",
            "Прованс [Explicit]",
            203_000,
            None,
        ));
        assert!(!is_canonical_track_match(
            "Ёлка",
            "Прованс",
            200_000,
            None,
            "Елка",
            "Прованс",
            203_001,
            None,
        ));

        // ISRC overrides differing titles/durations
        assert!(is_canonical_track_match(
            "Artist A",
            "Title One",
            180_000,
            Some("USRC19900001"),
            "Different Name",
            "Another Title (Video Version)",
            240_000,
            Some("usrc19900001"),
        ));

        // feat. containment and artist split
        assert!(is_canonical_track_match(
            "Drake, 21 Savage",
            "Rich Flex (feat. Someone)",
            239_000,
            None,
            "Drake",
            "Rich Flex",
            239_500,
            None,
        ));

        // False positive guards: shared stopword "The" or prefix "Lil" must NOT match different artists
        assert!(!is_canonical_track_match(
            "The Weeknd",
            "Starlight",
            200_000,
            None,
            "The Doors",
            "Starlight",
            200_000,
            None,
        ));
        assert!(!is_canonical_track_match(
            "Lil Uzi Vert",
            "Intro",
            180_000,
            None,
            "Lil Pump",
            "Intro",
            180_000,
            None,
        ));
    }

    #[test]
    fn hybrid_playlists_storage_collision_free_and_load_playlists_integration() {
        use super::{HybridPlaylistRecord, fnv1a_64_nonzero};
        use noctune_api::{Playlist, Track};

        let store = CacheStore::open_in_memory().unwrap();
        let ym_playlist = Playlist {
            uid: 42,
            kind: 3,
            title: "YM Playlist".into(),
            ..Default::default()
        };
        store.save_playlists(std::slice::from_ref(&ym_playlist)).unwrap();

        let ym_track = Track {
            id: "12345".into(),
            title: "YM Track".into(),
            available: true,
            ..Default::default()
        };
        let yt_track = Track {
            id: "yt:dQw4w9WgXcQ".into(),
            title: "YT Track".into(),
            available: true,
            ..Default::default()
        };

        let rec1 = store
            .save_hybrid_playlist(&HybridPlaylistRecord {
                id: "hyb-1".into(),
                kind: 0,
                title: "Mix 1".into(),
                description: Some("Imported from YT".into()),
                cover_url: Some("https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg".into()),
                source_yt_playlist_id: Some("PL123".into()),
                tracks: vec![ym_track.clone()],
                updated_at: 1000,
            })
            .unwrap();
        assert_eq!(rec1.kind, fnv1a_64_nonzero("hyb-1"));
        assert!(rec1.kind >= 1);

        // Force a kind collision on a second playlist with a different ID
        let rec2 = store
            .save_hybrid_playlist(&HybridPlaylistRecord {
                id: "hyb-2".into(),
                kind: rec1.kind,
                title: "Mix 2".into(),
                description: None,
                cover_url: None,
                source_yt_playlist_id: None,
                tracks: vec![],
                updated_at: 1001,
            })
            .unwrap();
        assert_ne!(rec2.kind, rec1.kind);
        assert!(rec2.kind >= 1);

        // Add track to hybrid playlist + get_track hydration
        let updated = store
            .add_track_to_hybrid_playlist("hyb-1", yt_track.clone())
            .unwrap();
        assert_eq!(updated.tracks.len(), 2);
        assert_eq!(store.get_track("yt:dQw4w9WgXcQ").unwrap().title, "YT Track");
        assert_eq!(
            store.get_hybrid_playlist_by_kind(rec1.kind).unwrap().tracks.len(),
            2
        );

        // load_playlists includes both YM playlists and hybrid playlists
        let all = store.load_playlists();
        assert_eq!(all.len(), 3);
        assert!(all.iter().any(|p| p.uid == 42 && p.kind == 3));
        assert!(all.iter().any(|p| p.owner_uid() == 0 && p.kind == rec1.kind && p.tracks.len() == 2));

        // Saving YM playlists again must NOT wipe hybrid playlists
        store.save_playlists(&[ym_playlist]).unwrap();
        assert_eq!(store.load_playlists().len(), 3);

        assert!(store.delete_hybrid_playlist("hyb-2").unwrap());
        assert!(!store.delete_hybrid_playlist("hyb-2").unwrap());
        assert_eq!(store.load_playlists().len(), 2);
    }

    #[test]
    fn store_cover_bytes_validates_writes_and_updates_index() {
        let dir = std::env::temp_dir().join(format!("noctune-yt-cover-{}", uuid::Uuid::new_v4()));
        let mut store = CacheStore::open_in_memory().unwrap();
        store.covers_dir = dir.clone();

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let url = "https://i.ytimg.com/vi/abc123/hqdefault.jpg";
            assert!(store.store_cover_bytes(url, b"not-an-image").await.is_err());
            assert!(store.existing_cover_path(url).is_none());

            let valid_jpg = [0xFF, 0xD8, 0xFF, 0xE0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
            let saved = store.store_cover_bytes(url, &valid_jpg).await.unwrap();
            assert!(saved.exists());
            assert_eq!(store.existing_cover_path(url), Some(saved));
        });

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn yt_liked_tracks_stay_isolated_from_yandex_likes_and_revision() {
        use noctune_api::Track;

        let store = CacheStore::open_in_memory().unwrap();
        let ym_1 = Track {
            id: "1001".into(),
            title: "YM Track 1".into(),
            available: true,
            ..Default::default()
        };
        let ym_2 = Track {
            id: "1002".into(),
            title: "YM Track 2".into(),
            available: true,
            ..Default::default()
        };
        store
            .save_liked_tracks(42, &[ym_1.clone(), ym_2.clone()])
            .unwrap();

        let yt_1 = Track {
            id: "yt:vid_alpha".into(),
            title: "YT Track Alpha".into(),
            available: true,
            ..Default::default()
        };
        let yt_2 = Track {
            id: "yt:vid_beta".into(),
            title: "YT Track Beta".into(),
            available: true,
            ..Default::default()
        };
        store
            .save_yt_liked_tracks(&[yt_1.clone(), yt_2.clone()])
            .unwrap();

        // YT likes roundtrip in exact position order
        let loaded_yt = store.load_yt_liked_tracks();
        assert_eq!(loaded_yt.len(), 2);
        assert_eq!(loaded_yt[0].id, "yt:vid_alpha");
        assert_eq!(loaded_yt[1].id, "yt:vid_beta");

        // Yandex likes and likes_revision remain completely untouched
        let (rev, loaded_ym) = store.load_liked_tracks();
        assert_eq!(rev, 42);
        assert_eq!(loaded_ym.len(), 2);
        assert_eq!(loaded_ym[0].id, "1001");
        assert_eq!(loaded_ym[1].id, "1002");

        // Replacing YT likes does not disturb YM likes or revision
        store.save_yt_liked_tracks(std::slice::from_ref(&yt_2)).unwrap();
        let loaded_yt_after = store.load_yt_liked_tracks();
        assert_eq!(loaded_yt_after.len(), 1);
        assert_eq!(loaded_yt_after[0].id, "yt:vid_beta");

        let (rev_after, loaded_ym_after) = store.load_liked_tracks();
        assert_eq!(rev_after, 42);
        assert_eq!(loaded_ym_after.len(), 2);

        // Replacing YM likes does not disturb YT likes
        store.save_liked_tracks(99, &[]).unwrap();
        assert_eq!(store.load_liked_tracks(), (99, vec![]));
        assert_eq!(store.load_yt_liked_tracks().len(), 1);
        assert_eq!(store.load_yt_liked_tracks()[0].id, "yt:vid_beta");
    }

    #[test]
    fn yt_liked_albums_artists_and_saved_playlists_roundtrip_and_delete() {
        use noctune_api::{Album, Artist, Playlist};

        let store = CacheStore::open_in_memory().unwrap();

        // 1. YT Liked Albums
        let alb_1 = Album {
            id: "yt:MPREb_1".into(),
            title: "OutRun".into(),
            year: Some(2013),
            ..Default::default()
        };
        let alb_2 = Album {
            id: "yt:MPREb_2".into(),
            title: "Discovery".into(),
            year: Some(2001),
            ..Default::default()
        };
        store
            .save_yt_liked_albums(&[alb_1.clone(), alb_2.clone()])
            .unwrap();
        let loaded_albums = store.load_yt_liked_albums();
        assert_eq!(loaded_albums.len(), 2);
        assert_eq!(loaded_albums[0].id, "yt:MPREb_1");
        assert_eq!(loaded_albums[1].id, "yt:MPREb_2");

        let alb_3 = Album {
            id: "yt:MPREb_3".into(),
            title: "Random Access Memories".into(),
            year: Some(2013),
            ..Default::default()
        };
        store.upsert_yt_liked_album(&alb_3).unwrap();
        assert_eq!(store.load_yt_liked_albums().len(), 3);

        // Update existing album via upsert
        let alb_1_updated = Album {
            title: "OutRun (Deluxe)".into(),
            ..alb_1
        };
        store.upsert_yt_liked_album(&alb_1_updated).unwrap();
        let albums_after_upsert = store.load_yt_liked_albums();
        assert_eq!(albums_after_upsert.len(), 3);
        assert!(
            albums_after_upsert
                .iter()
                .any(|a| a.id == "yt:MPREb_1" && a.title == "OutRun (Deluxe)")
        );

        store.delete_yt_liked_album("yt:MPREb_2").unwrap();
        let albums_after_del = store.load_yt_liked_albums();
        assert_eq!(albums_after_del.len(), 2);
        assert!(!albums_after_del.iter().any(|a| a.id == "yt:MPREb_2"));

        // 2. YT Liked Artists
        let art_1 = Artist {
            id: "yt:UC_KAV".into(),
            name: "Kavinsky".into(),
            ..Default::default()
        };
        let art_2 = Artist {
            id: "yt:UC_DAFT".into(),
            name: "Daft Punk".into(),
            ..Default::default()
        };
        store
            .save_yt_liked_artists(&[art_1.clone(), art_2])
            .unwrap();
        assert_eq!(store.load_yt_liked_artists().len(), 2);

        let art_3 = Artist {
            id: "yt:UC_JUSTICE".into(),
            name: "Justice".into(),
            ..Default::default()
        };
        store.upsert_yt_liked_artist(&art_3).unwrap();
        assert_eq!(store.load_yt_liked_artists().len(), 3);

        store.delete_yt_liked_artist(&art_1.id).unwrap();
        let artists_after_del = store.load_yt_liked_artists();
        assert_eq!(artists_after_del.len(), 2);
        assert!(!artists_after_del.iter().any(|a| a.id == "yt:UC_KAV"));

        // 3. YT Saved Playlists (isolated from Yandex playlists)
        let ym_pl = Playlist {
            uid: 77,
            kind: 10,
            title: "YM Playlist".into(),
            ..Default::default()
        };
        store.save_playlists(&[ym_pl]).unwrap();

        let yt_pl_1 = Playlist {
            uid: 0,
            kind: 900_001,
            title: "Synthwave Mix".into(),
            ..Default::default()
        };
        let yt_pl_2 = Playlist {
            uid: 0,
            kind: 900_002,
            title: "Supermix".into(),
            ..Default::default()
        };
        store.upsert_yt_saved_playlist("PL_SYNTH", &yt_pl_1).unwrap();
        store
            .upsert_yt_saved_playlist("RDTMAK5uy_SUPER", &yt_pl_2)
            .unwrap();

        let saved_pls = store.load_yt_saved_playlists();
        assert_eq!(saved_pls.len(), 2);
        assert!(saved_pls.iter().any(|p| p.kind == 900_001 && p.title == "Synthwave Mix"));
        assert!(saved_pls.iter().any(|p| p.kind == 900_002 && p.title == "Supermix"));

        // Isolated from YM load_playlists()
        let ym_loaded = store.load_playlists();
        assert_eq!(ym_loaded.len(), 1);
        assert_eq!(ym_loaded[0].title, "YM Playlist");

        // Delete by kind returns true once, then false
        assert!(store.delete_yt_saved_playlist_by_kind(900_001).unwrap());
        assert!(!store.delete_yt_saved_playlist_by_kind(900_001).unwrap());
        let saved_after_del = store.load_yt_saved_playlists();
        assert_eq!(saved_after_del.len(), 1);
        assert_eq!(saved_after_del[0].kind, 900_002);
    }

    #[test]
    fn restored_liked_tracks_and_albums_round_trip_and_clear_on_logout() {
        use noctune_api::{Album, Track};
        let store = CacheStore::open_in_memory().unwrap();
        assert!(store.load_restored_liked_tracks().is_empty());
        assert!(store.load_restored_liked_albums().is_empty());

        let yt_track = Track::from_youtube("yt_only", "YT Song".into(), vec![], None, 120_000, None, false);
        store.save_yt_liked_tracks(std::slice::from_ref(&yt_track)).unwrap();

        let restored_track = Track {
            id: "600000000000001".into(),
            title: "Restored Track".into(),
            available: true,
            duration_ms: 195_000,
            ..Default::default()
        };
        let restored_album = Album {
            id: "2000000001".into(),
            title: "Restored Album".into(),
            year: Some(2024),
            available: Some(true),
            ..Default::default()
        };

        store
            .save_restored_liked_tracks(std::slice::from_ref(&restored_track))
            .unwrap();
        store
            .save_restored_liked_albums(std::slice::from_ref(&restored_album))
            .unwrap();

        assert_eq!(store.load_restored_liked_tracks(), vec![restored_track]);
        assert_eq!(store.load_restored_liked_albums(), vec![restored_album]);
        // Isolated from yt_liked_tracks
        assert_eq!(store.load_yt_liked_tracks().len(), 1);
        assert_eq!(store.load_yt_liked_tracks()[0].id, "yt:yt_only");

        store.clear_account_data().unwrap();
        assert!(store.load_restored_liked_tracks().is_empty());
        assert!(store.load_restored_liked_albums().is_empty());
        assert_eq!(store.load_yt_liked_tracks().len(), 1);
    }

    #[test]
    fn load_history_deduplicates_before_limit_and_clamps_usize_max() {
        use noctune_api::Track;
        let store = CacheStore::open_in_memory().unwrap();
        let t1 = Track { id: "h1".into(), title: "One".into(), ..Default::default() };
        let t2 = Track { id: "h2".into(), title: "Two".into(), ..Default::default() };
        let t3 = Track { id: "h3".into(), title: "Three".into(), ..Default::default() };

        store.record_history(&t1).unwrap();
        store.record_history(&t2).unwrap();
        store.record_history(&t3).unwrap();
        store.record_history(&t3).unwrap();
        store.record_history(&t3).unwrap();

        let top2 = store.load_history(2);
        assert_eq!(top2.len(), 2);
        assert_eq!(top2[0].id, "h3");
        assert_eq!(top2[1].id, "h2");

        let all = store.load_history(usize::MAX);
        assert_eq!(all.len(), 3);
        assert!(store.load_history(0).is_empty());
    }

    #[test]
    fn import_tags_and_ratings_clears_stale_ratings() {
        let store = CacheStore::open_in_memory().unwrap();
        store.set_track_rating("stale", 4).unwrap();
        store.set_track_rating("kept", 2).unwrap();

        let mut ratings = HashMap::new();
        ratings.insert("kept".to_string(), 5);
        store.import_tags_and_ratings(&HashMap::new(), &ratings).unwrap();

        let after = store.load_all_ratings();
        assert_eq!(after.get("kept"), Some(&5));
        assert!(!after.contains_key("stale"));
    }

    #[test]
    fn canonical_matching_rejects_version_variants_and_allows_inline_feat() {
        use super::is_canonical_track_match;

        for variant in [
            "Song (Live)",
            "Song (Remix)",
            "Song (Slowed)",
            "Song (Slowed + Reverb)",
            "Song (Acoustic)",
            "Song (Instrumental)",
            "Song (Cover)",
            "Song (feat. Guest) (Live)",
        ] {
            assert!(
                !is_canonical_track_match(
                    "Artist",
                    "Song",
                    200_000,
                    None,
                    "Artist",
                    variant,
                    200_000,
                    None,
                ),
                "must not match original to variant: {variant}"
            );
        }
        assert!(is_canonical_track_match(
            "Artist",
            "Song",
            200_000,
            None,
            "Artist",
            "Song feat. Guest",
            200_000,
            None,
        ));
        assert!(!is_canonical_track_match(
            "Artist",
            "Love",
            200_000,
            None,
            "Artist",
            "Love Story",
            200_000,
            None,
        ));
    }

    #[test]
    fn add_track_to_hybrid_playlist_propagates_corrupt_json_error() {
        use noctune_api::Track;
        let store = CacheStore::open_in_memory().unwrap();
        {
            let conn = store.conn.lock();
            conn.execute(
                "INSERT INTO hybrid_playlists (id, kind, title, description, cover_url, source_yt_playlist_id, tracks_json, updated_at)
                 VALUES ('bad-pl', 42, 'Corrupt', NULL, NULL, NULL, '{not-json', 1)",
                [],
            )
            .unwrap();
        }
        let err = store.add_track_to_hybrid_playlist(
            "bad-pl",
            Track { id: "t1".into(), title: "Track".into(), ..Default::default() },
        );
        assert!(err.is_err());
        let raw_json: String = store
            .conn
            .lock()
            .query_row(
                "SELECT tracks_json FROM hybrid_playlists WHERE id = 'bad-pl'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(raw_json, "{not-json");
    }

    #[test]
    fn ensure_cover_cached_rejects_empty_covers_dir() {
        let store = CacheStore::open_in_memory().unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let res = rt.block_on(store.ensure_cover_cached("https://i.ytimg.com/vi/abc/hqdefault.jpg"));
        assert!(res.is_err());
    }

    #[test]
    fn clear_account_data_prunes_orphan_tracks_and_keeps_referenced() {
        use super::HybridPlaylistRecord;
        use noctune_api::Track;
        let store = CacheStore::open_in_memory().unwrap();
        let orphan = Track { id: "orphan".into(), title: "Orphan".into(), ..Default::default() };
        let tagged = Track { id: "tagged".into(), title: "Tagged".into(), ..Default::default() };
        let hybrid = Track { id: "hybrid".into(), title: "Hybrid".into(), ..Default::default() };

        store.save_liked_tracks(1, &[orphan, tagged]).unwrap();
        store.add_track_tag("tagged", "keep").unwrap();
        store
            .save_hybrid_playlist(&HybridPlaylistRecord {
                id: "hp-keep".into(),
                kind: 0,
                title: "Keep".into(),
                description: None,
                cover_url: None,
                source_yt_playlist_id: None,
                tracks: vec![hybrid],
                updated_at: 1,
            })
            .unwrap();

        store.clear_account_data().unwrap();
        assert!(store.get_track("orphan").is_none());
        assert!(store.get_track("tagged").is_some());
        assert!(store.get_track("hybrid").is_some());
    }
}
