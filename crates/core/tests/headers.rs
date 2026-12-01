use std::path::{Path, PathBuf};
use std::time::Duration;

use speedpull_core::engine::{download, Options, Progress, Report};
use speedpull_core::Error;
use testserver::{byte_at, spawn, spawn_spy, Config};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const MIB: u64 = 1 << 20;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sp-headers-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn opts(url: String, dir: &Path, headers: &[(&str, &str)]) -> Options {
    Options {
        url,
        path: dir.join("out.bin"),
        max_conns: 8,
        store: None,
        cancel: CancellationToken::new(),
        tick: Duration::from_millis(300),
        stall: Duration::from_secs(2),
        retry_base: Duration::from_millis(10),
        sources: vec![],
        headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    }
}

async fn run(o: Options) -> Result<Report, Error> {
    let (tx, mut rx) = mpsc::channel::<Progress>(64);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    tokio::time::timeout(Duration::from_secs(60), download(o, tx)).await.expect("hung")
}

fn assert_file_ok(path: &Path, size: u64) {
    let data = std::fs::read(path).unwrap();
    assert_eq!(data.len() as u64, size);
    assert_eq!(data.iter().enumerate().position(|(i, b)| *b != byte_at(i as u64)), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn cookie_required_download_works() {
    let addr = spawn(Config { size: 4 * MIB, require_cookie: Some("session=abc".into()), ..Config::default() }).await;
    let dir = tmp("cookie");
    run(opts(format!("http://{addr}/file"), &dir, &[("Cookie", "session=abc; x=1")])).await.unwrap();
    assert_file_ok(&dir.join("out.bin"), 4 * MIB);
    let dir2 = tmp("nocookie");
    assert_eq!(run(opts(format!("http://{addr}/file"), &dir2, &[])).await.unwrap_err(), Error::Http(403));
}

#[tokio::test(flavor = "multi_thread")]
async fn cookie_dropped_on_cross_host_redirect() {
    let (b, b_seen) = spawn_spy(Config { size: 2 * MIB, ..Config::default() }).await;
    // Same machine, different host name: a different site as far as the client knows.
    let target = format!("http://localhost:{}/file", b.port());
    let (a, _) = spawn_spy(Config { redirect_to: Some(target), ..Config::default() }).await;
    let dir = tmp("redirect");
    run(opts(format!("http://{a}/file"), &dir, &[("Cookie", "session=secret")])).await.unwrap();
    assert_file_ok(&dir.join("out.bin"), 2 * MIB);
    let seen = b_seen.lock().unwrap().clone();
    assert!(!seen.is_empty());
    assert!(seen.iter().all(|s| s.cookie.is_none()), "cookie leaked to another host: {seen:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn referer_and_user_agent_sent() {
    let (addr, seen) = spawn_spy(Config { size: MIB, ..Config::default() }).await;
    let dir = tmp("referer");
    let h = [("Referer", "https://site.example/page"), ("User-Agent", "Mozilla/5.0 Test")];
    run(opts(format!("http://{addr}/file"), &dir, &h)).await.unwrap();
    let seen = seen.lock().unwrap().clone();
    assert!(seen.iter().all(|s| s.referer.as_deref() == Some("https://site.example/page")), "{seen:?}");
    assert!(seen.iter().all(|s| s.user_agent.as_deref() == Some("Mozilla/5.0 Test")), "{seen:?}");
}
