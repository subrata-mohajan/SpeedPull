use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use speedpull_host::{forward, read_message, serve, write_message, Handler, HostError, MAX_MESSAGE};

fn test_pipe(name: &str) -> String {
    format!(r"\\.\pipe\speedpull-test-{name}-{}", std::process::id())
}

fn echo() -> Handler {
    Arc::new(|v: Value| Box::pin(async move { json!({ "ok": true, "echo": v }) }))
}

#[test]
fn roundtrip_framing() {
    let mut buf = Vec::new();
    write_message(&mut buf, &json!({"type": "ping"})).unwrap();
    assert_eq!(u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize, buf.len() - 4);
    assert_eq!(read_message(&mut Cursor::new(buf)).unwrap(), json!({"type": "ping"}));
}

#[test]
fn rejects_oversized_message() {
    let mut buf = ((MAX_MESSAGE + 1) as u32).to_le_bytes().to_vec();
    buf.extend(std::iter::repeat_n(b' ', 16));
    assert!(matches!(read_message(&mut Cursor::new(buf)), Err(HostError::TooLarge(_))));
}

#[test]
fn rejects_bad_json() {
    let body = b"{not json";
    let mut buf = (body.len() as u32).to_le_bytes().to_vec();
    buf.extend_from_slice(body);
    assert!(matches!(read_message(&mut Cursor::new(buf)), Err(HostError::BadJson(_))));
}

#[tokio::test(flavor = "multi_thread")]
async fn forwards_reply_from_app() {
    let pipe = test_pipe("fwd");
    tokio::spawn(serve(pipe.clone(), echo()));
    tokio::time::sleep(Duration::from_millis(200)).await;
    let reply = forward(&json!({"type": "add", "url": "https://x/a.zip"}), &pipe, &|| Ok(())).await;
    assert_eq!(reply["ok"], true);
    assert_eq!(reply["echo"]["url"], "https://x/a.zip");
}

#[tokio::test(flavor = "multi_thread")]
async fn ping_without_app_does_not_launch() {
    let launched = Arc::new(AtomicUsize::new(0));
    let l = launched.clone();
    let reply = forward(&json!({"type": "ping"}), &test_pipe("noapp"), &move || {
        l.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .await;
    assert_eq!(reply, json!({"ok": false, "error": "not running"}));
    assert_eq!(launched.load(Ordering::SeqCst), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn add_starts_app_when_pipe_missing() {
    let pipe = test_pipe("start");
    let launched = Arc::new(AtomicUsize::new(0));
    let (l, p, rt) = (launched.clone(), pipe.clone(), tokio::runtime::Handle::current());
    // The "app" comes up 300 ms after it is launched.
    let launcher = move || {
        l.fetch_add(1, Ordering::SeqCst);
        let p = p.clone();
        rt.spawn(async move {
            tokio::time::sleep(Duration::from_millis(300)).await;
            serve(p, echo()).await
        });
        Ok(())
    };
    let reply = forward(&json!({"type": "add", "url": "https://x/b.zip"}), &pipe, &launcher).await;
    assert_eq!(reply["ok"], true, "{reply}");
    assert_eq!(launched.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn server_survives_silent_and_broken_clients() {
    use tokio::io::AsyncWriteExt;
    use tokio::net::windows::named_pipe::ClientOptions;
    let pipe = test_pipe("survive");
    tokio::spawn(serve(pipe.clone(), echo()));
    tokio::time::sleep(Duration::from_millis(200)).await;
    // One client connects and says nothing, one leaves at once, one sends half a frame and leaves.
    let open = || async {
        loop {
            match ClientOptions::new().open(&pipe) {
                Ok(c) => return c,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await, // next instance not up yet
            }
        }
    };
    let _silent = open().await;
    drop(open().await);
    let mut half = open().await;
    half.write_all(&[200, 0]).await.unwrap();
    drop(half);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let reply = forward(&json!({"type": "ping"}), &pipe, &|| Ok(())).await;
    assert_eq!(reply["ok"], true, "{reply}");
}

#[test]
fn pipe_name_is_per_user_sid() {
    let name = speedpull_host::pipe_name();
    assert!(name.starts_with(r"\\.\pipe\speedpull-S-1-5-"), "{name}");
}
