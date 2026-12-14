use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use otx_core::{AppSettings, Channel, HistoryEntry, MediaSource, PlaylistSummary, VideoItem};
use rusqlite::{params, Connection};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;

pub struct Database {
    conn: Connection,
}

#[derive(Deserialize)]
struct LegacySubRecord {
    id: String,
    name: String,
    #[serde(rename = "thumbnail")]
    avatar_url: Option<String>,
}

impl Database {
    pub fn open<P: AsRef<Path>>(path: P) -> Result<Self> {
        let conn = Connection::open(path).context("failed to open SQLite database")?;
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
        let db = Self { conn };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS subscriptions (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                source TEXT NOT NULL,
                avatar_url TEXT,
                added_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS playlists (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS playlist_items (
                playlist_id TEXT NOT NULL,
                video_id TEXT NOT NULL,
                title TEXT NOT NULL,
                channel_id TEXT NOT NULL,
                channel_name TEXT NOT NULL,
                thumbnail_url TEXT,
                duration_secs INTEGER,
                added_at TEXT NOT NULL,
                PRIMARY KEY (playlist_id, video_id),
                FOREIGN KEY (playlist_id) REFERENCES playlists(id) ON DELETE CASCADE
            );

            CREATE TABLE IF NOT EXISTS watch_history (
                video_id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                channel_id TEXT NOT NULL,
                channel_name TEXT NOT NULL,
                source TEXT NOT NULL,
                duration_secs INTEGER,
                thumbnail_url TEXT,
                progress_secs INTEGER NOT NULL DEFAULT 0,
                watched_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS settings (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                json_blob TEXT NOT NULL
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS history_fts USING fts5(
                video_id UNINDEXED,
                title,
                channel_name,
                content='watch_history',
                content_rowid='rowid'
            );

            CREATE TRIGGER IF NOT EXISTS history_ai AFTER INSERT ON watch_history BEGIN
                INSERT INTO history_fts(rowid, video_id, title, channel_name)
                VALUES (new.rowid, new.video_id, new.title, new.channel_name);
            END;
            "#,
        )?;

        let now = Utc::now().to_rfc3339();
        for (id, name) in [
            ("study", "Study"),
            ("music", "Music"),
            ("watch-queue", "Watch Queue"),
        ] {
            self.conn.execute(
                "INSERT OR IGNORE INTO playlists (id, name, created_at) VALUES (?1, ?2, ?3)",
                params![id, name, now],
            )?;
        }

        Ok(())
    }

    pub fn create_playlist(&self, name: &str) -> Result<PlaylistSummary> {
        let clean = name.trim();
        let slug: String = clean
            .to_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let id = format!("{}-{}", slug.trim_matches('-'), Utc::now().timestamp_millis());
        self.conn.execute(
            "INSERT INTO playlists (id, name, created_at) VALUES (?1, ?2, ?3)",
            params![id, clean, Utc::now().to_rfc3339()],
        )?;
        Ok(PlaylistSummary {
            id,
            name: clean.to_string(),
            count: 0,
        })
    }

    pub fn list_playlists(&self) -> Result<Vec<PlaylistSummary>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.name, COUNT(pi.video_id)
             FROM playlists p
             LEFT JOIN playlist_items pi ON p.id = pi.playlist_id
             GROUP BY p.id, p.name
             ORDER BY p.rowid ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(PlaylistSummary {
                id: row.get(0)?,
                name: row.get(1)?,
                count: row.get::<_, i64>(2)? as usize,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn add_to_playlist(&self, playlist_id: &str, video: &VideoItem) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO playlist_items
             (playlist_id, video_id, title, channel_id, channel_name, thumbnail_url, duration_secs, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                playlist_id,
                video.id,
                video.title,
                video.channel_id,
                video.channel_name,
                video.thumbnail_url,
                video.duration_secs.map(|v| v as i64),
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(())
    }

    pub fn delete_playlist(&self, playlist_id: &str) -> Result<()> {
        if matches!(playlist_id, "study" | "music" | "watch-queue") {
            return Ok(());
        }
        self.conn.execute("DELETE FROM playlists WHERE id = ?1", params![playlist_id])?;
        Ok(())
    }

    pub fn clear_history(&self) -> Result<()> {
        self.conn.execute_batch("DELETE FROM watch_history; DELETE FROM history_fts;")?;
        Ok(())
    }

    pub fn move_playlist_item(&mut self, playlist_id: &str, video_id: &str, direction: i32) -> Result<()> {
        let mut videos = self.get_playlist_videos(playlist_id)?;
        let Some(pos) = videos.iter().position(|v| v.id == video_id) else {
            return Ok(());
        };
        let new_pos = if direction < 0 {
            pos.saturating_sub(1)
        } else {
            (pos + 1).min(videos.len().saturating_sub(1))
        };
        if pos == new_pos {
            return Ok(());
        }
        videos.swap(pos, new_pos);
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM playlist_items WHERE playlist_id = ?1", params![playlist_id])?;
        let base_time = Utc::now();
        for (idx, v) in videos.iter().enumerate() {
            let ts = (base_time + chrono::Duration::milliseconds(idx as i64)).to_rfc3339();
            tx.execute(
                "INSERT INTO playlist_items
                 (playlist_id, video_id, title, channel_id, channel_name, thumbnail_url, duration_secs, added_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    playlist_id,
                    v.id,
                    v.title,
                    v.channel_id,
                    v.channel_name,
                    v.thumbnail_url,
                    v.duration_secs.map(|d| d as i64),
                    ts
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn remove_from_playlist(&self, playlist_id: &str, video_id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM playlist_items WHERE playlist_id = ?1 AND video_id = ?2",
            params![playlist_id, video_id],
        )?;
        Ok(())
    }

    pub fn get_playlist_videos(&self, playlist_id: &str) -> Result<Vec<VideoItem>> {
        let mut stmt = self.conn.prepare(
            "SELECT video_id, title, channel_id, channel_name, thumbnail_url, duration_secs
             FROM playlist_items WHERE playlist_id = ?1 ORDER BY added_at ASC",
        )?;
        let rows = stmt.query_map(params![playlist_id], |row| {
            Ok(VideoItem {
                id: row.get(0)?,
                title: row.get(1)?,
                channel_id: row.get(2)?,
                channel_name: row.get(3)?,
                source: MediaSource::YouTube,
                duration_secs: row.get::<_, Option<i64>>(5)?.map(|v| v as u64),
                view_count: None,
                published_at: None,
                thumbnail_url: row.get(4)?,
                is_short: false,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn get_settings(&self) -> Result<AppSettings> {
        let mut stmt = self
            .conn
            .prepare("SELECT json_blob FROM settings WHERE id = 1")?;
        let res = stmt.query_row([], |row| row.get::<_, String>(0));
        match res {
            Ok(raw) => Ok(serde_json::from_str(&raw).unwrap_or_default()),
            Err(_) => Ok(AppSettings::default()),
        }
    }

    pub fn save_settings(&self, settings: &AppSettings) -> Result<()> {
        let raw = serde_json::to_string(settings)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO settings (id, json_blob) VALUES (1, ?1)",
            params![raw],
        )?;
        Ok(())
    }

    pub fn add_subscription(&self, channel: &Channel) -> Result<()> {
        let source_str = serde_json::to_string(&channel.source)?;
        self.conn.execute(
            "INSERT OR REPLACE INTO subscriptions (id, name, source, avatar_url, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                channel.id,
                channel.name,
                source_str,
                channel.avatar_url,
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(())
    }

    pub fn remove_subscription(&self, channel_id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM subscriptions WHERE id = ?1",
            params![channel_id],
        )?;
        Ok(())
    }

    pub fn list_subscriptions(&self) -> Result<Vec<Channel>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, source, avatar_url FROM subscriptions ORDER BY name ASC")?;
        let rows = stmt.query_map([], |row| {
            let source_raw: String = row.get(2)?;
            let source: MediaSource =
                serde_json::from_str(&source_raw).unwrap_or(MediaSource::YouTube);
            Ok(Channel {
                id: row.get(0)?,
                name: row.get(1)?,
                source,
                avatar_url: row.get(3)?,
                subscriber_count: None,
            })
        })?;

        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn import_ndjson_subscriptions(&mut self, raw_ndjson: &str) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut imported = 0;

        for line in raw_ndjson.lines().filter(|l| !l.trim().is_empty()) {
            if let Ok(rec) = serde_json::from_str::<LegacySubRecord>(line) {
                tx.execute(
                    "INSERT OR IGNORE INTO subscriptions (id, name, source, avatar_url, added_at)
                     VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![
                        rec.id,
                        rec.name,
                        "\"you_tube\"",
                        rec.avatar_url,
                        Utc::now().to_rfc3339()
                    ],
                )?;
                imported += 1;
            }
        }
        tx.commit()?;
        Ok(imported)
    }

    pub fn record_history(&self, entry: &HistoryEntry) -> Result<()> {
        let source_str = serde_json::to_string(&entry.video.source)?;
        self.conn.execute(
            "INSERT INTO watch_history
             (video_id, title, channel_id, channel_name, source, duration_secs, thumbnail_url, progress_secs, watched_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(video_id) DO UPDATE SET
               title = excluded.title,
               watched_at = excluded.watched_at,
               duration_secs = COALESCE(excluded.duration_secs, watch_history.duration_secs)",
            params![
                entry.video.id,
                entry.video.title,
                entry.video.channel_id,
                entry.video.channel_name,
                source_str,
                entry.video.duration_secs.map(|v| v as i64),
                entry.video.thumbnail_url,
                entry.progress_secs as i64,
                entry.watched_at.to_rfc3339(),
            ],
        )?;
        Ok(())
    }

    pub fn update_progress(&self, video_id: &str, progress_secs: u64, duration_secs: Option<u64>) -> Result<()> {
        self.conn.execute(
            "UPDATE watch_history
             SET progress_secs = ?2,
                 duration_secs = COALESCE(?3, duration_secs),
                 watched_at = ?4
             WHERE video_id = ?1",
            params![
                video_id,
                progress_secs as i64,
                duration_secs.map(|d| d as i64),
                Utc::now().to_rfc3339()
            ],
        )?;
        Ok(())
    }

    pub fn get_progress(&self, video_id: &str) -> Result<u64> {
        let mut stmt = self
            .conn
            .prepare("SELECT progress_secs FROM watch_history WHERE video_id = ?1")?;
        let res = stmt.query_row(params![video_id], |row| row.get::<_, i64>(0));
        Ok(res.unwrap_or(0).max(0) as u64)
    }

    pub fn progress_map(&self) -> Result<HashMap<String, (u64, u64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT video_id, progress_secs, COALESCE(duration_secs, 0)
             FROM watch_history WHERE progress_secs > 0",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                (row.get::<_, i64>(1)? as u64, row.get::<_, i64>(2)? as u64),
            ))
        })?;
        let mut map = HashMap::new();
        for item in rows.flatten() {
            map.insert(item.0, item.1);
        }
        Ok(map)
    }

    pub fn list_recent_history(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        let mut stmt = self.conn.prepare(
            "SELECT video_id, title, channel_id, channel_name, source, duration_secs, thumbnail_url, progress_secs, watched_at
             FROM watch_history ORDER BY watched_at DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |row| {
            let source_raw: String = row.get(4)?;
            let watched_raw: String = row.get(8)?;
            let watched_at = DateTime::parse_from_rfc3339(&watched_raw)
                .map(|d| d.with_timezone(&Utc))
                .unwrap_or_else(|_| Utc::now());
            Ok(HistoryEntry {
                video: VideoItem {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    channel_id: row.get(2)?,
                    channel_name: row.get(3)?,
                    source: serde_json::from_str(&source_raw).unwrap_or(MediaSource::YouTube),
                    duration_secs: row.get::<_, Option<i64>>(5)?.map(|v| v as u64),
                    view_count: None,
                    published_at: None,
                    thumbnail_url: row.get(6)?,
                    is_short: false,
                },
                watched_at,
                progress_secs: row.get::<_, i64>(7)? as u64,
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn search_history(&self, query: &str, limit: usize) -> Result<Vec<VideoItem>> {
        if query == "*" {
            return Ok(self
                .list_recent_history(limit)?
                .into_iter()
                .map(|h| h.video)
                .collect());
        }
        let mut stmt = self.conn.prepare(
            "SELECT h.video_id, h.title, h.channel_id, h.channel_name, h.source, h.duration_secs, h.thumbnail_url
             FROM history_fts f
             JOIN watch_history h ON h.rowid = f.rowid
             WHERE history_fts MATCH ?1
             ORDER BY rank LIMIT ?2",
        )?;

        let rows = stmt.query_map(params![query, limit as i64], |row| {
            let source_raw: String = row.get(4)?;
            Ok(VideoItem {
                id: row.get(0)?,
                title: row.get(1)?,
                channel_id: row.get(2)?,
                channel_name: row.get(3)?,
                source: serde_json::from_str(&source_raw).unwrap_or(MediaSource::YouTube),
                duration_secs: row.get::<_, Option<i64>>(5)?.map(|v| v as u64),
                view_count: None,
                published_at: None,
                thumbnail_url: row.get(6)?,
                is_short: false,
            })
        })?;

        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }
}
