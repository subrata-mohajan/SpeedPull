//! Local HTTP test server: serves deterministic bytes at `GET /file`, with an optional
//! per-connection speed cap and an optional connection limit (HTTP 503 beyond it).

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use axum::body::Body;
use axum::extract::State;
use axum::http::{header, HeaderMap, HeaderValue, Response, StatusCode};
use axum::routing::get;
use axum::Router;
use bytes::Bytes;
use tokio::time::{sleep_until, Duration, Instant};

const CHUNK: u64 = 64 * 1024;

#[derive(Clone, Debug)]
pub struct Config {
    pub size: u64,
    pub per_conn_bps: Option<u64>,
    pub max_conns: Option<usize>,
    pub ranges: bool,
    pub content_length: bool,
    pub etag: String,
    /// Answer 403 to requests without a User-Agent header (some real servers do).
    pub require_user_agent: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            size: 64 << 20,
            per_conn_bps: None,
            max_conns: None,
            ranges: true,
            content_length: true,
            etag: "v1".into(),
            require_user_agent: false,
        }
    }
}

/// The deterministic file content: byte `i` of the file.
pub fn byte_at(i: u64) -> u8 {
    ((i * 31 + 7) % 251) as u8
}

#[derive(Clone)]
struct AppState {
    cfg: Arc<RwLock<Config>>,
    open: Arc<AtomicUsize>,
}

/// Decrements the open-connection count when the response body is dropped.
struct ConnGuard(Arc<AtomicUsize>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn router(cfg: Config) -> Router {
    router_shared(Arc::new(RwLock::new(cfg)))
}

fn router_shared(cfg: Arc<RwLock<Config>>) -> Router {
    let state = AppState { cfg, open: Arc::new(AtomicUsize::new(0)) };
    Router::new().route("/file", get(serve_file)).with_state(state)
}

/// Binds 127.0.0.1 on a free port and serves in the background.
pub async fn spawn(cfg: Config) -> SocketAddr {
    spawn_shared(cfg).await.0
}

/// Like `spawn`, but the returned config can be changed while running; each request reads it fresh.
pub async fn spawn_shared(cfg: Config) -> (SocketAddr, Arc<RwLock<Config>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let shared = Arc::new(RwLock::new(cfg));
    let app = router_shared(shared.clone());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, shared)
}

/// Parses `bytes=a-b` or `bytes=a-` into an inclusive range clamped to `size`.
fn parse_range(h: &HeaderMap, size: u64) -> Option<(u64, u64)> {
    let v = h.get(header::RANGE)?.to_str().ok()?.strip_prefix("bytes=")?;
    let (a, b) = v.split_once('-')?;
    let start: u64 = a.trim().parse().ok()?;
    let end = if b.trim().is_empty() { size - 1 } else { b.trim().parse::<u64>().ok()?.min(size - 1) };
    (start <= end && start < size).then_some((start, end))
}

async fn serve_file(State(st): State<AppState>, headers: HeaderMap) -> Response<Body> {
    let cfg = st.cfg.read().unwrap().clone();
    let open_now = st.open.fetch_add(1, Ordering::SeqCst) + 1;
    let guard = ConnGuard(st.open.clone());
    if cfg.max_conns.is_some_and(|m| open_now > m) {
        let mut r = Response::new(Body::from("too many connections"));
        *r.status_mut() = StatusCode::SERVICE_UNAVAILABLE;
        return r; // guard drops here
    }

    if cfg.require_user_agent && !headers.contains_key(header::USER_AGENT) {
        let mut r = Response::new(Body::from("user agent required"));
        *r.status_mut() = StatusCode::FORBIDDEN;
        return r;
    }

    let range = if cfg.ranges { parse_range(&headers, cfg.size) } else { None };
    let (start, end) = range.unwrap_or((0, cfg.size.saturating_sub(1)));
    let len = if cfg.size == 0 { 0 } else { end - start + 1 };

    let bps = cfg.per_conn_bps;
    let began = Instant::now();
    let stream = futures_util::stream::unfold((start, guard), move |(pos, guard)| async move {
        if pos > end || len == 0 {
            return None;
        }
        let n = CHUNK.min(end + 1 - pos);
        if let Some(bps) = bps {
            let sent_after = pos + n - start;
            sleep_until(began + Duration::from_secs_f64(sent_after as f64 / bps as f64)).await;
        }
        let data: Vec<u8> = (pos..pos + n).map(byte_at).collect();
        Some((Ok::<_, std::io::Error>(Bytes::from(data)), (pos + n, guard)))
    });

    let mut r = Response::new(Body::from_stream(stream));
    let h = r.headers_mut();
    h.insert(header::ETAG, HeaderValue::from_str(&format!("\"{}\"", cfg.etag)).unwrap());
    if cfg.ranges {
        h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }
    if cfg.content_length {
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    }
    if range.is_some() {
        h.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{}", cfg.size)).unwrap(),
        );
        *r.status_mut() = StatusCode::PARTIAL_CONTENT;
    }
    r
}
