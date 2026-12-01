//! Runs one download: probe, plan segments, drive connections with the tuner, write, save resume state.
//!
//! Data goes to `<path>.part` and is renamed to `<path>` only when complete.
//! Connections can be spread over several networks (`Options::sources`).

use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::header::{HeaderMap, CONTENT_RANGE, IF_RANGE, RANGE};
use reqwest::StatusCode;
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::doctor::{diagnose, DoctorInput, Verdict};
use crate::probe::{header_map, probe};
use crate::segments::{Segment, Segments, MIN_SPLIT};
use crate::store::{Job, Store};
use crate::tuner::Tuner;
use crate::writer::{spawn_writer, Chunk, Written};
use crate::Error;

/// Connections for a host we have never seen.
pub const DEFAULT_START: usize = 4;
/// Failures in a row (no connection got data in between) before giving up.
const MAX_FAILURES: u32 = 20;
/// Rejections (429/503) in a row while nothing is streaming before giving up.
const MAX_REJECTS: u32 = 8;
/// Connection attempts in a row that fail before any data, after which a network is dropped for this download.
const SOURCE_DROP_AFTER: u32 = 3;
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const SAVE_EVERY: Duration = Duration::from_secs(1);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// One network to download over. `local_ip: None` = whatever route Windows picks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub id: String,
    pub local_ip: Option<IpAddr>,
}

pub struct Options {
    pub url: String,
    pub path: PathBuf,
    pub max_conns: usize,
    /// SQLite file for resume state and per-host memory; `None` disables both.
    pub store: Option<PathBuf>,
    pub cancel: CancellationToken,
    /// Measuring window. The tuner skips one window after each change, so 1 s gives a decision every ~2 s.
    pub tick: Duration,
    /// A connection that delivers nothing for this long is dropped and retried (30 s in production).
    pub stall: Duration,
    /// First retry delay after a rejection or failure; doubles up to 30 s (500 ms in production).
    pub retry_base: Duration,
    /// Networks to use; empty = one default route.
    pub sources: Vec<Source>,
    /// Sent on every request, e.g. the browser's Cookie, Referer and User-Agent.
    /// reqwest drops Cookie/Authorization when a redirect goes to another host.
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct NetProgress {
    pub id: String,
    pub conns: usize,
    pub bps: f64,
}

#[derive(Debug, Clone)]
pub struct Progress {
    pub done: u64,
    pub total: Option<u64>,
    pub conns: usize,
    pub bps: f64,
    pub per_network: Vec<NetProgress>,
    /// What limits this download right now (Speed Doctor).
    pub doctor: Verdict,
}

#[derive(Debug, Clone)]
pub struct Report {
    /// Bytes fetched in this run (excludes bytes kept from a resumed run).
    pub bytes: u64,
    pub secs: f64,
    pub peak_conns: usize,
    pub rejects: u32,
    /// Average speed per network over the run.
    pub per_network: Vec<NetProgress>,
    /// Where the file ended up.
    pub path: PathBuf,
}

/// A source with its HTTP client.
struct Net {
    id: String,
    client: reqwest::Client,
}

fn make_client(local_ip: Option<IpAddr>) -> Result<reqwest::Client, Error> {
    reqwest::Client::builder()
        // Some servers (e.g. ThinkBroadband) answer 403 when there is no User-Agent.
        .user_agent(concat!("SpeedPull/", env!("CARGO_PKG_VERSION")))
        // HTTP/2 would multiplex every "connection" over one TCP stream, defeating per-connection limits.
        .http1_only()
        .connect_timeout(CONNECT_TIMEOUT)
        .local_address(local_ip) // Windows' strong-host model sends from the interface that owns this IP
        .build()
        .map_err(|e| Error::Net(e.to_string()))
}

pub async fn download(opts: Options, progress: mpsc::Sender<Progress>) -> Result<Report, Error> {
    let sources = if opts.sources.is_empty() {
        vec![Source { id: "default".into(), local_ip: None }]
    } else {
        opts.sources.clone()
    };
    let nets = sources
        .iter()
        .map(|s| Ok(Net { id: s.id.clone(), client: make_client(s.local_ip)? }))
        .collect::<Result<Vec<_>, Error>>()?;

    let mut extra = header_map(&opts.headers)?;
    // Probe over the first network that answers.
    let mut probed = Err(Error::Net("no network".into()));
    let mut first = 0;
    for (i, n) in nets.iter().enumerate() {
        // Bounded and cancellable: a server that accepts TCP but never answers must not hang pause/quit.
        probed = tokio::select! {
            r = timeout(opts.stall, probe(&n.client, &opts.url, &extra)) => r.unwrap_or_else(|_| Err(Error::Net("no response".into()))),
            _ = opts.cancel.cancelled() => return Err(Error::Cancelled),
        };
        if !matches!(probed, Err(Error::Net(_))) {
            first = i;
            break;
        }
    }
    let info = probed?;
    // The data requests go straight to the final URL. If a redirect moved us to another site, the
    // login cookies were meant for the first one: never send them there.
    if host_key(&info.final_url) != host_key(&opts.url) {
        extra.remove(reqwest::header::COOKIE);
        extra.remove(reqwest::header::AUTHORIZATION);
    }
    if let (Some(size), true) = (info.size, info.ranges) {
        if size > 0 {
            let validator = info.etag.or(info.last_modified);
            match segmented(&opts, &nets, &info.final_url, size, validator, &extra, &progress).await? {
                Seg::Finished(r) => return Ok(r),
                Seg::Fallback => {} // server stopped honouring ranges, or the file changed: start over in one stream
            }
        }
    }
    single_stream(&opts, &nets[first], &info.final_url, &extra, &progress).await
}

/// `<path>.part`
fn part_path(p: &Path) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(".part");
    s.into()
}

fn remove_if_exists(p: &Path) -> Result<(), Error> {
    match std::fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// Moves the finished `.part` to its final name. If a file appeared there meanwhile (the user saved one),
/// it is kept and ours becomes "name (1).ext". Returns where the file ended up.
fn promote(path: &Path) -> Result<PathBuf, Error> {
    let target = if path.exists() {
        let dir = path.parent().unwrap_or(Path::new("."));
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        crate::naming::free_path(dir, &name)
    } else {
        path.to_path_buf()
    };
    std::fs::rename(part_path(path), &target)?;
    Ok(target)
}

fn backoff(base: Duration, attempt: u32) -> Duration {
    (base * 2u32.pow(attempt.min(6))).min(MAX_BACKOFF)
}

/// One plain GET to the end; used when the server can't do ranges or the size is unknown. No resume.
async fn single_stream(
    opts: &Options,
    net: &Net,
    url: &str,
    extra: &HeaderMap,
    progress: &mpsc::Sender<Progress>,
) -> Result<Report, Error> {
    let began = Instant::now();
    let r = timeout(opts.stall, net.client.get(url).headers(extra.clone()).send())
        .await
        .map_err(|_| Error::Net("no response".into()))??;
    if !r.status().is_success() {
        return Err(Error::Http(r.status().as_u16()));
    }
    let size = r.content_length();
    let part = part_path(&opts.path);
    remove_if_exists(&part)?;
    let (wtx, whandle, _) = spawn_writer(&part, size)?;
    let mut stream = r.bytes_stream();
    let (mut done, mut last_report) = (0u64, Instant::now());
    let result: Result<(), Error> = loop {
        let next = tokio::select! {
            n = timeout(opts.stall, stream.next()) => n,
            _ = opts.cancel.cancelled() => break Err(Error::Cancelled),
        };
        let data = match next {
            Err(_) => break Err(Error::Net("connection stalled".into())),
            Ok(None) => break Ok(()),
            Ok(Some(Err(e))) => break Err(e.into()),
            Ok(Some(Ok(d))) => d,
        };
        let n = data.len() as u64;
        if wtx.send(Chunk { seg: 0, offset: done, data }).await.is_err() {
            break Err(Error::Io("writer stopped".into()));
        }
        done += n;
        if last_report.elapsed() >= opts.tick {
            let bps = done as f64 / began.elapsed().as_secs_f64();
            let per_network = vec![NetProgress { id: net.id.clone(), conns: 1, bps }];
            let _ = progress.try_send(Progress {
                done,
                total: size,
                conns: 1,
                bps,
                per_network,
                doctor: Verdict::FullSpeed,
            });
            last_report = Instant::now();
        }
    };
    drop(wtx);
    finish_writer(whandle).await?;
    result?;
    if size.is_some_and(|s| s != done) {
        return Err(Error::Net(format!("got {done} of {} bytes", size.unwrap_or(0))));
    }
    let path = promote(&opts.path)?;
    let secs = began.elapsed().as_secs_f64();
    let per_network = vec![NetProgress { id: net.id.clone(), conns: 1, bps: done as f64 / secs.max(0.001) }];
    Ok(Report { bytes: done, secs, peak_conns: 1, rejects: 0, per_network, path })
}

enum Seg {
    Finished(Report),
    Fallback,
}

enum Ev {
    Started {
        src: usize,
    },
    Done {
        idx: usize,
        src: usize,
        started: bool,
    },
    Rejected {
        idx: usize,
        src: usize,
        code: u16,
    },
    Failed {
        idx: usize,
        src: usize,
        started: bool,
        err: Error,
    },
    /// A range request got the whole file (200): ranges no longer honoured or the file changed (If-Range).
    RangeIgnored,
}

enum Stop {
    Complete,
    Fail(Error),
    Fallback,
}

/// Live numbers for one network during a segmented download.
struct SrcState {
    active: usize,
    streaming: usize,
    fails_before_data: u32,
    dropped: bool,
    bytes: Arc<AtomicU64>,
    last_bytes: u64,
    bps: f64,
    /// Best one-tick speed this download, saved as the network's max for this host.
    best_bps: f64,
    /// Known max of this network (only once measured on 2+ hosts).
    known_max: Option<f64>,
}

/// The usable network with the fewest connections for its share of the total speed.
fn pick_source(states: &[SrcState]) -> Option<usize> {
    let alive = states.iter().filter(|s| !s.dropped).count().max(1) as f64;
    let total: f64 = states.iter().filter(|s| !s.dropped).map(|s| s.bps).sum();
    states
        .iter()
        .enumerate()
        .filter(|(_, s)| !s.dropped)
        .min_by(|(_, a), (_, b)| {
            let load = |s: &SrcState| {
                let share = if total > 0.0 { s.bps / total } else { 1.0 / alive };
                s.active as f64 / share.max(0.05)
            };
            load(a).total_cmp(&load(b))
        })
        .map(|(i, _)| i)
}

async fn segmented(
    opts: &Options,
    nets: &[Net],
    url: &str,
    size: u64,
    validator: Option<String>,
    extra: &HeaderMap,
    progress: &mpsc::Sender<Progress>,
) -> Result<Seg, Error> {
    let began = Instant::now();
    let host = host_key(&opts.url);
    let part = part_path(&opts.path);
    let store = opts.store.as_deref().map(Store::open).transpose()?;
    let job = Job { url: opts.url.clone(), path: opts.path.clone(), size, etag: validator.clone() };

    let remembered = store.as_ref().and_then(|s| s.best_conns(&host).ok().flatten());
    let start_conns = remembered.unwrap_or(DEFAULT_START).min(opts.max_conns).max(1);
    let saved = match &store {
        Some(s) => s.load(&job.url, &job.path)?,
        None => None,
    };
    let segs = match saved {
        // Resume only if it is the same file version and our partial file is still there.
        Some((j, s)) if j == job && part.exists() => Segments::from_saved(s),
        _ => {
            if let Some(s) = &store {
                s.clear(&job.url, &job.path)?;
            }
            remove_if_exists(&part)?;
            Segments::new(size, start_conns)
        }
    };
    let resumed = segs.downloaded();

    let (wtx, whandle, written) = spawn_writer(&part, Some(size))?;
    {
        let mut w = written.lock().unwrap();
        for (i, g) in segs.all().iter().enumerate() {
            w.insert(i, g.pos);
        }
    }
    let segs = Arc::new(Mutex::new(segs));
    let save = |store: &Option<Store>| -> Result<(), Error> {
        match store {
            Some(s) => s.save(&job, &written_segments(&segs, &written)),
            None => Ok(()),
        }
    };

    let mut states: Vec<SrcState> = nets
        .iter()
        .map(|n| {
            let maxes = store.as_ref().and_then(|s| s.net_max(&n.id).ok()).unwrap_or_default();
            let known_max = (maxes.len() >= 2).then(|| maxes.iter().map(|(_, b)| *b).fold(0.0, f64::max));
            SrcState {
                active: 0,
                streaming: 0,
                fails_before_data: 0,
                dropped: false,
                bytes: Arc::default(),
                last_bytes: 0,
                bps: 0.0,
                best_bps: 0.0,
                known_max,
            }
        })
        .collect();
    let mut queue_full_since: Option<Instant> = None;
    let net_progress = |states: &[SrcState]| -> Vec<NetProgress> {
        nets.iter().zip(states).map(|(n, s)| NetProgress { id: n.id.clone(), conns: s.streaming, bps: s.bps }).collect()
    };

    let mut tuner = Tuner::new(start_conns, opts.max_conns);
    let (etx, mut erx) = mpsc::unbounded_channel::<Ev>();
    let mut workers = JoinSet::new();
    let (mut active, mut streaming, mut peak, mut rejects) = (0usize, 0usize, 0usize, 0u32);
    let (mut fails_in_row, mut rejects_in_row) = (0u32, 0u32);
    let mut retry_at: Option<tokio::time::Instant> = None;
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + opts.tick, opts.tick);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // no catch-up bursts of tiny windows
    let mut save_iv = tokio::time::interval_at(tokio::time::Instant::now() + SAVE_EVERY, SAVE_EVERY);
    let (mut last_done, mut last_t) = (resumed, Instant::now());

    let stop = loop {
        if retry_at.is_some_and(|t| tokio::time::Instant::now() >= t) {
            retry_at = None;
        }
        while retry_at.is_none() && active < tuner.target() {
            let Some(src) = pick_source(&states) else { break };
            let idx = {
                let mut s = segs.lock().unwrap();
                s.take_idle().or_else(|| s.split_largest(MIN_SPLIT))
            };
            let Some(idx) = idx else { break };
            active += 1;
            states[src].active += 1;
            let f = Fetch {
                client: nets[src].client.clone(),
                url: url.to_owned(),
                size,
                validator: validator.clone(),
                stall: opts.stall,
                counter: states[src].bytes.clone(),
                headers: extra.clone(),
            };
            workers.spawn(worker(f, idx, src, segs.clone(), wtx.clone(), etx.clone()));
        }
        if active == 0 && segs.lock().unwrap().done() {
            break Stop::Complete;
        }

        tokio::select! {
            Some(ev) = erx.recv() => match ev {
                Ev::Started { src } => {
                    streaming += 1;
                    states[src].streaming += 1;
                    states[src].fails_before_data = 0;
                    peak = peak.max(streaming);
                    (fails_in_row, rejects_in_row) = (0, 0);
                }
                Ev::Done { idx, src, started } => {
                    active -= 1;
                    states[src].active -= 1;
                    streaming -= started as usize;
                    states[src].streaming -= started as usize;
                    segs.lock().unwrap().release(idx);
                }
                Ev::Rejected { idx, src, code } => {
                    active -= 1;
                    states[src].active -= 1;
                    rejects += 1;
                    rejects_in_row += 1;
                    segs.lock().unwrap().release(idx);
                    tuner.on_reject(active);
                    if streaming == 0 && rejects_in_row >= MAX_REJECTS {
                        break Stop::Fail(Error::Http(code));
                    }
                    retry_at = Some(tokio::time::Instant::now() + backoff(opts.retry_base, rejects_in_row));
                }
                Ev::Failed { idx, src, started, err } => {
                    active -= 1;
                    states[src].active -= 1;
                    streaming -= started as usize;
                    states[src].streaming -= started as usize;
                    fails_in_row += 1;
                    segs.lock().unwrap().release(idx);
                    if !started {
                        states[src].fails_before_data += 1;
                        if states[src].fails_before_data >= SOURCE_DROP_AFTER && states.iter().filter(|s| !s.dropped).count() > 1 {
                            states[src].dropped = true; // this network can't reach the server; the others carry on
                            continue;
                        }
                    }
                    if fails_in_row > MAX_FAILURES {
                        break Stop::Fail(err);
                    }
                    retry_at = Some(tokio::time::Instant::now() + backoff(opts.retry_base, fails_in_row));
                }
                Ev::RangeIgnored => break Stop::Fallback,
            },
            _ = tokio::time::sleep_until(retry_at.unwrap_or_else(tokio::time::Instant::now)), if retry_at.is_some() => {}
            _ = tick.tick() => {
                let secs = last_t.elapsed().as_secs_f64();
                let done = segs.lock().unwrap().downloaded();
                let bps = (done - last_done) as f64 / secs;
                (last_done, last_t) = (done, Instant::now());
                for s in states.iter_mut() {
                    let b = s.bytes.load(Ordering::Relaxed);
                    s.bps = (b - s.last_bytes) as f64 / secs;
                    s.best_bps = s.best_bps.max(s.bps);
                    s.last_bytes = b;
                }
                if streaming >= tuner.target() {
                    tuner.on_tick(bps); // only judge a count once all its connections are running
                }
                // A full queue means the disk can't keep up with the network.
                queue_full_since = if wtx.capacity() == 0 { queue_full_since.or(Some(Instant::now())) } else { None };
                let doctor = diagnose(&DoctorInput {
                    rejected: tuner.is_rejected(),
                    writer_queue_full_secs: queue_full_since.map_or(0.0, |t| t.elapsed().as_secs_f64()),
                    tuner_settled_flat: tuner.is_settled_flat(),
                    growth_stopped: tuner.growth_stopped(),
                    networks: states.iter().filter(|s| !s.dropped).map(|s| (s.bps, s.known_max)).collect(),
                });
                let per_network = net_progress(&states);
                let _ = progress.try_send(Progress { done, total: Some(size), conns: streaming, bps, per_network, doctor });
            }
            _ = save_iv.tick() => {
                if let Err(e) = save(&store) {
                    break Stop::Fail(e);
                }
            }
            _ = opts.cancel.cancelled() => break Stop::Fail(Error::Cancelled),
        }
    };

    workers.abort_all();
    while workers.join_next().await.is_some() {}
    drop(wtx);
    finish_writer(whandle).await?;

    match stop {
        Stop::Complete => {
            let path = promote(&opts.path)?;
            if let Some(s) = &store {
                s.set_best_conns(&host, tuner.best())?;
                s.clear(&job.url, &job.path)?;
                for (n, st) in nets.iter().zip(&states) {
                    if st.best_bps > 0.0 {
                        s.record_net_max(&n.id, &host, st.best_bps)?;
                    }
                }
            }
            let secs = began.elapsed().as_secs_f64();
            let per_network = nets
                .iter()
                .zip(&states)
                .map(|(n, s)| NetProgress {
                    id: n.id.clone(),
                    conns: 0,
                    bps: s.bytes.load(Ordering::Relaxed) as f64 / secs.max(0.001),
                })
                .collect();
            Ok(Seg::Finished(Report { bytes: size - resumed, secs, peak_conns: peak, rejects, per_network, path }))
        }
        Stop::Fail(e) => {
            save(&store)?;
            Err(e)
        }
        Stop::Fallback => {
            if let Some(s) = &store {
                s.clear(&job.url, &job.path)?;
            }
            remove_if_exists(&part)?;
            Ok(Seg::Fallback)
        }
    }
}

/// "host:port" — servers on one machine can have very different limits per port.
fn host_key(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| Some(format!("{}:{}", u.host_str()?, u.port_or_known_default()?)))
        .unwrap_or_default()
}

/// Segments with `pos` set to what is actually on disk.
fn written_segments(segs: &Mutex<Segments>, written: &Written) -> Vec<Segment> {
    let s = segs.lock().unwrap();
    let w = written.lock().unwrap();
    s.all()
        .iter()
        .enumerate()
        .map(|(i, g)| Segment { pos: w.get(&i).copied().unwrap_or(g.start).clamp(g.start, g.end), ..*g })
        .collect()
}

async fn finish_writer(h: JoinHandle<Result<(), Error>>) -> Result<(), Error> {
    h.await.map_err(|e| Error::Io(format!("writer task: {e}")))?
}

/// What every connection needs to know about the download.
struct Fetch {
    client: reqwest::Client,
    url: String,
    size: u64,
    validator: Option<String>,
    stall: Duration,
    /// Bytes received over this connection's network.
    counter: Arc<AtomicU64>,
    headers: HeaderMap,
}

enum Fail {
    Status(u16),
    RangeIgnored,
    Other(Error),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Self {
        Fail::Other(e)
    }
}

impl From<reqwest::Error> for Fail {
    fn from(e: reqwest::Error) -> Self {
        Fail::Other(e.into())
    }
}

async fn worker(
    f: Fetch,
    idx: usize,
    src: usize,
    segs: Arc<Mutex<Segments>>,
    wtx: mpsc::Sender<Chunk>,
    etx: mpsc::UnboundedSender<Ev>,
) {
    let mut started = false;
    let ev = match fetch(&f, idx, src, &segs, &wtx, &etx, &mut started).await {
        Ok(()) => Ev::Done { idx, src, started },
        Err(Fail::Status(code @ (429 | 503))) if !started => Ev::Rejected { idx, src, code },
        Err(Fail::Status(code)) => Ev::Failed { idx, src, started, err: Error::Http(code) },
        Err(Fail::RangeIgnored) => Ev::RangeIgnored,
        Err(Fail::Other(err)) => Ev::Failed { idx, src, started, err },
    };
    let _ = etx.send(ev);
}

/// "bytes 100-199/1000" -> (100, 1000)
fn content_range(v: &str) -> Option<(u64, u64)> {
    let (range, total) = v.strip_prefix("bytes ")?.split_once('/')?;
    Some((range.split_once('-')?.0.parse().ok()?, total.parse().ok()?))
}

/// Streams one segment's remaining range. Stops early if another connection took over its tail.
async fn fetch(
    f: &Fetch,
    idx: usize,
    src: usize,
    segs: &Mutex<Segments>,
    wtx: &mpsc::Sender<Chunk>,
    etx: &mpsc::UnboundedSender<Ev>,
    started: &mut bool,
) -> Result<(), Fail> {
    let seg = segs.lock().unwrap().get(idx);
    if seg.remaining() == 0 {
        return Ok(());
    }
    let mut req =
        f.client.get(&f.url).headers(f.headers.clone()).header(RANGE, format!("bytes={}-{}", seg.pos, seg.end - 1));
    if let Some(v) = &f.validator {
        req = req.header(IF_RANGE, v); // a changed file answers 200 instead of mixing versions
    }
    let r = timeout(f.stall, req.send()).await.map_err(|_| Error::Net("no response".into()))??;
    match r.status() {
        StatusCode::PARTIAL_CONTENT => {}
        StatusCode::OK => return Err(Fail::RangeIgnored),
        s => return Err(Fail::Status(s.as_u16())),
    }
    let cr = r.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok()).and_then(content_range);
    if cr != Some((seg.pos, f.size)) {
        return Err(Error::Net("server sent the wrong byte range".into()).into());
    }
    *started = true;
    let _ = etx.send(Ev::Started { src });

    let mut stream = r.bytes_stream();
    loop {
        let next = timeout(f.stall, stream.next()).await.map_err(|_| Error::Net("connection stalled".into()))?;
        let Some(chunk) = next else { break };
        let mut data = chunk?;
        // Reserve under the lock so a concurrent split can't hand these bytes to someone else.
        let (offset, take, left) = {
            let mut s = segs.lock().unwrap();
            let g = s.get(idx);
            let take = (data.len() as u64).min(g.remaining());
            s.advance(idx, take);
            (g.pos, take, g.remaining() - take)
        };
        if take == 0 {
            return Ok(());
        }
        data.truncate(take as usize);
        f.counter.fetch_add(take, Ordering::Relaxed);
        wtx.send(Chunk { seg: idx, offset, data }).await.map_err(|_| Error::Io("writer stopped".into()))?;
        if left == 0 {
            return Ok(());
        }
    }
    Err(Error::Net("server closed the connection early".into()).into())
}
