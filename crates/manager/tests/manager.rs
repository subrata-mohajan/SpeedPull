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
    assert_eq!((d.max_conns, d.parallel, d.close_to_tray, d.autostart, d.language.as_str()), (32, 3, true, false, "en"));
    let mut s = d.clone();
    s.language = "bn".into();
    s.networks_off = vec!["eth/aa".into()];
    s.save(&p).unwrap();
    assert_eq!(Settings::load(&p), s);
}
