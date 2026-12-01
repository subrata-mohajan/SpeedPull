use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use speedpull_core::engine::{download, Options, Progress, Source};
use testserver::{byte_at, spawn_recording, Config};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const MIB: u64 = 1 << 20;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sp-multinet-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn src(ip: &str) -> Source {
    Source { id: ip.into(), local_ip: Some(ip.parse().unwrap()) }
}

fn opts(url: String, dir: &Path, sources: Vec<Source>) -> Options {
    Options {
        url,
        path: dir.join("out.bin"),
        max_conns: 16,
        store: None,
        cancel: CancellationToken::new(),
        tick: Duration::from_millis(300),
        stall: Duration::from_secs(2),
        retry_base: Duration::from_millis(10),
        sources,
        headers: vec![],
    }
}

fn assert_file_ok(path: &Path, size: u64) {
    let data = std::fs::read(path).unwrap();
    assert_eq!(data.len() as u64, size);
    assert_eq!(data.iter().enumerate().position(|(i, b)| *b != byte_at(i as u64)), None);
}

async fn run(o: Options) -> speedpull_core::engine::Report {
    let (tx, mut rx) = mpsc::channel::<Progress>(64);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    tokio::time::timeout(Duration::from_secs(60), download(o, tx)).await.expect("hung").unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn uses_every_source() {
    let (addr, peers) =
        spawn_recording(Config { size: 32 * MIB, per_conn_bps: Some(2 * MIB), ..Config::default() }).await;
    let dir = tmp("every");
    let r = run(opts(format!("http://{addr}/file"), &dir, vec![src("127.0.0.1"), src("127.0.0.2")])).await;
    assert_file_ok(&dir.join("out.bin"), 32 * MIB);
    let seen = peers.lock().unwrap().clone();
    assert!(seen.contains(&"127.0.0.1".parse::<IpAddr>().unwrap()), "{seen:?}");
    assert!(seen.contains(&"127.0.0.2".parse::<IpAddr>().unwrap()), "{seen:?}");
    assert_eq!(r.per_network.len(), 2);
    assert!(r.per_network.iter().all(|n| n.bps > 0.0), "{:?}", r.per_network);
}

#[tokio::test(flavor = "multi_thread")]
async fn source_failing_midway_is_dropped() {
    // 192.0.2.1 is TEST-NET-1: not on this machine, so binding to it fails every time.
    let (addr, _) = spawn_recording(Config { size: 16 * MIB, per_conn_bps: Some(4 * MIB), ..Config::default() }).await;
    let dir = tmp("drop");
    run(opts(format!("http://{addr}/file"), &dir, vec![src("127.0.0.1"), src("192.0.2.1")])).await;
    assert_file_ok(&dir.join("out.bin"), 16 * MIB);
}

#[tokio::test(flavor = "multi_thread")]
async fn single_default_source_unchanged() {
    let (addr, _) = spawn_recording(Config { size: 64 * MIB, per_conn_bps: Some(4 * MIB), ..Config::default() }).await;
    let dir = tmp("single");
    let r = run(opts(format!("http://{addr}/file"), &dir, vec![])).await;
    assert_file_ok(&dir.join("out.bin"), 64 * MIB);
    assert!(r.peak_conns > 4, "peak {}", r.peak_conns);
    assert_eq!(r.per_network.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn source_dying_midway_is_dropped() {
    let dead: IpAddr = "127.0.0.2".parse().unwrap();
    let cfg = Config {
        size: 32 * MIB,
        per_conn_bps: Some(2 * MIB),
        dead_peer_after: Some((dead, 4 * MIB)),
        ..Config::default()
    };
    let (addr, _) = spawn_recording(cfg).await;
    let dir = tmp("dying");
    run(opts(format!("http://{addr}/file"), &dir, vec![src("127.0.0.1"), src("127.0.0.2")])).await;
    assert_file_ok(&dir.join("out.bin"), 32 * MIB);
}
