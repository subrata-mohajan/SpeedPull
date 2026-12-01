//! The download list (queue + history) in the `downloads` table of the state database.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", content = "message", rename_all = "camelCase")]
pub enum Status {
    Waiting,
    Running,
    Paused,
    Done,
    Failed(String),
}

impl Status {
    fn encode(&self) -> String {
        match self {
            Status::Waiting => "waiting".into(),
            Status::Running => "running".into(),
            Status::Paused => "paused".into(),
            Status::Done => "done".into(),
            Status::Failed(m) => format!("failed:{m}"),
        }
    }

    fn decode(s: &str) -> Status {
        match s {
            "waiting" => Status::Waiting,
            "running" => Status::Running,
            "paused" => Status::Paused,
            "done" => Status::Done,
            other => Status::Failed(other.strip_prefix("failed:").unwrap_or(other).into()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub id: i64,
    pub url: String,
    pub path: PathBuf,
    pub size: Option<u64>,
    pub status: Status,
    /// Unix seconds.
    pub added_at: i64,
    pub finished_at: Option<i64>,
}

pub(crate) fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

pub(crate) struct History {
    db: Mutex<Connection>,
}

impl History {
    pub fn open(path: &Path) -> rusqlite::Result<History> {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let db = Connection::open(path)?;
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS downloads (
                id INTEGER PRIMARY KEY AUTOINCREMENT, url TEXT NOT NULL, path TEXT NOT NULL, size INTEGER,
                status TEXT NOT NULL, added_at INTEGER NOT NULL, finished_at INTEGER)",
        )?;
        Ok(History { db: Mutex::new(db) })
    }

    pub fn add(&self, url: &str, path: &Path) -> rusqlite::Result<i64> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO downloads (url, path, status, added_at) VALUES (?1, ?2, ?3, ?4)",
            params![url, path.to_string_lossy(), Status::Waiting.encode(), now()],
        )?;
        Ok(db.last_insert_rowid())
    }

    pub fn set_status(&self, id: i64, status: &Status) {
        let db = self.db.lock().unwrap();
        let finished = matches!(status, Status::Done).then(now);
        let _ = db.execute(
            "UPDATE downloads SET status = ?2, finished_at = COALESCE(?3, finished_at) WHERE id = ?1",
            params![id, status.encode(), finished],
        );
    }

    pub fn set_size(&self, id: i64, size: u64) {
        let db = self.db.lock().unwrap();
        let _ = db.execute("UPDATE downloads SET size = ?2 WHERE id = ?1", params![id, size as i64]);
    }

    pub fn set_path(&self, id: i64, path: &Path) {
        let db = self.db.lock().unwrap();
        let _ = db.execute("UPDATE downloads SET path = ?2 WHERE id = ?1", params![id, path.to_string_lossy()]);
    }

    pub fn remove(&self, id: i64) {
        let db = self.db.lock().unwrap();
        let _ = db.execute("DELETE FROM downloads WHERE id = ?1", params![id]);
    }

    /// Oldest first.
    pub fn list(&self) -> Vec<Item> {
        let db = self.db.lock().unwrap();
        let Ok(mut q) =
            db.prepare("SELECT id, url, path, size, status, added_at, finished_at FROM downloads ORDER BY id")
        else {
            return Vec::new();
        };
        q.query_map([], |r| {
            Ok(Item {
                id: r.get(0)?,
                url: r.get(1)?,
                path: PathBuf::from(r.get::<_, String>(2)?),
                size: r.get::<_, Option<i64>>(3)?.map(|s| s as u64),
                status: Status::decode(&r.get::<_, String>(4)?),
                added_at: r.get(5)?,
                finished_at: r.get(6)?,
            })
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
    }
}
