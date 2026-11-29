//! Runs one download: probe, plan segments, drive connections with the tuner, write, save resume state.
//!
//! Data goes to `<path>.part` and is renamed to `<path>` only when complete.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::header::{CONTENT_RANGE, IF_RANGE, RANGE};
use reqwest::StatusCode;
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use crate::probe::probe;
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
const MAX_BACKOFF: Duration = Duration::from_secs(30);
const SAVE_EVERY: Duration = Duration::from_secs(1);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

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
}

#[derive(Debug, Clone)]
pub struct Progress {
    pub done: u64,
    pub total: Option<u64>,
    pub conns: usize,
    pub bps: f64,
}

#[derive(Debug, Clone)]
pub struct Report {
    /// Bytes fetched in this run (excludes bytes kept from a resumed run).
    pub bytes: u64,
    pub secs: f64,
    pub peak_conns: usize,
    pub rejects: u32,
}

pub async fn download(opts: Options, progress: mpsc::Sender<Progress>) -> Result<Report, Error> {
    let client = reqwest::Client::builder()
        // Some servers (e.g. ThinkBroadband) answer 403 when there is no User-Agent.
        .user_agent(concat!("SpeedPull/", env!("CARGO_PKG_VERSION")))
        // HTTP/2 would multiplex every "connection" over one TCP stream, defeating per-connection limits.
        .http1_only()
        .connect_timeout(CONNECT_TIMEOUT)
        .build()
        .map_err(|e| Error::Net(e.to_string()))?;
    let info = probe(&client, &opts.url).await?;
    if let (Some(size), true) = (info.size, info.ranges) {
        if size > 0 {
            let validator = info.etag.or(info.last_modified);
            match segmented(&opts, &client, &info.final_url, size, validator, &progress).await? {
                Seg::Finished(r) => return Ok(r),
                Seg::Fallback => {} // server stopped honouring ranges, or the file changed: start over in one stream
            }
        }
    }
    single_stream(&opts, &client, &info.final_url, &progress).await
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

/// Moves the finished `.part` file to its final name, replacing whatever the caller chose to replace.
fn promote(path: &Path) -> Result<(), Error> {
    remove_if_exists(path)?;
    std::fs::rename(part_path(path), path)?;
    Ok(())
}

fn backoff(base: Duration, attempt: u32) -> Duration {
    (base * 2u32.pow(attempt.min(6))).min(MAX_BACKOFF)
}

/// One plain GET to the end; used when the server can't do ranges or the size is unknown. No resume.
async fn single_stream(
    opts: &Options,
    client: &reqwest::Client,
    url: &str,
    progress: &mpsc::Sender<Progress>,
) -> Result<Report, Error> {
    let began = Instant::now();
    let r = timeout(opts.stall, client.get(url).send()).await.map_err(|_| Error::Net("no response".into()))??;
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
            let _ = progress.try_send(Progress { done, total: size, conns: 1, bps });
            last_report = Instant::now();
        }
    };
    drop(wtx);
    finish_writer(whandle).await?;
    result?;
    if size.is_some_and(|s| s != done) {
        return Err(Error::Net(format!("got {done} of {} bytes", size.unwrap_or(0))));
    }
    promote(&opts.path)?;
    Ok(Report { bytes: done, secs: began.elapsed().as_secs_f64(), peak_conns: 1, rejects: 0 })
}

enum Seg {
    Finished(Report),
    Fallback,
}

enum Ev {
    Started,
    Done { idx: usize, started: bool },
    Rejected { idx: usize, code: u16 },
    Failed { idx: usize, started: bool, err: Error },
    /// A range request got the whole file (200): ranges no longer honoured or the file changed (If-Range).
    RangeIgnored,
}

enum Stop {
    Complete,
    Fail(Error),
    Fallback,
}

async fn segmented(
    opts: &Options,
    client: &reqwest::Client,
    url: &str,
    size: u64,
    validator: Option<String>,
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
            let idx = {
                let mut s = segs.lock().unwrap();
                s.take_idle().or_else(|| s.split_largest(MIN_SPLIT))
            };
            let Some(idx) = idx else { break };
            active += 1;
            let w = Fetch { client: client.clone(), url: url.to_owned(), size, validator: validator.clone(), stall: opts.stall };
            workers.spawn(worker(w, idx, segs.clone(), wtx.clone(), etx.clone()));
        }
        if active == 0 && segs.lock().unwrap().done() {
            break Stop::Complete;
        }

        tokio::select! {
            Some(ev) = erx.recv() => match ev {
                Ev::Started => {
                    streaming += 1;
                    peak = peak.max(streaming);
                    (fails_in_row, rejects_in_row) = (0, 0);
                }
                Ev::Done { idx, started } => {
                    active -= 1;
                    streaming -= started as usize;
                    segs.lock().unwrap().release(idx);
                }
                Ev::Rejected { idx, code } => {
                    active -= 1;
                    rejects += 1;
                    rejects_in_row += 1;
                    segs.lock().unwrap().release(idx);
                    tuner.on_reject(active);
                    if streaming == 0 && rejects_in_row >= MAX_REJECTS {
                        break Stop::Fail(Error::Http(code));
                    }
                    retry_at = Some(tokio::time::Instant::now() + backoff(opts.retry_base, rejects_in_row));
                }
                Ev::Failed { idx, started, err } => {
                    active -= 1;
                    streaming -= started as usize;
                    fails_in_row += 1;
                    segs.lock().unwrap().release(idx);
                    if fails_in_row > MAX_FAILURES {
                        break Stop::Fail(err);
                    }
                    retry_at = Some(tokio::time::Instant::now() + backoff(opts.retry_base, fails_in_row));
                }
                Ev::RangeIgnored => break Stop::Fallback,
            },
            _ = tokio::time::sleep_until(retry_at.unwrap_or_else(tokio::time::Instant::now)), if retry_at.is_some() => {}
            _ = tick.tick() => {
                let done = segs.lock().unwrap().downloaded();
                let bps = (done - last_done) as f64 / last_t.elapsed().as_secs_f64();
                (last_done, last_t) = (done, Instant::now());
                if streaming >= tuner.target() {
                    tuner.on_tick(bps); // only judge a count once all its connections are running
                }
                let _ = progress.try_send(Progress { done, total: Some(size), conns: streaming, bps });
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
            promote(&opts.path)?;
            if let Some(s) = &store {
                s.set_best_conns(&host, tuner.best())?;
                s.clear(&job.url, &job.path)?;
            }
            Ok(Seg::Finished(Report { bytes: size - resumed, secs: began.elapsed().as_secs_f64(), peak_conns: peak, rejects }))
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

async fn worker(f: Fetch, idx: usize, segs: Arc<Mutex<Segments>>, wtx: mpsc::Sender<Chunk>, etx: mpsc::UnboundedSender<Ev>) {
    let mut started = false;
    let ev = match fetch(&f, idx, &segs, &wtx, &etx, &mut started).await {
        Ok(()) => Ev::Done { idx, started },
        Err(Fail::Status(code @ (429 | 503))) if !started => Ev::Rejected { idx, code },
        Err(Fail::Status(code)) => Ev::Failed { idx, started, err: Error::Http(code) },
        Err(Fail::RangeIgnored) => Ev::RangeIgnored,
        Err(Fail::Other(err)) => Ev::Failed { idx, started, err },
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
    segs: &Mutex<Segments>,
    wtx: &mpsc::Sender<Chunk>,
    etx: &mpsc::UnboundedSender<Ev>,
    started: &mut bool,
) -> Result<(), Fail> {
    let seg = segs.lock().unwrap().get(idx);
    if seg.remaining() == 0 {
        return Ok(());
    }
    let mut req = f.client.get(&f.url).header(RANGE, format!("bytes={}-{}", seg.pos, seg.end - 1));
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
    let _ = etx.send(Ev::Started);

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
        wtx.send(Chunk { seg: idx, offset, data }).await.map_err(|_| Error::Io("writer stopped".into()))?;
        if left == 0 {
            return Ok(());
        }
    }
    Err(Error::Net("server closed the connection early".into()).into())
}
