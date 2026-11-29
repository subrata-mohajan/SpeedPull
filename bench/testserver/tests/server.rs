use std::time::Instant;
use testserver::{byte_at, spawn, Config};

fn small(size: u64) -> Config {
    Config { size, ..Config::default() }
}

#[tokio::test]
async fn serves_full_file() {
    let addr = spawn(small(1 << 20)).await;
    let r = reqwest::get(format!("http://{addr}/file")).await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.headers()["etag"], "\"v1\"");
    let body = r.bytes().await.unwrap();
    assert_eq!(body.len() as u64, 1 << 20);
    assert!(body.iter().enumerate().all(|(i, b)| *b == byte_at(i as u64)));
}

#[tokio::test]
async fn serves_range() {
    let addr = spawn(small(1000)).await;
    let r = reqwest::Client::new()
        .get(format!("http://{addr}/file"))
        .header("Range", "bytes=10-19")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 206);
    assert_eq!(r.headers()["content-range"], "bytes 10-19/1000");
    let body = r.bytes().await.unwrap();
    assert_eq!(body.to_vec(), (10..20).map(byte_at).collect::<Vec<_>>());
}

#[tokio::test]
async fn no_range_mode_ignores_range() {
    let addr = spawn(Config { size: 100, ranges: false, ..Config::default() }).await;
    let r = reqwest::Client::new()
        .get(format!("http://{addr}/file"))
        .header("Range", "bytes=10-19")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(r.bytes().await.unwrap().len(), 100);
}

#[tokio::test]
async fn no_length_mode_omits_content_length() {
    let addr = spawn(Config { size: 100, content_length: false, ranges: false, ..Config::default() }).await;
    let r = reqwest::get(format!("http://{addr}/file")).await.unwrap();
    assert!(r.headers().get("content-length").is_none());
    assert_eq!(r.bytes().await.unwrap().len(), 100);
}

#[tokio::test]
async fn rejects_over_limit() {
    let addr = spawn(Config { size: 10 << 20, per_conn_bps: Some(100_000), max_conns: Some(1), ..Config::default() }).await;
    let url = format!("http://{addr}/file");
    let first = reqwest::get(&url).await.unwrap(); // body kept open
    assert_eq!(first.status(), 200);
    let second = reqwest::get(&url).await.unwrap();
    assert_eq!(second.status(), 503);
    drop(first);
}

#[tokio::test]
async fn per_conn_cap() {
    let addr = spawn(Config { size: 1 << 20, per_conn_bps: Some(2 << 20), ..Config::default() }).await;
    let t = Instant::now();
    let body = reqwest::get(format!("http://{addr}/file")).await.unwrap().bytes().await.unwrap();
    assert_eq!(body.len(), 1 << 20);
    assert!(t.elapsed().as_secs_f64() >= 0.4, "took {:?}", t.elapsed());
}

#[tokio::test]
async fn config_change_applies_to_next_request() {
    let (addr, cfg) = testserver::spawn_shared(small(100)).await;
    cfg.write().unwrap().etag = "v2".into();
    let r = reqwest::get(format!("http://{addr}/file")).await.unwrap();
    assert_eq!(r.headers()["etag"], "\"v2\"");
}

#[test]
fn etag_v1_content_is_byte_at() {
    assert!((0..10_000).all(|i| testserver::byte_at_etag(i, "v1") == byte_at(i)));
    assert_ne!(testserver::byte_at_etag(0, "v2"), byte_at(0));
}
