use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use testserver::{byte_at, spawn, Config};

const MIB: u64 = 1 << 20;

fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sp-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The CLI with its state database inside `dir`.
fn speedpull(dir: &Path, url: &str, out: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_speedpull"));
    c.args(["get", url, "-o"]).arg(out).env("LOCALAPPDATA", dir).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

fn assert_file_ok(path: &Path, size: u64) {
    let data = std::fs::read(path).unwrap();
    assert_eq!(data.len() as u64, size);
    assert_eq!(data.iter().enumerate().position(|(i, b)| *b != byte_at(i as u64)), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn keeps_existing_file() {
    let addr = spawn(Config { size: MIB, ..Config::default() }).await;
    let dir = tmp("keep");
    let out = dir.join("out.bin");
    std::fs::write(&out, b"keep me").unwrap();
    let o = speedpull(&dir, &format!("http://{addr}/file"), &out).output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(std::fs::read(&out).unwrap(), b"keep me");
    assert_file_ok(&dir.join("out (1).bin"), MIB);
}

#[tokio::test(flavor = "multi_thread")]
async fn hard_kill_then_resume_is_byte_exact() {
    let size = 64 * MIB;
    let addr = spawn(Config { size, per_conn_bps: Some(2 * MIB), ..Config::default() }).await;
    let dir = tmp("kill");
    let out = dir.join("out.bin");
    let url = format!("http://{addr}/file");

    let mut child = speedpull(&dir, &url, &out).spawn().unwrap();
    tokio::time::sleep(Duration::from_secs(4)).await;
    child.kill().unwrap(); // TerminateProcess: no cleanup code runs
    child.wait().unwrap();
    assert!(!out.exists(), "killed run must not leave a file under the final name");

    let o = speedpull(&dir, &url, &out).output().unwrap();
    let text = String::from_utf8_lossy(&o.stdout);
    assert!(o.status.success(), "{text}{}", String::from_utf8_lossy(&o.stderr));
    assert_file_ok(&out, size);
    let fetched: f64 = text.split("Done: ").nth(1).unwrap().split(' ').next().unwrap().parse().unwrap();
    assert!(fetched < 60.0, "second run fetched {fetched} MB of 67.1 MB: it did not resume");
}
