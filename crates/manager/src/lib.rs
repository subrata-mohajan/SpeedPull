//! Download queue, history, settings and restart recovery for the SpeedPull app.
//! No UI here, so all of it is testable without a window.

mod history;
mod settings;

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use serde::Serialize;
use speedpull_core::doctor::Verdict;
use speedpull_core::engine::{download, Options, Progress, Source};
use speedpull_core::naming::free_path_with;
use speedpull_core::netif::list_networks;
use speedpull_core::probe::check_link;
use speedpull_core::store::Store;
use speedpull_core::Error;
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

pub use history::{Item, Status};

/// A download handed over by the browser (or typed in the app: no headers, no hint).
#[derive(Debug, Clone, Default)]
pub struct AddRequest {
    pub url: String,
    /// Cookie, Referer, User-Agent from the browser. Kept in memory only.
    pub headers: Vec<(String, String)>,
    /// The browser's suggested file name.
    pub name_hint: Option<String>,
}

/// The same link from the same page within this window is treated as one download.
const DEDUPE: Duration = Duration::from_secs(30);
pub const LOGIN_NEEDED: &str = "Login needed — download again from the browser";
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

/// Why a running download is being stopped. Declared weakest first: a stronger reason is never downgraded
/// (Pause then Quit stays paused; Pause then Cancel cancels).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Intent {
    Run,
    /// App is closing: leave the item marked Running so the next start resumes it.
    Shutdown,
    Pause,
    Cancel,
}

struct Run {
    cancel: CancellationToken,
    intent: Arc<Mutex<Intent>>,
    /// Becomes true once the task has written its final status and left the running map.
    done: watch::Receiver<bool>,
}

impl Run {
    fn stop(&self, why: Intent) -> watch::Receiver<bool> {
        let mut i = self.intent.lock().unwrap();
        if why > *i {
            *i = why;
        }
        self.cancel.cancel();
        self.done.clone()
    }
}

async fn wait_done(mut rx: watch::Receiver<bool>) {
    while !*rx.borrow_and_update() {
        if rx.changed().await.is_err() {
            return;
        }
    }
}

/// (url, referrer, when, id) of a recent browser add.
type Recent = (String, Option<String>, std::time::Instant, i64);

struct Inner {
    db_path: PathBuf,
    history: history::History,
    settings: Mutex<Settings>,
    /// Every start/stop decision happens under this lock, so pause/cancel/remove can't race schedule().
    running: Mutex<HashMap<i64, Run>>,
    progress: Mutex<HashMap<i64, ItemProgress>>,
    /// Tauri calls some methods from its main thread, outside the runtime: always spawn through this.
    rt: tokio::runtime::Handle,
    /// Name choice + insert must be atomic, or two quick adds share one file.
    add_lock: Mutex<()>,
    closing: AtomicBool,
    /// Browser headers per item (cookies are secrets: never written to disk).
    headers: Mutex<HashMap<i64, Vec<(String, String)>>>,
    /// Recent browser adds, for de-duplication.
    recent: Mutex<Vec<Recent>>,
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
    if nets.len() > 1 {
        nets
    } else {
        Vec::new()
    }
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
            rt: tokio::runtime::Handle::current(),
            add_lock: Mutex::new(()),
            closing: AtomicBool::new(false),
            headers: Mutex::default(),
            recent: Mutex::default(),
        });
        tokio::spawn(emit_snapshots(Arc::downgrade(&inner), events));
        schedule(&inner);
        Ok(Manager { inner })
    }

    /// Queues a typed-in link (no browser headers).
    pub async fn add(&self, url: &str) -> Result<i64, Error> {
        self.add_with(AddRequest { url: url.to_string(), ..AddRequest::default() }).await
    }

    /// Checks the link first (it must give the file, with the browser's cookies), then queues it under a
    /// free name. The same link from the same page within 30 s returns the first id.
    pub async fn add_with(&self, req: AddRequest) -> Result<i64, Error> {
        let referrer = req.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("referer")).map(|(_, v)| v.clone());
        // Only browser hand-offs are de-duplicated (a late reply must not make two copies);
        // adding the same link twice in the app is deliberate.
        let from_browser = !req.headers.is_empty();
        if from_browser {
            if let Some(id) = self.recent_id(&req.url, &referrer) {
                return Ok(id);
            }
        }
        let (name, _) = check_link(&req.url, &req.headers, req.name_hint.as_deref()).await?;
        let url = req.url.as_str();
        let folder = self.inner.settings.lock().unwrap().folder.clone();
        std::fs::create_dir_all(&folder)?;
        let id = {
            let _one_at_a_time = self.inner.add_lock.lock().unwrap();
            if from_browser {
                if let Some(id) = self.recent_id(url, &referrer) {
                    return Ok(id); // a twin arrived while we were checking the link
                }
            }
            // Queued items don't exist on disk yet: reserve their names (and their .part) through the list.
            // NTFS ignores case, so compare lower-case.
            let lower = |p: &Path| p.to_string_lossy().to_lowercase();
            let listed: Vec<String> = self
                .list()
                .into_iter()
                .filter(|i| i.status != Status::Done)
                .flat_map(|i| [lower(&i.path), lower(&part_of(&i.path))])
                .collect();
            let path =
                free_path_with(&folder, &name, |p| listed.contains(&lower(p)) || listed.contains(&lower(&part_of(p))));
            let id = self.inner.history.add(url, &path).map_err(|e| Error::Io(e.to_string()))?;
            if !req.headers.is_empty() {
                self.inner.headers.lock().unwrap().insert(id, req.headers.clone());
            }
            if from_browser {
                self.inner.recent.lock().unwrap().push((url.to_string(), referrer, std::time::Instant::now(), id));
            }
            id
        };
        schedule(&self.inner);
        Ok(id)
    }

    /// A twin only counts while it can still give the file: a removed, failed or cancelled one must not
    /// swallow the new add (the browser would erase its copy and nothing would download).
    fn recent_id(&self, url: &str, referrer: &Option<String>) -> Option<i64> {
        let id = {
            let mut recent = self.inner.recent.lock().unwrap();
            recent.retain(|(_, _, t, _)| t.elapsed() < DEDUPE);
            recent.iter().find(|(u, r, _, _)| u == url && r == referrer).map(|(_, _, _, id)| *id)?
        };
        match self.status(id) {
            Some(Status::Failed(_)) | None => {
                self.inner.recent.lock().unwrap().retain(|(_, _, _, i)| *i != id);
                None
            }
            Some(_) => Some(id),
        }
    }

    pub async fn pause(&self, id: i64) {
        let running = self.inner.running.lock().unwrap();
        if let Some(r) = running.get(&id) {
            r.stop(Intent::Pause);
        } else if self.status(id) == Some(Status::Waiting) {
            self.inner.history.set_status(id, &Status::Paused);
        }
    }

    /// Pauses running downloads and the ones waiting in the queue (so nothing starts in their place).
    pub async fn pause_all(&self) {
        let running = self.inner.running.lock().unwrap();
        for it in self.list() {
            if it.status == Status::Waiting && !running.contains_key(&it.id) {
                self.inner.history.set_status(it.id, &Status::Paused);
            }
        }
        for r in running.values() {
            r.stop(Intent::Pause);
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
        let running = self.inner.running.lock().unwrap();
        if let Some(r) = running.get(&id) {
            r.stop(Intent::Cancel);
        } else if let Some(it) = self.item(id) {
            if it.status != Status::Done {
                forget_partial(&self.inner, &it);
                self.inner.history.set_status(id, &Status::Failed("cancelled".into()));
            }
        }
    }

    /// Removes the item from the list; a finished file stays on disk, unfinished data is deleted.
    pub async fn remove(&self, id: i64) {
        let rx = {
            let running = self.inner.running.lock().unwrap();
            match running.get(&id) {
                Some(r) => Some(r.stop(Intent::Cancel)),
                None => {
                    if let Some(it) = self.item(id) {
                        if it.status != Status::Done {
                            forget_partial(&self.inner, &it);
                        }
                    }
                    self.inner.history.remove(id);
                    None
                }
            }
        };
        if let Some(rx) = rx {
            wait_done(rx).await;
            self.inner.history.remove(id);
        }
        self.inner.headers.lock().unwrap().remove(&id); // cookies of a removed item are not kept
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

    /// Stops everything for app exit; running items stay marked Running so they resume next time,
    /// but anything already being paused or cancelled finishes that first.
    pub async fn shutdown(&self) {
        self.inner.closing.store(true, Ordering::SeqCst);
        let waits: Vec<_> = self.inner.running.lock().unwrap().values().map(|r| r.stop(Intent::Shutdown)).collect();
        for w in waits {
            wait_done(w).await;
        }
    }

    fn item(&self, id: i64) -> Option<Item> {
        self.list().into_iter().find(|i| i.id == id)
    }

    fn status(&self, id: i64) -> Option<Status> {
        self.item(id).map(|i| i.status)
    }
}

/// Deletes an unfinished download's .part and its resume state.
fn forget_partial(inner: &Inner, it: &Item) {
    let _ = std::fs::remove_file(part_of(&it.path));
    if let Ok(s) = Store::open(&inner.db_path) {
        let _ = s.clear(&it.url, &it.path);
    }
}

/// Starts waiting items, oldest first, up to the parallel limit.
fn schedule(inner: &Arc<Inner>) {
    if inner.closing.load(Ordering::SeqCst) {
        return;
    }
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
            let (done_tx, done) = watch::channel(false);
            inner.rt.spawn(run_item(inner.clone(), it.clone(), cancel.clone(), intent.clone(), done_tx));
            running.insert(it.id, Run { cancel, intent, done });
        }
    }
}

async fn run_item(
    inner: Arc<Inner>,
    it: Item,
    cancel: CancellationToken,
    intent: Arc<Mutex<Intent>>,
    done: watch::Sender<bool>,
) {
    let s = inner.settings.lock().unwrap().clone();
    let opts_headers = inner.headers.lock().unwrap().get(&it.id).cloned().unwrap_or_default();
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
        headers: opts_headers.clone(),
    };
    let (ptx, mut prx) = mpsc::channel::<Progress>(16);
    let weak = Arc::downgrade(&inner);
    let id = it.id;
    let forward = tokio::spawn(async move {
        while let Some(p) = prx.recv().await {
            let Some(inner) = weak.upgrade() else { break };
            let (doctor, line_percent) = doctor_code(p.doctor);
            let per_network =
                p.per_network.into_iter().map(|n| NetInfo { id: n.id, conns: n.conns, bps: n.bps }).collect();
            let ip = ItemProgress {
                id,
                done: p.done,
                total: p.total,
                bps: p.bps,
                conns: p.conns,
                per_network,
                doctor,
                line_percent,
            };
            inner.progress.lock().unwrap().insert(id, ip);
        }
    });

    let result = download(opts, ptx).await;
    let _ = forward.await;
    let why = *intent.lock().unwrap();
    let status = match (&result, why) {
        (Ok(r), _) => {
            if r.path != it.path {
                inner.history.set_path(it.id, &r.path); // a user file took the name meanwhile
            }
            if let Ok(m) = std::fs::metadata(&r.path) {
                inner.history.set_size(it.id, m.len());
            }
            // Before Done, so the file is never shown openable without the mark.
            let referrer =
                opts_headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("referer")).map(|(_, v)| v.as_str());
            if let Err(e) = speedpull_core::motw::mark(&r.path, &it.url, referrer) {
                eprintln!("speedpull: no Mark-of-the-Web on {}: {e}", r.path.display());
            }
            Some(Status::Done)
        }
        (Err(Error::Cancelled), Intent::Pause) => Some(Status::Paused),
        (Err(Error::Cancelled), Intent::Cancel) => {
            forget_partial(&inner, &it);
            Some(Status::Failed("cancelled".into()))
        }
        (Err(Error::Cancelled), Intent::Shutdown) => None, // stays Running → resumes next start
        (Err(Error::Http(401 | 403)), _) if !inner.headers.lock().unwrap().contains_key(&it.id) => {
            Some(Status::Failed(LOGIN_NEEDED.into())) // cookies are gone after a restart
        }
        (Err(e), _) => Some(Status::Failed(e.to_string())),
    };
    if let Some(st) = &status {
        inner.history.set_status(it.id, st);
    }
    inner.progress.lock().unwrap().remove(&it.id);
    if matches!(status, Some(Status::Done)) {
        inner.headers.lock().unwrap().remove(&it.id);
    }
    inner.running.lock().unwrap().remove(&it.id);
    let _ = done.send(true);
    schedule(&inner); // no-op while closing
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
