use std::path::{Path, PathBuf};
use std::time::Duration;

use speedpull_core::engine::{download, Options, Progress, Report};
use speedpull_core::Error;
use testserver::{byte_at, byte_at_etag, spawn, spawn_shared, Config};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const MIB: u64 = 1 << 20;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sp-engine-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn opts(url: String, dir: &Path) -> Options {
    Options {
        url,
        path: dir.join("out.bin"),
        max_conns: 32,
        store: Some(dir.join("state.db")),
        cancel: CancellationToken::new(),
        tick: Duration::from_millis(300),
        stall: Duration::from_secs(1),
        retry_base: Duration::from_millis(10),
        sources: vec![],
        headers: vec![],
    }
}

fn assert_file_ok(path: &Path, size: u64) {
    let data = std::fs::read(path).unwrap();
    assert_eq!(data.len() as u64, size, "file size");
    let bad = data.iter().enumerate().position(|(i, b)| *b != byte_at(i as u64));
    assert_eq!(bad, None, "first wrong byte");
}

async fn run(o: Options) -> Result<Report, Error> {
    let (tx, mut rx) = mpsc::channel::<Progress>(64);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    download(o, tx).await
}

#[tokio::test(flavor = "multi_thread")]
async fn downloads_full_file_multi_conn() {
    let addr = spawn(Config { size: 64 * MIB, per_conn_bps: Some(4 * MIB), ..Config::default() }).await;
    let dir = tmp("multi");
    let r = run(opts(format!("http://{addr}/file"), &dir)).await.unwrap();
    assert_file_ok(&dir.join("out.bin"), 64 * MIB);
    assert_eq!(r.bytes, 64 * MIB);
    assert!(r.peak_conns > 4, "peak {}", r.peak_conns);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_range_server_single_stream() {
    let addr = spawn(Config { size: 3 * MIB, ranges: false, ..Config::default() }).await;
    let dir = tmp("norange");
    let r = run(opts(format!("http://{addr}/file"), &dir)).await.unwrap();
    assert_file_ok(&dir.join("out.bin"), 3 * MIB);
    assert_eq!(r.peak_conns, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_size_single_stream() {
    let addr = spawn(Config { size: 3 * MIB, ranges: false, content_length: false, ..Config::default() }).await;
    let dir = tmp("nolen");
    let r = run(opts(format!("http://{addr}/file"), &dir)).await.unwrap();
    assert_file_ok(&dir.join("out.bin"), 3 * MIB);
    assert_eq!(r.bytes, 3 * MIB);
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_limited_server_finishes() {
    let addr =
        spawn(Config { size: 16 * MIB, per_conn_bps: Some(4 * MIB), max_conns: Some(2), ..Config::default() }).await;
    let dir = tmp("limited");
    let r = run(opts(format!("http://{addr}/file"), &dir)).await.unwrap();
    assert_file_ok(&dir.join("out.bin"), 16 * MIB);
    assert!(r.rejects >= 1, "rejects {}", r.rejects);
    assert!(r.peak_conns <= 2, "peak {}", r.peak_conns);
}

/// Starts a download and cancels it once ~30% is done.
async fn cancel_at_30(o: Options, size: u64) {
    let cancel = o.cancel.clone();
    let (tx, mut rx) = mpsc::channel::<Progress>(64);
    tokio::spawn(async move {
        while let Some(p) = rx.recv().await {
            if p.done * 10 >= size * 3 {
                cancel.cancel();
            }
        }
    });
    assert_eq!(download(o, tx).await.unwrap_err(), Error::Cancelled);
}

#[tokio::test(flavor = "multi_thread")]
async fn resume_after_cancel() {
    let size = 32 * MIB;
    let addr = spawn(Config { size, per_conn_bps: Some(2 * MIB), ..Config::default() }).await;
    let dir = tmp("resume");
    let url = format!("http://{addr}/file");
    cancel_at_30(opts(url.clone(), &dir), size).await;
    let r = run(opts(url, &dir)).await.unwrap();
    assert_file_ok(&dir.join("out.bin"), size);
    assert!(r.bytes < size * 8 / 10, "second run fetched {} of {}", r.bytes, size);
}

#[tokio::test(flavor = "multi_thread")]
async fn etag_change_restarts() {
    let size = 32 * MIB;
    let (addr, cfg) = spawn_shared(Config { size, per_conn_bps: Some(2 * MIB), ..Config::default() }).await;
    let dir = tmp("etag");
    let url = format!("http://{addr}/file");
    cancel_at_30(opts(url.clone(), &dir), size).await;
    cfg.write().unwrap().etag = "v2".into();
    let r = run(opts(url, &dir)).await.unwrap();
    let data = std::fs::read(dir.join("out.bin")).unwrap();
    assert!(data.iter().enumerate().all(|(i, b)| *b == byte_at_etag(i as u64, "v2")), "must be the new version");
    assert_eq!(r.bytes, size, "must refetch everything");
}

#[tokio::test(flavor = "multi_thread")]
async fn ramps_close_to_max_on_open_server() {
    let addr = spawn(Config { size: 128 * MIB, per_conn_bps: Some(2 * MIB), ..Config::default() }).await;
    let dir = tmp("ramp");
    let mut o = opts(format!("http://{addr}/file"), &dir);
    o.max_conns = 16;
    let r = run(o).await.unwrap();
    assert_file_ok(&dir.join("out.bin"), 128 * MIB);
    assert!(r.peak_conns >= 14, "peak {} (4 -> 6 -> 9 -> 14 -> 16 expected)", r.peak_conns);
}

#[tokio::test(flavor = "multi_thread")]
async fn host_memory_is_per_port() {
    let limited =
        spawn(Config { size: 8 * MIB, per_conn_bps: Some(4 * MIB), max_conns: Some(2), ..Config::default() }).await;
    let dir = tmp("hostport");
    run(opts(format!("http://{limited}/file"), &dir)).await.unwrap();
    let store = speedpull_core::store::Store::open(&dir.join("state.db")).unwrap();
    assert_eq!(store.best_conns(&limited.to_string()).unwrap(), Some(2), "key is host:port");
    assert_eq!(store.best_conns("127.0.0.1").unwrap(), None, "bare host must not be used");
}

#[tokio::test(flavor = "multi_thread")]
async fn sends_user_agent() {
    // ThinkBroadband answers 403 to requests without a User-Agent (bench run 2026-11-29).
    let addr = spawn(Config { size: 2 * MIB, require_user_agent: true, ..Config::default() }).await;
    let dir = tmp("ua");
    run(opts(format!("http://{addr}/file"), &dir)).await.unwrap();
    assert_file_ok(&dir.join("out.bin"), 2 * MIB);
}

/// Fails the test instead of hanging forever.
async fn within<T>(secs: u64, f: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(secs), f).await.expect("download hung")
}

#[tokio::test(flavor = "multi_thread")]
async fn recovers_from_stalled_connection() {
    let addr = spawn(Config { size: 8 * MIB, stall_once: true, ..Config::default() }).await;
    let dir = tmp("stall");
    within(30, run(opts(format!("http://{addr}/file"), &dir))).await.unwrap();
    assert_file_ok(&dir.join("out.bin"), 8 * MIB);
}

#[tokio::test(flavor = "multi_thread")]
async fn gives_up_when_every_range_is_rejected() {
    let addr = spawn(Config { size: 8 * MIB, status_after_first: Some(503), ..Config::default() }).await;
    let dir = tmp("all503");
    let e = within(30, run(opts(format!("http://{addr}/file"), &dir))).await.unwrap_err();
    assert_eq!(e, Error::Http(503));
}

#[tokio::test(flavor = "multi_thread")]
async fn gives_up_after_repeated_failures() {
    let addr = spawn(Config { size: 8 * MIB, status_after_first: Some(500), ..Config::default() }).await;
    let dir = tmp("all500");
    let e = within(30, run(opts(format!("http://{addr}/file"), &dir))).await.unwrap_err();
    assert_eq!(e, Error::Http(500));
}

#[tokio::test(flavor = "multi_thread")]
async fn rejects_wrong_content_range() {
    let addr = spawn(Config { size: 8 * MIB, shift_ranges: true, ..Config::default() }).await;
    let dir = tmp("shift");
    let r = within(30, run(opts(format!("http://{addr}/file"), &dir))).await;
    assert!(matches!(r, Err(Error::Net(_))), "must not report success on misplaced bytes: {r:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn file_changed_mid_download_restarts_cleanly() {
    let size = 32 * MIB;
    let (addr, cfg) = spawn_shared(Config { size, per_conn_bps: Some(2 * MIB), ..Config::default() }).await;
    let dir = tmp("midchange");
    let (tx, mut rx) = mpsc::channel::<Progress>(64);
    tokio::spawn(async move {
        while let Some(p) = rx.recv().await {
            if p.done * 10 >= size * 3 {
                cfg.write().unwrap().etag = "v2".into();
            }
        }
    });
    within(60, download(opts(format!("http://{addr}/file"), &dir), tx)).await.unwrap();
    let data = std::fs::read(dir.join("out.bin")).unwrap();
    assert_eq!(data.len() as u64, size);
    let is = |v: &str| data.iter().enumerate().all(|(i, b)| *b == byte_at_etag(i as u64, v));
    assert!(is("v1") || is("v2"), "file mixes old and new versions");
}

#[tokio::test(flavor = "multi_thread")]
async fn partial_data_lives_in_part_file() {
    let size = 32 * MIB;
    let addr = spawn(Config { size, per_conn_bps: Some(2 * MIB), ..Config::default() }).await;
    let dir = tmp("part");
    let url = format!("http://{addr}/file");
    cancel_at_30(opts(url.clone(), &dir), size).await;
    assert!(!dir.join("out.bin").exists(), "unfinished data must not sit under the final name");
    assert!(dir.join("out.bin.part").exists());
    run(opts(url, &dir)).await.unwrap();
    assert!(!dir.join("out.bin.part").exists());
    assert_file_ok(&dir.join("out.bin"), size);
}

#[tokio::test(flavor = "multi_thread")]
async fn doctor_reports_connection_limit() {
    use speedpull_core::doctor::Verdict;
    let addr =
        spawn(Config { size: 16 * MIB, per_conn_bps: Some(4 * MIB), max_conns: Some(2), ..Config::default() }).await;
    let dir = tmp("doctor");
    let (tx, mut rx) = mpsc::channel::<Progress>(256);
    let seen = tokio::spawn(async move {
        let mut v = Vec::new();
        while let Some(p) = rx.recv().await {
            v.push(p.doctor);
        }
        v
    });
    within(60, download(opts(format!("http://{addr}/file"), &dir), tx)).await.unwrap();
    let verdicts = seen.await.unwrap();
    assert!(verdicts.contains(&Verdict::ServerLimitsConnections), "{verdicts:?}");
}

/// A server that accepts TCP but never answers.
async fn silent_server() -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((s, _)) = l.accept().await {
            held.push(s);
        }
    });
    format!("http://{addr}/file")
}

#[tokio::test(flavor = "multi_thread")]
async fn silent_server_times_out() {
    let dir = tmp("silent");
    let r = within(10, run(opts(silent_server().await, &dir))).await;
    assert!(matches!(r, Err(Error::Net(_))), "{r:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn silent_server_is_cancellable() {
    let dir = tmp("silentcancel");
    let mut o = opts(silent_server().await, &dir);
    o.stall = Duration::from_secs(60);
    let c = o.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(300)).await;
        c.cancel();
    });
    assert_eq!(within(5, run(o)).await.unwrap_err(), Error::Cancelled);
}

#[tokio::test(flavor = "multi_thread")]
async fn finished_file_never_replaces_existing() {
    let addr = spawn(Config { size: 4 * MIB, ..Config::default() }).await;
    let dir = tmp("noreplace");
    std::fs::write(dir.join("out.bin"), b"user file").unwrap();
    let r = run(opts(format!("http://{addr}/file"), &dir)).await.unwrap();
    assert_eq!(std::fs::read(dir.join("out.bin")).unwrap(), b"user file");
    assert_eq!(r.path, dir.join("out (1).bin"));
    assert_file_ok(&r.path, 4 * MIB);
}
