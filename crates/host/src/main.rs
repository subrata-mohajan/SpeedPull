//! speedpull-host.exe — started by the browser for each native message.

use std::io;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::json;
use speedpull_host::{forward, pipe_name, read_message, write_message};

const DETACHED_PROCESS: u32 = 0x0000_0008;
/// Firefox runs the host in a job object that kills its children; the app must leave that job.
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// The desktop app's file name, dev and installed (tauri.conf.json mainBinaryName). Not "SpeedPull.exe":
/// Windows ignores case, so that name also matches the CLI, speedpull.exe.
const APP_EXE: &str = "speedpull-app.exe";

#[link(name = "kernel32")]
unsafe extern "system" {
    fn SetHandleInformation(handle: *mut std::ffi::c_void, mask: u32, flags: u32) -> i32;
}
const HANDLE_FLAG_INHERIT: u32 = 0x1;

/// Our std handles are the browser's message pipe and arrive inheritable. Spawn passes every inheritable
/// handle on, so without this the app keeps the pipe open and the browser never sees this host exit.
fn stop_std_handle_inheritance() {
    for h in [io::stdin().as_raw_handle(), io::stdout().as_raw_handle(), io::stderr().as_raw_handle()] {
        // SAFETY: a valid (or null) handle owned by this process; failure only leaves it inheritable.
        unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) };
    }
}

/// Starts the app hidden in the tray. It lives next to this exe.
fn launch_app() -> io::Result<()> {
    stop_std_handle_inheritance();
    let dir = std::env::current_exe()?.parent().map(PathBuf::from).unwrap_or_default();
    let exe = Some(dir.join(APP_EXE))
        .filter(|p| p.exists())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("{APP_EXE} not found next to the host")))?;
    // No inherited stdio: our stdin/stdout are the browser's message pipe. The app must not hold them, and
    // its own console output must not hit that pipe after we exit (a broken pipe makes Rust's print panic).
    let start = |flags| {
        Command::new(&exe)
            .arg("--background")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(flags)
            .spawn()
            .map(|_| ())
    };
    // Breakaway is refused when the browser's job doesn't allow it; then start normally.
    start(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| start(DETACHED_PROCESS))
}

fn main() {
    let mut stdin = io::stdin().lock();
    let reply = match read_message(&mut stdin) {
        Ok(msg) => {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
            // Under the extension's 30 s wait (cold start 10 s + link check 8 s fit), so the browser never
            // resumes a download the app has taken.
            rt.block_on(async {
                tokio::time::timeout(std::time::Duration::from_secs(25), forward(&msg, &pipe_name(), &launch_app))
                    .await
                    .unwrap_or_else(|_| json!({ "ok": false, "error": "SpeedPull did not answer in time" }))
            })
        }
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    };
    let _ = write_message(&mut io::stdout().lock(), &reply);
}
