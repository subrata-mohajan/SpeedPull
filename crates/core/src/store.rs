//! SQLite state: resume positions per download, and the best connection count per host.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::{params, Connection, OptionalExtension};

use crate::segments::Segment;
use crate::Error;

/// Identity of one download: what was fetched, where to, and which version of the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub url: String,
    pub path: PathBuf,
    pub size: u64,
    pub etag: Option<String>,
}

pub struct Store {
    db: Mutex<Connection>,
}

impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Error::Io(format!("state database: {e}"))
    }
}

fn path_key(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

impl Store {
    pub fn open(path: &Path) -> Result<Store, Error> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let db = Connection::open(path)?;
        // The app's manager uses the same file; wait instead of failing when it is busy.
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS jobs (url TEXT, path TEXT, size INTEGER, etag TEXT, PRIMARY KEY (url, path));
             CREATE TABLE IF NOT EXISTS segments (url TEXT, path TEXT, idx INTEGER, start INTEGER, end_ INTEGER, pos INTEGER);
             CREATE TABLE IF NOT EXISTS hosts (host TEXT PRIMARY KEY, best_conns INTEGER);
             CREATE TABLE IF NOT EXISTS net_max (network TEXT, host TEXT, bps REAL, PRIMARY KEY (network, host));",
        )?;
        Ok(Store { db: Mutex::new(db) })
    }

    /// Replaces the saved state of this job in one transaction.
    pub fn save(&self, job: &Job, segs: &[Segment]) -> Result<(), Error> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let path = path_key(&job.path);
        tx.execute(
            "INSERT OR REPLACE INTO jobs (url, path, size, etag) VALUES (?1, ?2, ?3, ?4)",
            params![job.url, path, job.size as i64, job.etag],
        )?;
        tx.execute("DELETE FROM segments WHERE url = ?1 AND path = ?2", params![job.url, path])?;
        for (i, s) in segs.iter().enumerate() {
            tx.execute(
                "INSERT INTO segments (url, path, idx, start, end_, pos) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![job.url, path, i as i64, s.start as i64, s.end as i64, s.pos as i64],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load(&self, url: &str, path: &Path) -> Result<Option<(Job, Vec<Segment>)>, Error> {
        let db = self.db.lock().unwrap();
        let key = path_key(path);
        let job = db
            .query_row("SELECT size, etag FROM jobs WHERE url = ?1 AND path = ?2", params![url, key], |r| {
                Ok(Job { url: url.into(), path: path.into(), size: r.get::<_, i64>(0)? as u64, etag: r.get(1)? })
            })
            .optional()?;
        let Some(job) = job else { return Ok(None) };
        let mut q = db.prepare("SELECT start, end_, pos FROM segments WHERE url = ?1 AND path = ?2 ORDER BY idx")?;
        let segs = q
            .query_map(params![url, key], |r| {
                Ok(Segment {
                    start: r.get::<_, i64>(0)? as u64,
                    end: r.get::<_, i64>(1)? as u64,
                    pos: r.get::<_, i64>(2)? as u64,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Some((job, segs)))
    }

    pub fn clear(&self, url: &str, path: &Path) -> Result<(), Error> {
        let db = self.db.lock().unwrap();
        let key = path_key(path);
        db.execute("DELETE FROM jobs WHERE url = ?1 AND path = ?2", params![url, key])?;
        db.execute("DELETE FROM segments WHERE url = ?1 AND path = ?2", params![url, key])?;
        Ok(())
    }

    /// Keeps the highest average speed seen on `network` while downloading from `host`.
    pub fn record_net_max(&self, network: &str, host: &str, bps: f64) -> Result<(), Error> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO net_max (network, host, bps) VALUES (?1, ?2, ?3)
             ON CONFLICT (network, host) DO UPDATE SET bps = MAX(bps, excluded.bps)",
            params![network, host, bps],
        )?;
        Ok(())
    }

    /// (host, best bytes/s) pairs measured on `network`.
    pub fn net_max(&self, network: &str) -> Result<Vec<(String, f64)>, Error> {
        let db = self.db.lock().unwrap();
        let mut q = db.prepare("SELECT host, bps FROM net_max WHERE network = ?1")?;
        let rows = q.query_map(params![network], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn best_conns(&self, host: &str) -> Result<Option<usize>, Error> {
        let db = self.db.lock().unwrap();
        Ok(db
            .query_row("SELECT best_conns FROM hosts WHERE host = ?1", params![host], |r| r.get::<_, i64>(0))
            .optional()?
            .map(|n| n as usize))
    }

    pub fn set_best_conns(&self, host: &str, n: usize) -> Result<(), Error> {
        let db = self.db.lock().unwrap();
        db.execute("INSERT OR REPLACE INTO hosts (host, best_conns) VALUES (?1, ?2)", params![host, n as i64])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::segments::Segment;
    use std::path::PathBuf;

    fn temp_store(name: &str) -> Store {
        let p = std::env::temp_dir().join(format!("sp-store-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&p);
        Store::open(&p).unwrap()
    }

    fn job() -> Job {
        Job { url: "http://x/f".into(), path: PathBuf::from("C:/d/f.bin"), size: 300, etag: Some("\"v1\"".into()) }
    }

    #[test]
    fn save_then_load_roundtrip() {
        let s = temp_store("rt");
        let segs = vec![Segment { start: 0, end: 100, pos: 40 }, Segment { start: 100, end: 300, pos: 300 }];
        s.save(&job(), &segs).unwrap();
        s.save(&job(), &segs).unwrap(); // overwrite, no duplicates
        let (j, got) = s.load("http://x/f", &PathBuf::from("C:/d/f.bin")).unwrap().unwrap();
        assert_eq!(j, job());
        assert_eq!(got, segs);
    }

    #[test]
    fn clear_removes_job() {
        let s = temp_store("clear");
        s.save(&job(), &[Segment { start: 0, end: 300, pos: 5 }]).unwrap();
        s.clear("http://x/f", &PathBuf::from("C:/d/f.bin")).unwrap();
        assert_eq!(s.load("http://x/f", &PathBuf::from("C:/d/f.bin")).unwrap(), None);
    }

    #[test]
    fn net_max_roundtrip() {
        let s = temp_store("netmax");
        s.record_net_max("eth/aa", "a.com:443", 50.0).unwrap();
        s.record_net_max("eth/aa", "a.com:443", 40.0).unwrap(); // lower: keeps 50
        s.record_net_max("eth/aa", "b.com:443", 70.0).unwrap();
        let mut got = s.net_max("eth/aa").unwrap();
        got.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(got, vec![("a.com:443".to_string(), 50.0), ("b.com:443".to_string(), 70.0)]);
        assert!(s.net_max("wifi/bb").unwrap().is_empty());
    }

    #[test]
    fn host_memory_roundtrip() {
        let s = temp_store("host");
        assert_eq!(s.best_conns("example.com").unwrap(), None);
        s.set_best_conns("example.com", 12).unwrap();
        s.set_best_conns("example.com", 9).unwrap();
        assert_eq!(s.best_conns("example.com").unwrap(), Some(9));
    }
}
