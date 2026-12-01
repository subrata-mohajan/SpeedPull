//! Native messaging host: the browser starts `speedpull-host.exe` per message (JSON on stdin/stdout,
//! 4-byte little-endian length prefix). It relays the message to the running app over a named pipe
//! (same framing) and returns the app's reply. The pipe server half lives here too, so both ends share it.

use std::future::Future;
use std::io::{self, Read, Write};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

mod security;

/// Chrome's limit for host → extension messages; we use it both ways.
pub const MAX_MESSAGE: usize = 1 << 20;
/// How long a cold-started app gets to open its pipe.
const START_WAIT: Duration = Duration::from_secs(10);
const RETRY: Duration = Duration::from_millis(250);
/// How long the app waits for a connected client to send its request.
const READ_WAIT: Duration = Duration::from_secs(5);
/// Windows: ERROR_PIPE_BUSY.
const PIPE_BUSY: i32 = 231;

#[derive(Debug)]
pub enum HostError {
    Io(io::Error),
    TooLarge(usize),
    BadJson(String),
}

impl From<io::Error> for HostError {
    fn from(e: io::Error) -> Self {
        HostError::Io(e)
    }
}

impl std::fmt::Display for HostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HostError::Io(e) => write!(f, "{e}"),
            HostError::TooLarge(n) => write!(f, "message too large ({n} bytes)"),
            HostError::BadJson(e) => write!(f, "bad JSON: {e}"),
        }
    }
}

fn decode(len: usize, body: &[u8]) -> Result<Value, HostError> {
    if len > MAX_MESSAGE {
        return Err(HostError::TooLarge(len));
    }
    serde_json::from_slice(body).map_err(|e| HostError::BadJson(e.to_string()))
}

fn encode(v: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(v).expect("Value always serialises");
    let mut out = (body.len() as u32).to_le_bytes().to_vec();
    out.extend(body);
    out
}

/// One framed message from a blocking reader (stdin).
pub fn read_message(r: &mut impl Read) -> Result<Value, HostError> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err(HostError::TooLarge(len));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    decode(len, &body)
}

/// One framed message to a blocking writer (stdout).
pub fn write_message(w: &mut impl Write, v: &Value) -> io::Result<()> {
    w.write_all(&encode(v))?;
    w.flush()
}

pub async fn read_frame(r: &mut (impl AsyncRead + Unpin)) -> Result<Value, HostError> {
    let len = r.read_u32_le().await? as usize;
    if len > MAX_MESSAGE {
        return Err(HostError::TooLarge(len));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).await?;
    decode(len, &body)
}

pub async fn write_frame(w: &mut (impl AsyncWrite + Unpin), v: &Value) -> io::Result<()> {
    w.write_all(&encode(v)).await?;
    w.flush().await
}

/// `\\.\pipe\speedpull-<user SID>`: one pipe per Windows user (a SID, unlike a user name, never repeats
/// across domains). The real protection is in `security`: owner-only ACL and the server's user check.
pub fn pipe_name() -> String {
    let user = security::current_user_sid().unwrap_or_else(|_| {
        std::env::var("USERNAME")
            .unwrap_or_default()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
            .collect()
    });
    format!(r"\\.\pipe\speedpull-{user}")
}

fn err(msg: &str) -> Value {
    json!({ "ok": false, "error": msg })
}

async fn ask(pipe: &str, msg: &Value) -> Result<Value, HostError> {
    let mut client = ClientOptions::new().open(pipe)?;
    // Another user may have created this pipe name first: never hand them the request (it holds cookies).
    if !security::server_is_same_user(&client)? {
        return Err(
            io::Error::new(io::ErrorKind::PermissionDenied, "the SpeedPull pipe belongs to another user").into()
        );
    }
    write_frame(&mut client, msg).await?;
    read_frame(&mut client).await
}

async fn ask_until(pipe: &str, msg: &Value, deadline: tokio::time::Instant) -> Result<Value, HostError> {
    loop {
        match ask(pipe, msg).await {
            Err(HostError::Io(e))
                if tokio::time::Instant::now() < deadline
                    && (e.kind() == io::ErrorKind::NotFound || e.raw_os_error() == Some(PIPE_BUSY)) =>
            {
                tokio::time::sleep(RETRY).await;
            }
            other => return other,
        }
    }
}

/// Sends `msg` to the app and returns its reply. `ping` never starts the app; `add` does (once) and waits
/// up to 10 s for it.
pub async fn forward(msg: &Value, pipe: &str, launch: &dyn Fn() -> io::Result<()>) -> Value {
    match ask(pipe, msg).await {
        Ok(v) => v,
        Err(HostError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {
            if msg["type"] != "add" {
                return err("not running");
            }
            if let Err(e) = launch() {
                return err(&format!("could not start SpeedPull: {e}"));
            }
            match ask_until(pipe, msg, tokio::time::Instant::now() + START_WAIT).await {
                Ok(v) => v,
                Err(e) => err(&format!("SpeedPull did not answer: {e}")),
            }
        }
        Err(HostError::Io(e)) if e.raw_os_error() == Some(PIPE_BUSY) => {
            match ask_until(pipe, msg, tokio::time::Instant::now() + START_WAIT).await {
                Ok(v) => v,
                Err(e) => err(&e.to_string()),
            }
        }
        Err(e) => err(&e.to_string()),
    }
}

pub type Handler = Arc<dyn Fn(Value) -> Pin<Box<dyn Future<Output = Value> + Send>> + Send + Sync>;

/// App side: answers framed requests on `name` forever, one task per client.
pub async fn serve(name: String, handler: Handler) -> io::Result<()> {
    let sa = security::OwnerOnly::new(&security::current_user_sid()?)?;
    let create = |first: bool| {
        // SAFETY: `sa` outlives every instance created here (it lives as long as this future).
        unsafe {
            ServerOptions::new()
                .first_pipe_instance(first)
                .reject_remote_clients(true)
                .create_with_security_attributes_raw(&name, sa.as_ptr())
        }
    };
    let mut server = create(true)?;
    loop {
        let connected = server.connect().await;
        let mut client = server;
        // Next instance first, so a new client never finds the pipe missing. One bad client must not end
        // the server: keep trying.
        server = loop {
            match create(false) {
                Ok(s) => break s,
                Err(e) => {
                    eprintln!("speedpull pipe: {e}");
                    tokio::time::sleep(RETRY).await;
                }
            }
        };
        if connected.is_err() {
            continue; // the client left before we picked it up
        }
        let h = handler.clone();
        tokio::spawn(async move {
            // A client that never sends must not hold its task forever.
            let reply = match tokio::time::timeout(READ_WAIT, read_frame(&mut client)).await {
                Ok(Ok(v)) => h(v).await,
                Ok(Err(e)) => err(&e.to_string()),
                Err(_) => return,
            };
            let _ = write_frame(&mut client, &reply).await;
        });
    }
}
