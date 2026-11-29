//! Runs one download: probe, plan segments, drive connections with the tuner, write, save resume state.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use reqwest::header::RANGE;
use reqwest::StatusCode;
use tokio::sync::mpsc;
use tokio::task::{JoinHandle, JoinSet};
use tokio_util::sync::CancellationToken;

use crate::probe::probe;
use crate::segments::{Segment, Segments, MIN_SPLIT};
use crate::store::{Job, Store};
use crate::tuner::Tuner;
use crate::writer::{spawn_writer, Chunk, Written};
use crate::Error;

/// Connections for a host we have never seen.
pub const DEFAULT_START: usize = 4;
/// Network failures tolerated (each retried on a fresh connection) before giving up.
const MAX_FAILURES: u32 = 20;
const SAVE_EVERY: Duration = Duration::from_secs(1);

pub struct Options {
    pub url: String,
    pub path: PathBuf,
    pub max_conns: usize,
    /// SQLite file for resume state and per-host memory; `None` disables both.
    pub store: Option<PathBuf>,
    pub cancel: CancellationToken,
    /// Measuring window. The tuner skips one window after each change, so 1 s gives a decision every ~2 s.
    pub tick: Duration,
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
    // Some servers (e.g. ThinkBroadband) answer 403 when there is no User-Agent.
    let client = reqwest::Client::builder()
        .user_agent(concat!("SpeedPull/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| Error::Net(e.to_string()))?;
    let info = probe(&client, &opts.url).await?;
    match info.size {
        Some(size) if info.ranges && size > 0 => {
            segmented(&opts, &client, &info.final_url, size, info.etag, progress).await
        }
        _ => single_stream(&opts, &client, &info.final_url, info.size, progress).await,
    }
}

/// One plain GET to the end; used when the server can't do ranges or the size is unknown. No resume.
async fn single_stream(
    opts: &Options,
    client: &reqwest::Client,
    url: &str,
    size: Option<u64>,
    progress: mpsc::Sender<Progress>,
) -> Result<Report, Error> {
    let began = Instant::now();
    let _ = std::fs::remove_file(&opts.path);
    let (wtx, whandle, _) = spawn_writer(&opts.path, size)?;
    let r = client.get(url).send().await?;
    if !r.status().is_success() {
        return Err(Error::Http(r.status().as_u16()));
    }
    let mut stream = r.bytes_stream();
    let (mut done, mut last_report) = (0u64, Instant::now());
    loop {
        let chunk = tokio::select! {
            c = stream.next() => c,
            _ = opts.cancel.cancelled() => { drop(wtx); finish_writer(whandle).await?; return Err(Error::Cancelled) }
        };
        let Some(chunk) = chunk else { break };
        let data = chunk?;
        let n = data.len() as u64;
        wtx.send(Chunk { seg: 0, offset: done, data }).await.map_err(|_| Error::Io("writer stopped".into()))?;
        done += n;
        if last_report.elapsed() >= opts.tick {
            let bps = done as f64 / began.elapsed().as_secs_f64();
            let _ = progress.try_send(Progress { done, total: size, conns: 1, bps });
            last_report = Instant::now();
        }
    }
    drop(wtx);
    finish_writer(whandle).await?;
    Ok(Report { bytes: done, secs: began.elapsed().as_secs_f64(), peak_conns: 1, rejects: 0 })
}

enum Ev {
    Started,
    Done { idx: usize, started: bool },
    Rejected { idx: usize },
    Failed { idx: usize, started: bool, err: Error },
}

async fn segmented(
    opts: &Options,
    client: &reqwest::Client,
    url: &str,
    size: u64,
    etag: Option<String>,
    progress: mpsc::Sender<Progress>,
) -> Result<Report, Error> {
    let began = Instant::now();
    let host = host_key(&opts.url);
    let store = opts.store.as_deref().map(Store::open).transpose()?;
    let job = Job { url: opts.url.clone(), path: opts.path.clone(), size, etag };

    let remembered = store.as_ref().and_then(|s| s.best_conns(&host).ok().flatten());
    let start_conns = remembered.unwrap_or(DEFAULT_START).min(opts.max_conns).max(1);
    let saved = match &store {
        Some(s) => s.load(&job.url, &job.path)?,
        None => None,
    };
    let segs = match saved {
        // Resume only if it is the same file version and our partial file is still there.
        Some((j, s)) if j == job && opts.path.exists() => Segments::from_saved(s),
        _ => {
            if let Some(s) = &store {
                s.clear(&job.url, &job.path)?;
            }
            let _ = std::fs::remove_file(&opts.path);
            Segments::new(size, start_conns)
        }
    };
    let resumed = segs.downloaded();

    let (wtx, whandle, written) = spawn_writer(&opts.path, Some(size))?;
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
    let (mut active, mut streaming, mut peak, mut rejects, mut failures) = (0usize, 0usize, 0usize, 0u32, 0u32);
    let mut tick = tokio::time::interval_at(tokio::time::Instant::now() + opts.tick, opts.tick);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay); // no catch-up bursts of tiny windows
    let mut save_iv = tokio::time::interval_at(tokio::time::Instant::now() + SAVE_EVERY, SAVE_EVERY);
    let (mut last_done, mut last_t) = (resumed, Instant::now());

    let outcome: Result<(), Error> = loop {
        while active < tuner.target() {
            let idx = {
                let mut s = segs.lock().unwrap();
                s.take_idle().or_else(|| s.split_largest(MIN_SPLIT))
            };
            let Some(idx) = idx else { break };
            active += 1;
            workers.spawn(worker(client.clone(), url.to_owned(), idx, segs.clone(), wtx.clone(), etx.clone()));
        }
        if active == 0 {
            break Ok(()); // nothing running and nothing left to hand out: every segment is done
        }

        tokio::select! {
            Some(ev) = erx.recv() => match ev {
                Ev::Started => {
                    streaming += 1;
                    peak = peak.max(streaming);
                }
                Ev::Done { idx, started } => {
                    active -= 1;
                    streaming -= started as usize;
                    segs.lock().unwrap().release(idx);
                }
                Ev::Rejected { idx } => {
                    active -= 1;
                    rejects += 1;
                    segs.lock().unwrap().release(idx);
                    tuner.on_reject(active);
                }
                Ev::Failed { idx, started, err } => {
                    active -= 1;
                    streaming -= started as usize;
                    segs.lock().unwrap().release(idx);
                    failures += 1;
                    if failures > MAX_FAILURES {
                        break Err(err);
                    }
                }
            },
            _ = tick.tick() => {
                let done = segs.lock().unwrap().downloaded();
                let bps = (done - last_done) as f64 / last_t.elapsed().as_secs_f64();
                (last_done, last_t) = (done, Instant::now());
                if streaming >= tuner.target() {
                    tuner.on_tick(bps); // only judge a count once all its connections are running
                }
                let _ = progress.try_send(Progress { done, total: Some(size), conns: streaming, bps });
            }
            _ = save_iv.tick() => save(&store)?,
            _ = opts.cancel.cancelled() => break Err(Error::Cancelled),
        }
    };

    workers.abort_all();
    while workers.join_next().await.is_some() {}
    drop(wtx);
    finish_writer(whandle).await?;

    match outcome {
        Ok(()) => {
            if let Some(s) = &store {
                s.set_best_conns(&host, tuner.best())?;
                s.clear(&job.url, &job.path)?;
            }
            Ok(Report { bytes: size - resumed, secs: began.elapsed().as_secs_f64(), peak_conns: peak, rejects })
        }
        Err(e) => {
            save(&store)?;
            Err(e)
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

/// Segments with `pos` set to what actually reached the file.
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

async fn worker(
    client: reqwest::Client,
    url: String,
    idx: usize,
    segs: Arc<Mutex<Segments>>,
    wtx: mpsc::Sender<Chunk>,
    etx: mpsc::UnboundedSender<Ev>,
) {
    let mut started = false;
    let ev = match fetch(&client, &url, idx, &segs, &wtx, &etx, &mut started).await {
        Ok(()) => Ev::Done { idx, started },
        Err(Error::Http(429 | 503)) if !started => Ev::Rejected { idx },
        Err(err) => Ev::Failed { idx, started, err },
    };
    let _ = etx.send(ev);
}

/// Streams one segment's remaining range. Stops early if another connection took over its tail.
async fn fetch(
    client: &reqwest::Client,
    url: &str,
    idx: usize,
    segs: &Mutex<Segments>,
    wtx: &mpsc::Sender<Chunk>,
    etx: &mpsc::UnboundedSender<Ev>,
    started: &mut bool,
) -> Result<(), Error> {
    let seg = segs.lock().unwrap().get(idx);
    if seg.remaining() == 0 {
        return Ok(());
    }
    let r = client.get(url).header(RANGE, format!("bytes={}-{}", seg.pos, seg.end - 1)).send().await?;
    if r.status() != StatusCode::PARTIAL_CONTENT {
        return Err(Error::Http(r.status().as_u16()));
    }
    *started = true;
    let _ = etx.send(Ev::Started);

    let mut stream = r.bytes_stream();
    while let Some(chunk) = stream.next().await {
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
    Err(Error::Net("server closed the connection early".into()))
}
