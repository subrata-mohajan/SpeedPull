use std::path::{Path, PathBuf};
use std::time::Duration;

use speedpull_manager::{Item, Manager, Settings, Snapshot, Status};
use testserver::{byte_at, spawn, Config};
use tokio::sync::mpsc;

const MIB: u64 = 1 << 20;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sp-mgr-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(d.join("dl")).unwrap();
    d
}

fn settings(dir: &Path, parallel: usize, max_conns: usize) -> Settings {
    Settings { folder: dir.join("dl"), parallel, max_conns, ..Settings::default() }
}

async fn open(dir: &Path, s: Settings) -> Manager {
    let (tx, mut rx) = mpsc::channel::<Snapshot>(64);
    tokio::spawn(async move { while rx.recv().await.is_some() {} });
    Manager::open(&dir.join("state.db"), s, tx).await.unwrap()
}

fn item(m: &Manager, id: i64) -> Item {
    m.list().into_iter().find(|i| i.id == id).expect("item exists")
}

/// Waits until `id` has `want` status (or panics after `secs`).
async fn wait_for(m: &Manager, id: i64, want: Status, secs: u64) {
    let end = tokio::time::Instant::now() + Duration::from_secs(secs);
    loop {
        let s = item(m, id).status;
        if s == want {
            return;
        }
        assert!(tokio::time::Instant::now() < end, "item {id} is {s:?}, wanted {want:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn assert_file_ok(path: &Path, size: u64) {
    let data = std::fs::read(path).unwrap();
    assert_eq!(data.len() as u64, size);
    assert_eq!(data.iter().enumerate().position(|(i, b)| *b != byte_at(i as u64)), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn parallel_limit_respected() {
    let addr = spawn(Config { size: 2 * MIB, per_conn_bps: Some(MIB / 2), ..Config::default() }).await;
    let dir = tmp("parallel");
    let m = open(&dir, settings(&dir, 2, 1)).await;
    let ids: Vec<i64> = futures_ids(&m, &format!("http://{addr}/file"), 3).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let st: Vec<Status> = ids.iter().map(|&i| item(&m, i).status).collect();
    assert_eq!(st.iter().filter(|s| **s == Status::Running).count(), 2, "{st:?}");
    assert_eq!(st.iter().filter(|s| **s == Status::Waiting).count(), 1, "{st:?}");
    for id in &ids {
        wait_for(&m, *id, Status::Done, 30).await;
    }
}

async fn futures_ids(m: &Manager, url: &str, n: usize) -> Vec<i64> {
    let mut v = Vec::new();
    for _ in 0..n {
        v.push(m.add(url).await.unwrap());
    }
    v
}

#[tokio::test(flavor = "multi_thread")]
async fn same_url_twice_gets_two_files() {
    let addr = spawn(Config { size: MIB, ..Config::default() }).await;
    let dir = tmp("twice");
    let m = open(&dir, settings(&dir, 3, 4)).await;
    let a = m.add(&format!("http://{addr}/file")).await.unwrap();
    let b = m.add(&format!("http://{addr}/file")).await.unwrap();
    wait_for(&m, a, Status::Done, 20).await;
    wait_for(&m, b, Status::Done, 20).await;
    assert_ne!(item(&m, a).path, item(&m, b).path);
    assert_file_ok(&item(&m, a).path, MIB);
    assert_file_ok(&item(&m, b).path, MIB);
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_then_resume_finishes_byte_exact() {
    let addr = spawn(Config { size: 8 * MIB, per_conn_bps: Some(MIB), ..Config::default() }).await;
    let dir = tmp("pause");
    let m = open(&dir, settings(&dir, 3, 2)).await;
    let id = m.add(&format!("http://{addr}/file")).await.unwrap();
    wait_for(&m, id, Status::Running, 5).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    m.pause(id).await;
    wait_for(&m, id, Status::Paused, 5).await;
    m.resume(id).await;
    wait_for(&m, id, Status::Done, 30).await;
    assert_file_ok(&item(&m, id).path, 8 * MIB);
}

#[tokio::test(flavor = "multi_thread")]
async fn cancel_removes_part() {
    let addr = spawn(Config { size: 8 * MIB, per_conn_bps: Some(MIB), ..Config::default() }).await;
    let dir = tmp("cancel");
    let m = open(&dir, settings(&dir, 3, 2)).await;
    let id = m.add(&format!("http://{addr}/file")).await.unwrap();
    wait_for(&m, id, Status::Running, 5).await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    m.cancel(id).await;
    wait_for(&m, id, Status::Failed("cancelled".into()), 5).await;
    let path = item(&m, id).path;
    let mut part = path.clone().into_os_string();
    part.push(".part");
    assert!(!PathBuf::from(part).exists(), ".part must be deleted");
    assert!(!path.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn remove_keeps_file() {
    let addr = spawn(Config { size: MIB, ..Config::default() }).await;
    let dir = tmp("remove");
    let m = open(&dir, settings(&dir, 3, 4)).await;
    let id = m.add(&format!("http://{addr}/file")).await.unwrap();
    wait_for(&m, id, Status::Done, 20).await;
    let path = item(&m, id).path;
    m.remove(id).await;
    assert!(m.list().iter().all(|i| i.id != id));
    assert_file_ok(&path, MIB);
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_resumes_running_keeps_paused() {
    let addr = spawn(Config { size: 8 * MIB, per_conn_bps: Some(MIB), ..Config::default() }).await;
    let dir = tmp("restart");
    let url = format!("http://{addr}/file");
    let m = open(&dir, settings(&dir, 3, 2)).await;
    let a = m.add(&url).await.unwrap();
    let b = m.add(&url).await.unwrap();
    wait_for(&m, a, Status::Running, 5).await;
    wait_for(&m, b, Status::Running, 5).await;
    m.pause(b).await;
    wait_for(&m, b, Status::Paused, 5).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    m.shutdown().await; // app closed while `a` runs

    let m = open(&dir, settings(&dir, 3, 2)).await;
    wait_for(&m, a, Status::Done, 30).await;
    assert_eq!(item(&m, b).status, Status::Paused);
    assert_file_ok(&item(&m, a).path, 8 * MIB);
}

#[test]
fn settings_roundtrip_and_defaults() {
    let dir = tmp("settings");
    let p = dir.join("settings.json");
    let d = Settings::load(&p);
    assert_eq!(
        (d.max_conns, d.parallel, d.close_to_tray, d.autostart, d.language.as_str()),
        (32, 3, true, false, "en")
    );
    let mut s = d.clone();
    s.language = "bn".into();
    s.networks_off = vec!["eth/aa".into()];
    s.save(&p).unwrap();
    assert_eq!(Settings::load(&p), s);
}

#[test]
fn set_settings_from_plain_thread_starts_waiting() {
    // Tauri runs non-async commands on the main thread, outside any tokio runtime.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = tmp("plainthread");
    let (m, id) = rt.block_on(async {
        let addr = spawn(Config { size: MIB, per_conn_bps: Some(MIB), ..Config::default() }).await;
        let m = open(&dir, settings(&dir, 1, 1)).await;
        let url = format!("http://{addr}/file");
        m.add(&url).await.unwrap();
        let id = m.add(&url).await.unwrap(); // waits: parallel 1
        (m, id)
    });
    let m = std::sync::Arc::new(m);
    let m2 = m.clone();
    let s = settings(&dir, 3, 1);
    std::thread::spawn(move || m2.set_settings(s)).join().expect("set_settings must not panic off-runtime");
    rt.block_on(wait_for(&m, id, Status::Done, 20));
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_then_quit_stays_paused() {
    let addr = spawn(Config { size: 8 * MIB, per_conn_bps: Some(MIB), ..Config::default() }).await;
    let dir = tmp("pausequit");
    let m = open(&dir, settings(&dir, 3, 2)).await;
    let id = m.add(&format!("http://{addr}/file")).await.unwrap();
    wait_for(&m, id, Status::Running, 5).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    m.pause(id).await;
    m.shutdown().await; // right after pause, before it settled
    assert_eq!(item(&m, id).status, Status::Paused);
    let m = open(&dir, settings(&dir, 3, 2)).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(item(&m, id).status, Status::Paused, "a paused download must not restart");
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_then_cancel_cancels() {
    let addr = spawn(Config { size: 8 * MIB, per_conn_bps: Some(MIB), ..Config::default() }).await;
    let dir = tmp("pausecancel");
    let m = open(&dir, settings(&dir, 3, 2)).await;
    let id = m.add(&format!("http://{addr}/file")).await.unwrap();
    wait_for(&m, id, Status::Running, 5).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    m.pause(id).await;
    m.cancel(id).await;
    wait_for(&m, id, Status::Failed("cancelled".into()), 5).await;
    let mut part = item(&m, id).path.into_os_string();
    part.push(".part");
    assert!(!PathBuf::from(part).exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_all_pauses_waiting_too() {
    let addr = spawn(Config { size: 8 * MIB, per_conn_bps: Some(MIB), ..Config::default() }).await;
    let dir = tmp("pauseall");
    let m = open(&dir, settings(&dir, 1, 1)).await;
    let ids = futures_ids(&m, &format!("http://{addr}/file"), 3).await;
    wait_for(&m, ids[0], Status::Running, 5).await;
    m.pause_all().await;
    for id in &ids {
        wait_for(&m, *id, Status::Paused, 5).await;
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(m.list().iter().all(|i| i.status == Status::Paused), "{:?}", m.list());
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_waiting_item_never_starts() {
    let addr = spawn(Config { size: MIB, per_conn_bps: Some(2 * MIB), ..Config::default() }).await;
    let dir = tmp("pausewait");
    let m = open(&dir, settings(&dir, 1, 1)).await;
    let a = m.add(&format!("http://{addr}/file")).await.unwrap();
    let b = m.add(&format!("http://{addr}/file")).await.unwrap();
    m.pause(b).await;
    wait_for(&m, a, Status::Done, 20).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(item(&m, b).status, Status::Paused);
}

#[tokio::test(flavor = "multi_thread")]
async fn remove_paused_deletes_part() {
    let addr = spawn(Config { size: 8 * MIB, per_conn_bps: Some(MIB), ..Config::default() }).await;
    let dir = tmp("removepaused");
    let m = open(&dir, settings(&dir, 3, 2)).await;
    let id = m.add(&format!("http://{addr}/file")).await.unwrap();
    wait_for(&m, id, Status::Running, 5).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    m.pause(id).await;
    wait_for(&m, id, Status::Paused, 5).await;
    let mut part = item(&m, id).path.into_os_string();
    part.push(".part");
    assert!(PathBuf::from(&part).exists());
    m.remove(id).await;
    assert!(!PathBuf::from(&part).exists(), "a removed unfinished download must not leave its .part");
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_adds_get_distinct_paths() {
    let addr = spawn(Config { size: MIB, per_conn_bps: Some(MIB / 4), ..Config::default() }).await;
    let dir = tmp("concurrent");
    let m = std::sync::Arc::new(open(&dir, settings(&dir, 1, 1)).await);
    let url = format!("http://{addr}/file");
    let tasks: Vec<_> = (0..6)
        .map(|_| {
            let (m, url) = (m.clone(), url.clone());
            tokio::spawn(async move { m.add(&url).await.unwrap() })
        })
        .collect();
    for t in tasks {
        t.await.unwrap();
    }
    let paths: std::collections::HashSet<_> =
        m.list().into_iter().map(|i| i.path.to_string_lossy().to_lowercase()).collect();
    assert_eq!(paths.len(), 6, "{paths:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn case_insensitive_name_reserved() {
    let a = spawn(Config {
        size: MIB,
        per_conn_bps: Some(MIB / 4),
        content_disposition: Some("attachment; filename=\"File.zip\"".into()),
        ..Config::default()
    })
    .await;
    let b = spawn(Config {
        size: MIB,
        content_disposition: Some("attachment; filename=\"file.zip\"".into()),
        ..Config::default()
    })
    .await;
    let dir = tmp("caseins");
    let m = open(&dir, settings(&dir, 1, 1)).await;
    let ia = m.add(&format!("http://{a}/file")).await.unwrap();
    let ib = m.add(&format!("http://{b}/file")).await.unwrap();
    let (pa, pb) = (item(&m, ia).path, item(&m, ib).path);
    assert_ne!(pa.to_string_lossy().to_lowercase(), pb.to_string_lossy().to_lowercase());
    assert_eq!(pb.file_name().unwrap(), "file (1).zip");
}

fn req(url: String, headers: &[(&str, &str)], hint: Option<&str>) -> speedpull_manager::AddRequest {
    speedpull_manager::AddRequest {
        url,
        headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
        name_hint: hint.map(str::to_owned),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn add_with_uses_cookies() {
    let addr = spawn(Config { size: 2 * MIB, require_cookie: Some("sid=1".into()), ..Config::default() }).await;
    let dir = tmp("addcookie");
    let m = open(&dir, settings(&dir, 3, 4)).await;
    let id = m.add_with(req(format!("http://{addr}/file"), &[("Cookie", "sid=1")], None)).await.unwrap();
    wait_for(&m, id, Status::Done, 20).await;
    assert_file_ok(&item(&m, id).path, 2 * MIB);
}

#[tokio::test(flavor = "multi_thread")]
async fn add_with_refuses_unreachable_link() {
    let addr = spawn(Config { size: MIB, ..Config::default() }).await;
    let dir = tmp("addunreach");
    let m = open(&dir, settings(&dir, 3, 4)).await;
    let e = m.add_with(req(format!("http://{addr}/missing"), &[], None)).await.unwrap_err();
    assert_eq!(e, speedpull_core::Error::Http(404));
    assert!(m.list().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn same_link_twice_within_30s_added_once() {
    let addr = spawn(Config { size: MIB, per_conn_bps: Some(MIB / 4), ..Config::default() }).await;
    let dir = tmp("dedupe");
    let m = open(&dir, settings(&dir, 3, 4)).await;
    let url = format!("http://{addr}/file");
    let a = m.add_with(req(url.clone(), &[("Referer", "https://x/page")], None)).await.unwrap();
    let b = m.add_with(req(url, &[("Referer", "https://x/page")], None)).await.unwrap();
    assert_eq!(a, b);
    assert_eq!(m.list().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn same_link_after_remove_or_cancel_is_added_again() {
    let addr = spawn(Config { size: 8 * MIB, per_conn_bps: Some(MIB), ..Config::default() }).await;
    let dir = tmp("dedupe-dead");
    let m = open(&dir, settings(&dir, 3, 4)).await;
    let url = format!("http://{addr}/file");
    let h = [("Referer", "https://x/page")];
    let a = m.add_with(req(url.clone(), &h, None)).await.unwrap();
    m.remove(a).await;
    let b = m.add_with(req(url.clone(), &h, None)).await.unwrap();
    assert_ne!(a, b, "a removed item must not swallow the new add");
    m.cancel(b).await;
    wait_for(&m, b, Status::Failed("cancelled".into()), 10).await;
    let c = m.add_with(req(url, &h, None)).await.unwrap();
    assert_ne!(b, c, "a cancelled item must not swallow the new add");
}

#[tokio::test(flavor = "multi_thread")]
async fn finished_file_gets_mark_of_the_web() {
    let addr = spawn(Config { size: MIB, ..Config::default() }).await;
    let dir = tmp("motw");
    let m = open(&dir, settings(&dir, 3, 4)).await;
    let url = format!("http://user:pw@{addr}/file");
    let id = m.add_with(req(url, &[("Referer", "https://x/page")], Some("setup.exe"))).await.unwrap();
    wait_for(&m, id, Status::Done, 20).await;
    let mut ads = item(&m, id).path.into_os_string();
    ads.push(":Zone.Identifier");
    let zone = std::fs::read_to_string(&ads).expect("Zone.Identifier stream");
    assert!(zone.starts_with("[ZoneTransfer]\r\nZoneId=3\r\n"), "{zone}");
    assert!(zone.contains("ReferrerUrl=https://x/page\r\n"), "{zone}");
    assert!(zone.contains(&format!("HostUrl=http://{addr}/file\r\n")), "user:pw must not be kept: {zone}");
}

#[tokio::test(flavor = "multi_thread")]
async fn name_hint_used_when_no_content_disposition() {
    let addr = spawn(Config { size: MIB, ..Config::default() }).await;
    let dir = tmp("hint");
    let m = open(&dir, settings(&dir, 3, 4)).await;
    let id = m.add_with(req(format!("http://{addr}/file"), &[], Some("movie.mkv"))).await.unwrap();
    assert_eq!(item(&m, id).path.file_name().unwrap(), "movie.mkv");
}

#[tokio::test(flavor = "multi_thread")]
async fn restart_without_cookies_says_login_needed() {
    let addr = spawn(Config {
        size: 8 * MIB,
        per_conn_bps: Some(MIB),
        require_cookie: Some("sid=1".into()),
        ..Config::default()
    })
    .await;
    let dir = tmp("loginneeded");
    let m = open(&dir, settings(&dir, 3, 2)).await;
    let id = m.add_with(req(format!("http://{addr}/file"), &[("Cookie", "sid=1")], None)).await.unwrap();
    wait_for(&m, id, Status::Running, 5).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    m.pause(id).await;
    wait_for(&m, id, Status::Paused, 5).await;
    m.shutdown().await;
    let m = open(&dir, settings(&dir, 3, 2)).await; // cookies were only in memory
    m.resume(id).await;
    wait_for(&m, id, Status::Failed("Login needed — download again from the browser".into()), 10).await;
}
