use rusqlite::{params, Connection};
use std::{path::Path, sync::Mutex};

pub struct Db(Mutex<Connection>);

pub struct DownloadRow {
    pub id: u32,
    pub url: String,
    pub path: String,
    pub total: Option<u64>,
    pub ranged: bool,
    pub status: String,
    pub headers: std::collections::HashMap<String, String>,
    pub kind: Option<String>,
    pub segments: Vec<(u64, u64, u64)>, // (start, end, done)
}

impl Db {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS downloads (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 url TEXT NOT NULL,
                 path TEXT NOT NULL,
                 total INTEGER,
                 ranged INTEGER NOT NULL,
                 status TEXT NOT NULL,
                 created_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
             CREATE TABLE IF NOT EXISTS segments (
                 download_id INTEGER NOT NULL REFERENCES downloads(id) ON DELETE CASCADE,
                 idx INTEGER NOT NULL,
                 seg_start INTEGER NOT NULL,
                 seg_end INTEGER NOT NULL,
                 done INTEGER NOT NULL,
                 PRIMARY KEY (download_id, idx)
             );",
        )?;
        // upgrade older databases; fails harmlessly if the column already exists
        conn.execute("ALTER TABLE downloads ADD COLUMN headers TEXT", [])
            .ok();
        conn.execute("ALTER TABLE downloads ADD COLUMN kind TEXT", [])
            .ok();
        Ok(Self(Mutex::new(conn)))
    }

    pub fn insert_download(
        &self,
        url: &str,
        path: &str,
        total: Option<u64>,
        ranged: bool,
        segments: &[(u64, u64)],
        headers: &std::collections::HashMap<String, String>,
        kind: &str,
    ) -> rusqlite::Result<u32> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT INTO downloads (url, path, total, ranged, status, headers, kind)
             VALUES (?1, ?2, ?3, ?4, 'downloading', ?5, ?6)",
            params![
                url,
                path,
                total.map(|t| t as i64),
                ranged as i64,
                serde_json::to_string(headers).unwrap_or_default(),
                kind
            ],
        )?;
        let id = tx.last_insert_rowid();
        for (i, (s, e)) in segments.iter().enumerate() {
            tx.execute(
                "INSERT INTO segments (download_id, idx, seg_start, seg_end, done)
                 VALUES (?1, ?2, ?3, ?4, 0)",
                params![id, i as i64, *s as i64, *e as i64],
            )?;
        }
        tx.commit()?;
        Ok(id as u32)
    }

    pub fn save_progress(&self, id: u32, status: &str, done: &[u64]) -> rusqlite::Result<()> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute(
            "UPDATE downloads SET status = ?1 WHERE id = ?2",
            params![status, id],
        )?;
        for (i, d) in done.iter().enumerate() {
            tx.execute(
                "UPDATE segments SET done = ?1 WHERE download_id = ?2 AND idx = ?3",
                params![*d as i64, id, i as i64],
            )?;
        }
        tx.commit()
    }

    pub fn delete_download(&self, id: u32) -> rusqlite::Result<()> {
        self.0
            .lock()
            .unwrap()
            .execute("DELETE FROM downloads WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn load_all(&self) -> rusqlite::Result<Vec<DownloadRow>> {
        let conn = self.0.lock().unwrap();
        let mut stmt =
            conn.prepare("SELECT id, url, path, total, ranged, status, headers, kind FROM downloads ORDER BY id")?;
        let mut rows: Vec<DownloadRow> = stmt
            .query_map([], |r| {
                Ok(DownloadRow {
                    id: r.get(0)?,
                    url: r.get(1)?,
                    path: r.get(2)?,
                    total: r.get::<_, Option<i64>>(3)?.map(|t| t as u64),
                    ranged: r.get::<_, i64>(4)? != 0,
                    status: r.get(5)?,
                    headers: r
                        .get::<_, Option<String>>(6)?
                        .and_then(|s| serde_json::from_str(&s).ok())
                        .unwrap_or_default(),
                    kind: r.get(7)?,
                    segments: Vec::new(),
                })
            })?
            .collect::<Result<_, _>>()?;

        let mut seg_stmt = conn.prepare(
            "SELECT seg_start, seg_end, done FROM segments WHERE download_id = ?1 ORDER BY idx",
        )?;
        for row in rows.iter_mut() {
            row.segments = seg_stmt
                .query_map([row.id], |r| {
                    Ok((
                        r.get::<_, i64>(0)? as u64,
                        r.get::<_, i64>(1)? as u64,
                        r.get::<_, i64>(2)? as u64,
                    ))
                })?
                .collect::<Result<_, _>>()?;
        }
        Ok(rows)
    }
}