use crate::settings::{cache_dir, data_dir};
use anyhow::Result;
use chrono::Utc;
use parking_lot::{Mutex, RwLock};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use noctune_api::{Playlist, Track};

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
             CREATE TABLE IF NOT EXISTS track_tags (
                 track_id TEXT NOT NULL,
                 tag TEXT NOT NULL,
                 PRIMARY KEY (track_id, tag)
             );
             CREATE TABLE IF NOT EXISTS track_ratings (
                 track_id TEXT PRIMARY KEY,
                 rating INTEGER NOT NULL
             );",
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
        let conn = self.conn.lock();
        let mut out = Vec::new();
        if let Ok(mut stmt) = conn.prepare("SELECT json FROM playlists ORDER BY rowid ASC")
            && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for json in rows.flatten() {
                    if let Ok(p) = serde_json::from_str::<Playlist>(&json) {
                        out.push(p);
                    }
                }
            }
        out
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
        let conn = self.conn.lock();
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT t.json FROM history h JOIN tracks t ON h.track_id = t.id ORDER BY h.id DESC LIMIT ?1",
        )
            && let Ok(rows) = stmt.query_map([limit as i64], |r| r.get::<_, String>(0)) {
                for json in rows.flatten() {
                    if let Ok(t) = serde_json::from_str::<Track>(&json)
                        && seen.insert(t.id.clone()) {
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
        let conn = self.conn.lock();
        conn.query_row(
            "SELECT track_id, file_path, codec, size_bytes FROM offline_tracks WHERE track_id = ?1",
            [track_id],
            |r| {
                Ok(OfflineEntry {
                    track_id: r.get(0)?,
                    file_path: PathBuf::from(r.get::<_, String>(1)?),
                    codec: r.get(2)?,
                    size_bytes: r.get::<_, i64>(3)? as u64,
                })
            },
        )
        .ok()
        .filter(|e| e.file_path.exists())
    }

    pub fn list_offline_tracks(&self) -> Vec<(Track, OfflineEntry)> {
        let conn = self.conn.lock();
        let mut out = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT t.json, o.track_id, o.file_path, o.codec, o.size_bytes
             FROM offline_tracks o JOIN tracks t ON o.track_id = t.id
             ORDER BY o.downloaded_at DESC",
        )
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    OfflineEntry {
                        track_id: r.get(1)?,
                        file_path: PathBuf::from(r.get::<_, String>(2)?),
                        codec: r.get(3)?,
                        size_bytes: r.get::<_, i64>(4)? as u64,
                    },
                ))
            }) {
                for item in rows.flatten() {
                    if item.1.file_path.exists()
                        && let Ok(t) = serde_json::from_str::<Track>(&item.0) {
                            out.push((t, item.1));
                        }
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

    /// Download cover image to disk cache if missing and return its local path.
    pub async fn ensure_cover_cached(&self, url: &str) -> Result<PathBuf> {
        let stem = Self::cover_cache_stem(url);
        let path = self.covers_dir.join(format!("{stem}.jpg"));
        if path.exists() {
            if let Ok(head) = std::fs::read(&path)
                && is_valid_image_bytes(&head) {
                    self.cover_index.write().insert(stem);
                    return Ok(path);
                }
            let _ = std::fs::remove_file(&path);
            self.cover_index.write().remove(&stem);
        }
        let resp = self.http.get(url).send().await?.error_for_status()?;
        let bytes = resp.bytes().await?;
        if !is_valid_image_bytes(&bytes) {
            anyhow::bail!("cover response is not a valid image ({} bytes)", bytes.len());
        }
        let tmp = path.with_extension("tmp");
        tokio::fs::write(&tmp, &bytes).await?;
        tokio::fs::rename(&tmp, &path).await?;
        self.cover_index.write().insert(stem);
        Ok(path)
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
            let entry = entry?;
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str())
                .and_then(|n| n.strip_suffix(".jpg")) else { continue };
            if name.len() != 24 || !name.bytes().all(|c| c.is_ascii_hexdigit()) {
                continue;
            }
            let meta = entry.metadata()?;
            if !meta.is_file() { continue; }
            total = total.saturating_add(meta.len());
            files.push((meta.modified()?, path, meta.len()));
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
        let mut existing: std::collections::HashSet<(String, i64)> =
            std::collections::HashSet::new();
        {
            let mut stmt = tx.prepare("SELECT track_id, played_at FROM play_events")?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })?;
            for pair in rows.flatten() {
                existing.insert(pair);
            }
        }
        let mut inserted = 0usize;
        {
            let mut ins = tx.prepare(
                "INSERT INTO play_events (track_id, title, artist, duration_secs, played_secs, skipped, bpm, played_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for ev in incoming {
                if ev.track_id.trim().is_empty() || ev.played_at <= 0 {
                    continue;
                }
                if existing.insert((ev.track_id.clone(), ev.played_at)) {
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
            let mut del_stmt = tx.prepare("DELETE FROM track_ratings WHERE track_id = ?1")?;
            let mut up_stmt = tx.prepare(
                "INSERT OR REPLACE INTO track_ratings (track_id, rating) VALUES (?1, ?2)",
            )?;
            for (tid, &rating) in ratings {
                if rating == 0 {
                    del_stmt.execute([tid])?;
                } else {
                    up_stmt.execute(params![tid, rating.min(5) as i64])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }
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
}
