//! Download queue, history, settings and restart recovery for the SpeedPull app.
//! No UI here, so all of it is testable without a window.

mod history;
mod settings;

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde::Serialize;
use speedpull_core::doctor::Verdict;
use speedpull_core::engine::{download, Options, Progress, Source};
use speedpull_core::naming::free_path_with;
use speedpull_core::netif::list_networks;
use speedpull_core::probe::suggest_name;
use speedpull_core::Error;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

pub use history::{Item, Status};
pub use settings::Settings;

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetInfo {
    pub id: String,
    pub conns: usize,
    pub bps: f64,
}

/// Live numbers of one running download.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemProgress {
    pub id: i64,
    pub done: u64,
    pub total: Option<u64>,
    pub bps: f64,
    pub conns: usize,
    pub per_network: Vec<NetInfo>,
    /// "serverLimitsConnections" | "diskBound" | "lineFull" | "serverSpeedLimit" | "fullSpeed"
    pub doctor: String,
    /// Only for "lineFull".
    pub line_percent: Option<u8>,
}

/// Sent once per second while anything runs.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub items: Vec<ItemProgress>,
    pub total_bps: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Intent {
    Run,
    Pause,
    Cancel,
    /// App is closing: leave the item marked Running so the next start resumes it.
    Shutdown,
}

struct Run {
    cancel: CancellationToken,
    intent: Arc<Mutex<Intent>>,
    handle: Option<JoinHandle<()>>,
}

struct Inner {
    db_path: PathBuf,
    history: history::History,
    settings: Mutex<Settings>,
    running: Mutex<HashMap<i64, Run>>,
    progress: Mutex<HashMap<i64, ItemProgress>>,
}

pub struct Manager {
    inner: Arc<Inner>,
}

fn part_of(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".part");
    s.into()
}

fn doctor_code(v: Verdict) -> (String, Option<u8>) {
    match v {
        Verdict::ServerLimitsConnections => ("serverLimitsConnections".into(), None),
        Verdict::DiskBound => ("diskBound".into(), None),
        Verdict::LineFull { percent } => ("lineFull".into(), Some(percent)),
        Verdict::ServerSpeedLimit => ("serverSpeedLimit".into(), None),
        Verdict::FullSpeed => ("fullSpeed".into(), None),
    }
}

/// Local or private hosts are reached over the default route only (other networks can't reach them).
fn is_local_host(url: &str) -> bool {
    let host = url.split_once("://").map_or(url, |(_, r)| r).split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once(':').filter(|(h, _)| !h.ends_with(']') || h.starts_with('[')).map_or(host, |(h, _)| h);
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(v4)) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
        Ok(IpAddr::V6(v6)) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00,
        Err(_) => false,
    }
}

/// Networks to use for `url`: enabled ones, metered only if switched on. One network = default route.
fn sources_for(url: &str, s: &Settings) -> Vec<Source> {
    if is_local_host(url) {
        return Vec::new();
    }
    let nets: Vec<Source> = list_networks()
        .into_iter()
        .filter(|n| !s.networks_off.contains(&n.id) && (!n.metered || s.metered_on.contains(&n.id)))
        .map(|n| Source { id: n.id, local_ip: Some(n.local_ip) })
        .collect();
    if nets.len() > 1 { nets } else { Vec::new() }
}

impl Manager {
    /// Opens the list; downloads that were running when the app closed start again, paused ones stay paused.
    pub async fn open(state_db: &Path, settings: Settings, events: mpsc::Sender<Snapshot>) -> Result<Manager, Error> {
        let history = history::History::open(state_db).map_err(|e| Error::Io(e.to_string()))?;
        for it in history.list() {
            if it.status == Status::Running {
                history.set_status(it.id, &Status::Waiting);
            }
        }
        let inner = Arc::new(Inner {
            db_path: state_db.to_path_buf(),
            history,
            settings: Mutex::new(settings),
            running: Mutex::default(),
            progress: Mutex::default(),
        });
        tokio::spawn(emit_snapshots(Arc::downgrade(&inner), events));
        schedule(&inner);
        Ok(Manager { inner })
    }

    /// Queues a download into the settings folder under a free name; returns its id.
    pub async fn add(&self, url: &str) -> Result<i64, Error> {
        let name = suggest_name(url).await;
        let folder = self.inner.settings.lock().unwrap().folder.clone();
        std::fs::create_dir_all(&folder)?;
        // Queued items don't exist on disk yet, so their names are reserved through the list.
        let listed: Vec<PathBuf> = self.list().into_iter().filter(|i| i.status != Status::Done).map(|i| i.path).collect();
        let path = free_path_with(&folder, &name, |p| listed.iter().any(|l| l == p));
        let id = self.inner.history.add(url, &path).map_err(|e| Error::Io(e.to_string()))?;
        schedule(&self.inner);
        Ok(id)
    }

    pub async fn pause(&self, id: i64) {
        if !self.signal(id, Intent::Pause) && self.status(id) == Some(Status::Waiting) {
            self.inner.history.set_status(id, &Status::Paused);
        }
    }

    pub async fn resume(&self, id: i64) {
        if matches!(self.status(id), Some(Status::Paused | Status::Failed(_))) {
            self.inner.history.set_status(id, &Status::Waiting);
            schedule(&self.inner);
        }
    }

    /// Stops the download and deletes its partial data.
    pub async fn cancel(&self, id: i64) {
        if !self.signal(id, Intent::Cancel) {
            if let Some(it) = self.item(id) {
                if it.status != Status::Done {
                    let _ = std::fs::remove_file(part_of(&it.path));
                    self.inner.history.set_status(id, &Status::Failed("cancelled".into()));
                }
            }
        }
    }

    /// Removes the item from the list; a finished file stays on disk.
    pub async fn remove(&self, id: i64) {
        if let Some(h) = self.stop(id, Intent::Cancel) {
            let _ = h.await;
        }
        self.inner.history.remove(id);
    }

    pub fn list(&self) -> Vec<Item> {
        self.inner.history.list()
    }

    pub fn settings(&self) -> Settings {
        self.inner.settings.lock().unwrap().clone()
    }

    pub fn set_settings(&self, s: Settings) {
        *self.inner.settings.lock().unwrap() = s;
        schedule(&self.inner);
    }

    /// Stops everything for app exit; running items stay marked Running so they resume next time.
    pub async fn shutdown(&self) {
        let ids: Vec<i64> = self.inner.running.lock().unwrap().keys().copied().collect();
        let handles: Vec<_> = ids.into_iter().filter_map(|id| self.stop(id, Intent::Shutdown)).collect();
        for h in handles {
            let _ = h.await;
        }
    }

    fn item(&self, id: i64) -> Option<Item> {
        self.list().into_iter().find(|i| i.id == id)
    }

    fn status(&self, id: i64) -> Option<Status> {
        self.item(id).map(|i| i.status)
    }

    /// Tells a running download why it is being stopped. False if it isn't running.
    fn signal(&self, id: i64, why: Intent) -> bool {
        self.stop(id, why).is_some()
    }

    fn stop(&self, id: i64, why: Intent) -> Option<JoinHandle<()>> {
        let mut running = self.inner.running.lock().unwrap();
        let run = running.get_mut(&id)?;
        *run.intent.lock().unwrap() = why;
        run.cancel.cancel();
        run.handle.take()
    }
}

/// Starts waiting items, oldest first, up to the parallel limit.
fn schedule(inner: &Arc<Inner>) {
    let parallel = inner.settings.lock().unwrap().parallel.max(1);
    let mut running = inner.running.lock().unwrap();
    for it in inner.history.list() {
        if running.len() >= parallel {
            break;
        }
        if it.status == Status::Waiting && !running.contains_key(&it.id) {
            inner.history.set_status(it.id, &Status::Running);
            let cancel = CancellationToken::new();
            let intent = Arc::new(Mutex::new(Intent::Run));
            let handle = tokio::spawn(run_item(inner.clone(), it.clone(), cancel.clone(), intent.clone()));
            running.insert(it.id, Run { cancel, intent, handle: Some(handle) });
        }
    }
}

async fn run_item(inner: Arc<Inner>, it: Item, cancel: CancellationToken, intent: Arc<Mutex<Intent>>) {
    let s = inner.settings.lock().unwrap().clone();
    let opts = Options {
        url: it.url.clone(),
        path: it.path.clone(),
        max_conns: s.max_conns,
        store: Some(inner.db_path.clone()),
        cancel,
        tick: Duration::from_secs(1),
        stall: Duration::from_secs(30),
        retry_base: Duration::from_millis(500),
        sources: sources_for(&it.url, &s),
    };
    let (ptx, mut prx) = mpsc::channel::<Progress>(16);
    let weak = Arc::downgrade(&inner);
    let id = it.id;
    let forward = tokio::spawn(async move {
        while let Some(p) = prx.recv().await {
            let Some(inner) = weak.upgrade() else { break };
            let (doctor, line_percent) = doctor_code(p.doctor);
            let per_network = p.per_network.into_iter().map(|n| NetInfo { id: n.id, conns: n.conns, bps: n.bps }).collect();
            let ip = ItemProgress { id, done: p.done, total: p.total, bps: p.bps, conns: p.conns, per_network, doctor, line_percent };
            inner.progress.lock().unwrap().insert(id, ip);
        }
    });

    let result = download(opts, ptx).await;
    let _ = forward.await;
    let why = *intent.lock().unwrap();
    let status = match (&result, why) {
        (Ok(_), _) => {
            if let Ok(m) = std::fs::metadata(&it.path) {
                inner.history.set_size(it.id, m.len());
            }
            Some(Status::Done)
        }
        (Err(Error::Cancelled), Intent::Pause) => Some(Status::Paused),
        (Err(Error::Cancelled), Intent::Cancel) => {
            let _ = std::fs::remove_file(part_of(&it.path));
            Some(Status::Failed("cancelled".into()))
        }
        (Err(Error::Cancelled), Intent::Shutdown) => None, // stays Running → resumes next start
        (Err(e), _) => Some(Status::Failed(e.to_string())),
    };
    if let Some(st) = status {
        inner.history.set_status(it.id, &st);
    }
    inner.progress.lock().unwrap().remove(&it.id);
    inner.running.lock().unwrap().remove(&it.id);
    if why != Intent::Shutdown {
        schedule(&inner);
    }
}

async fn emit_snapshots(inner: Weak<Inner>, events: mpsc::Sender<Snapshot>) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tick.tick().await;
        let Some(inner) = inner.upgrade() else { return };
        let items: Vec<ItemProgress> = inner.progress.lock().unwrap().values().cloned().collect();
        let total_bps = items.iter().map(|i| i.bps).sum();
        if events.send(Snapshot { items, total_bps }).await.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_hosts_use_default_route() {
        assert!(is_local_host("http://127.0.0.1:8080/file"));
        assert!(is_local_host("http://localhost/file"));
        assert!(is_local_host("http://192.168.1.5/x"));
        assert!(is_local_host("http://[::1]:9000/x"));
        assert!(!is_local_host("https://releases.ubuntu.com/x.iso"));
        assert!(!is_local_host("http://8.8.8.8/x"));
    }
}
