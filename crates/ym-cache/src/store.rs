use crate::settings::{cache_dir, data_dir};
use anyhow::Result;
use chrono::Utc;
use parking_lot::Mutex;
use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::PathBuf;
use ym_api::{Playlist, Track};

#[derive(Debug, Clone)]
pub struct OfflineEntry {
    pub track_id: String,
    pub file_path: PathBuf,
    pub codec: String,
    pub size_bytes: u64,
}

pub struct CacheStore {
    conn: Mutex<Connection>,
    covers_dir: PathBuf,
    offline_dir: PathBuf,
    http: reqwest::Client,
}

impl CacheStore {
    pub fn open() -> Result<Self> {
        let ddir = data_dir();
        let cdir = cache_dir().join("covers");
        let odir = ddir.join("offline");
        std::fs::create_dir_all(&ddir)?;
        std::fs::create_dir_all(&cdir)?;
        std::fs::create_dir_all(&odir)?;

        let db_path = ddir.join("library.db");
        let conn = Connection::open(db_path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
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
             );",
        )?;

        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(12))
            .build()?;

        Ok(Self {
            conn: Mutex::new(conn),
            covers_dir: cdir,
            offline_dir: odir,
            http,
        })
    }

    pub fn covers_dir(&self) -> &PathBuf {
        &self.covers_dir
    }

    pub fn offline_dir(&self) -> &PathBuf {
        &self.offline_dir
    }

    pub fn get_meta(&self, key: &str) -> Option<String> {
        let conn = self.conn.lock();
        conn.query_row("SELECT value FROM kv_meta WHERE key = ?1", [key], |r| r.get(0))
            .ok()
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let conn = self.conn.lock();
        conn.execute(
            "INSERT OR REPLACE INTO kv_meta (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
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
        ) {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for json in rows.flatten() {
                    if let Ok(t) = serde_json::from_str::<Track>(&json) {
                        out.push(t);
                    }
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
        if let Ok(mut stmt) = conn.prepare("SELECT json FROM playlists ORDER BY rowid ASC") {
            if let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0)) {
                for json in rows.flatten() {
                    if let Ok(p) = serde_json::from_str::<Playlist>(&json) {
                        out.push(p);
                    }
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
        ) {
            if let Ok(rows) = stmt.query_map([limit as i64], |r| r.get::<_, String>(0)) {
                for json in rows.flatten() {
                    if let Ok(t) = serde_json::from_str::<Track>(&json) {
                        if seen.insert(t.id.clone()) {
                            out.push(t);
                        }
                    }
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
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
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
                    if item.1.file_path.exists() {
                        if let Ok(t) = serde_json::from_str::<Track>(&item.0) {
                            out.push((t, item.1));
                        }
                    }
                }
            }
        }
        out
    }

    pub fn remove_offline_track(&self, track_id: &str) -> Result<()> {
        if let Some(entry) = self.get_offline_track(track_id) {
            let _ = std::fs::remove_file(&entry.file_path);
        }
        let conn = self.conn.lock();
        conn.execute("DELETE FROM offline_tracks WHERE track_id = ?1", [track_id])?;
        Ok(())
    }

    pub fn cover_cache_path(&self, url: &str) -> PathBuf {
        let mut hasher = Sha256::new();
        hasher.update(url.as_bytes());
        let hash = hex::encode(hasher.finalize());
        self.covers_dir.join(format!("{}.jpg", &hash[..24]))
    }

    /// Download cover image to disk cache if missing and return its local path.
    pub async fn ensure_cover_cached(&self, url: &str) -> Result<PathBuf> {
        let path = self.cover_cache_path(url);
        if path.exists() {
            if let Ok(head) = std::fs::read(&path) {
                if is_valid_image_bytes(&head) {
                    return Ok(path);
                }
            }
            let _ = std::fs::remove_file(&path);
        }
        let resp = self.http.get(url).send().await?.error_for_status()?;
        let bytes = resp.bytes().await?;
        if !is_valid_image_bytes(&bytes) {
            anyhow::bail!("cover response is not a valid image ({} bytes)", bytes.len());
        }
        let tmp = path.with_extension("tmp");
        tokio::fs::write(&tmp, &bytes).await?;
        tokio::fs::rename(&tmp, &path).await?;
        Ok(path)
    }

    pub fn cache_usage_bytes(&self) -> (u64, u64) {
        let covers = dir_size(&self.covers_dir);
        let offline = dir_size(&self.offline_dir);
        (covers, offline)
    }

    pub fn clear_cover_cache(&self) -> Result<()> {
        if let Ok(entries) = std::fs::read_dir(&self.covers_dir) {
            for e in entries.flatten() {
                let _ = std::fs::remove_file(e.path());
            }
        }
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

fn dir_size(path: &PathBuf) -> u64 {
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
