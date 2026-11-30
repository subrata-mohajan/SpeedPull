//! speedpull-host.exe — started by the browser for each native message.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use serde_json::json;
use speedpull_host::{forward, pipe_name, read_message, write_message};

const DETACHED_PROCESS: u32 = 0x0000_0008;
/// Firefox runs the host in a job object that kills its children; the app must leave that job.
const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// Starts the app hidden in the tray. It lives next to this exe (installed: SpeedPull.exe; dev: speedpull-app.exe).
fn launch_app() -> io::Result<()> {
    let dir = std::env::current_exe()?.parent().map(PathBuf::from).unwrap_or_default();
    let exe = ["SpeedPull.exe", "speedpull-app.exe"]
        .iter()
        .map(|n| dir.join(n))
        .find(|p| p.exists())
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "SpeedPull.exe not found next to the host"))?;
    let start = |flags| Command::new(&exe).arg("--background").creation_flags(flags).spawn().map(|_| ());
    // Breakaway is refused when the browser's job doesn't allow it; then start normally.
    start(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB).or_else(|_| start(DETACHED_PROCESS))
}

fn main() {
    let mut stdin = io::stdin().lock();
    let reply = match read_message(&mut stdin) {
        Ok(msg) => {
            let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
            rt.block_on(forward(&msg, &pipe_name(), &launch_app))
        }
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    };
    let _ = write_message(&mut io::stdout().lock(), &reply);
}
