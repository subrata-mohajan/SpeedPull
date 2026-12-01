use speedpull_core::probe::probe;
use testserver::{spawn, Config};

#[tokio::test]
async fn probe_range_server() {
    let addr = spawn(Config::default()).await;
    let p = probe(&reqwest::Client::new(), &format!("http://{addr}/file"), &reqwest::header::HeaderMap::new())
        .await
        .unwrap();
    assert_eq!(p.size, Some(64 << 20));
    assert!(p.ranges);
    assert_eq!(p.etag.as_deref(), Some("\"v1\""));
}

#[tokio::test]
async fn probe_no_range_server() {
    let addr = spawn(Config { size: 5000, ranges: false, ..Config::default() }).await;
    let p = probe(&reqwest::Client::new(), &format!("http://{addr}/file"), &reqwest::header::HeaderMap::new())
        .await
        .unwrap();
    assert!(!p.ranges);
    assert_eq!(p.size, Some(5000));
}

#[tokio::test]
async fn probe_no_length() {
    let addr = spawn(Config { size: 5000, ranges: false, content_length: false, ..Config::default() }).await;
    let p = probe(&reqwest::Client::new(), &format!("http://{addr}/file"), &reqwest::header::HeaderMap::new())
        .await
        .unwrap();
    assert!(!p.ranges);
    assert_eq!(p.size, None);
}

#[tokio::test]
async fn probe_http_error() {
    let addr = spawn(Config::default()).await;
    let e = probe(&reqwest::Client::new(), &format!("http://{addr}/missing"), &reqwest::header::HeaderMap::new())
        .await
        .unwrap_err();
    assert!(matches!(e, speedpull_core::Error::Http(404)), "{e:?}");
}

#[tokio::test]
async fn probe_reads_content_disposition() {
    let addr = spawn(Config {
        size: 10,
        content_disposition: Some("attachment; filename=\"x.bin\"".into()),
        ..Config::default()
    })
    .await;
    let p = probe(&reqwest::Client::new(), &format!("http://{addr}/file"), &reqwest::header::HeaderMap::new())
        .await
        .unwrap();
    assert_eq!(p.content_disposition.as_deref(), Some("attachment; filename=\"x.bin\""));
}

#[tokio::test]
async fn probe_reads_raw_utf8_content_disposition() {
    let addr = spawn(Config {
        size: 10,
        content_disposition: Some("attachment; filename=\"বই.pdf\"".into()),
        ..Config::default()
    })
    .await;
    let p = probe(&reqwest::Client::new(), &format!("http://{addr}/file"), &reqwest::header::HeaderMap::new())
        .await
        .unwrap();
    assert_eq!(p.content_disposition.as_deref(), Some("attachment; filename=\"বই.pdf\""));
}
