//! Local HTTP test server: serves deterministic bytes at `GET /file`, with an optional
//! per-connection speed cap, a connection limit (HTTP 503 beyond it), and fault modes for tests.

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use axum::body::Body;
use axum::extract::{ConnectInfo, State};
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
    /// Also changes the content (see `byte_at_etag`), so a mixed file is detectable.
    pub etag: String,
    /// Answer 403 to requests without a User-Agent header (some real servers do).
    pub require_user_agent: bool,
    /// The first response longer than one byte sends one chunk, then goes silent forever.
    pub stall_once: bool,
    /// Every request after the first (the probe) gets this status instead of data.
    pub status_after_first: Option<u16>,
    /// Ranges starting after byte 0 are answered one byte late (honest Content-Range, wrong start).
    pub shift_ranges: bool,
    pub content_disposition: Option<String>,
    /// After this many bytes were sent to that client IP, its streams break and its new requests get 500
    /// (a network that dies mid-download).
    pub dead_peer_after: Option<(IpAddr, u64)>,
    /// Answer 403 unless the request's Cookie header contains this text (a login-only file).
    pub require_cookie: Option<String>,
    /// Answer every request with a 302 to this URL.
    pub redirect_to: Option<String>,
}

/// Headers a request arrived with (to check what the client sent).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    pub cookie: Option<String>,
    pub referer: Option<String>,
    pub user_agent: Option<String>,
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
            stall_once: false,
            status_after_first: None,
            shift_ranges: false,
            content_disposition: None,
            dead_peer_after: None,
            require_cookie: None,
            redirect_to: None,
        }
    }
}

/// Byte `i` of the file for ETag `etag`; "v1" gives `byte_at`.
pub fn byte_at_etag(i: u64, etag: &str) -> u8 {
    let salt: u64 = etag.bytes().map(u64::from).sum::<u64>() + 251 * 4 - u64::from(b'v') - u64::from(b'1');
    ((i * 31 + 7 + salt) % 251) as u8
}

/// The default file content (ETag "v1").
pub fn byte_at(i: u64) -> u8 {
    ((i * 31 + 7) % 251) as u8
}

#[derive(Clone)]
struct AppState {
    cfg: Arc<RwLock<Config>>,
    open: Arc<AtomicUsize>,
    requests: Arc<AtomicUsize>,
    stalled: Arc<AtomicBool>,
    peers: Arc<Mutex<HashSet<IpAddr>>>,
    sent_to_dead: Arc<std::sync::atomic::AtomicU64>,
    seen: Arc<Mutex<Vec<Seen>>>,
}

/// Decrements the open-connection count when the response body is dropped.
struct ConnGuard(Arc<AtomicUsize>);

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn router(cfg: Config) -> Router {
    router_shared(Arc::new(RwLock::new(cfg)), Arc::default(), Arc::default())
}

fn router_shared(cfg: Arc<RwLock<Config>>, peers: Arc<Mutex<HashSet<IpAddr>>>, seen: Arc<Mutex<Vec<Seen>>>) -> Router {
    let state = AppState {
        cfg,
        open: Arc::default(),
        requests: Arc::default(),
        stalled: Arc::default(),
        peers,
        sent_to_dead: Arc::default(),
        seen,
    };
    Router::new().route("/file", get(serve_file)).with_state(state)
}

/// Serves until the process ends; the handler needs the peer address.
pub async fn serve(listener: tokio::net::TcpListener, app: Router) {
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await.unwrap()
}

/// Binds 127.0.0.1 on a free port and serves in the background.
pub async fn spawn(cfg: Config) -> SocketAddr {
    spawn_shared(cfg).await.0
}

/// Like `spawn`, but the returned config can be changed while running; each request reads it fresh.
pub async fn spawn_shared(cfg: Config) -> (SocketAddr, Arc<RwLock<Config>>) {
    let (addr, shared, _, _) = spawn_full(cfg).await;
    (addr, shared)
}

/// Like `spawn`, plus the set of client IPs that connected (to check multi-network downloads).
pub async fn spawn_recording(cfg: Config) -> (SocketAddr, Arc<Mutex<HashSet<IpAddr>>>) {
    let (addr, _, peers, _) = spawn_full(cfg).await;
    (addr, peers)
}

/// Like `spawn`, plus the headers of every request (cookie, referer, user agent).
pub async fn spawn_spy(cfg: Config) -> (SocketAddr, Arc<Mutex<Vec<Seen>>>) {
    let (addr, _, _, seen) = spawn_full(cfg).await;
    (addr, seen)
}

#[allow(clippy::type_complexity)]
async fn spawn_full(
    cfg: Config,
) -> (SocketAddr, Arc<RwLock<Config>>, Arc<Mutex<HashSet<IpAddr>>>, Arc<Mutex<Vec<Seen>>>) {
    // 0.0.0.0 so clients bound to 127.0.0.2 etc. can reach it; tests still use 127.0.0.1 in the URL.
    let listener = tokio::net::TcpListener::bind("0.0.0.0:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let shared = Arc::new(RwLock::new(cfg));
    let peers: Arc<Mutex<HashSet<IpAddr>>> = Arc::default();
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let app = router_shared(shared.clone(), peers.clone(), seen.clone());
    tokio::spawn(serve(listener, app));
    (SocketAddr::from(([127, 0, 0, 1], port)), shared, peers, seen)
}

/// Parses `bytes=a-b` or `bytes=a-` into an inclusive range clamped to `size`.
fn parse_range(h: &HeaderMap, size: u64) -> Option<(u64, u64)> {
    let v = h.get(header::RANGE)?.to_str().ok()?.strip_prefix("bytes=")?;
    let (a, b) = v.split_once('-')?;
    let start: u64 = a.trim().parse().ok()?;
    let end = if b.trim().is_empty() { size - 1 } else { b.trim().parse::<u64>().ok()?.min(size - 1) };
    (start <= end && start < size).then_some((start, end))
}

fn status(code: StatusCode, msg: &'static str) -> Response<Body> {
    let mut r = Response::new(Body::from(msg));
    *r.status_mut() = code;
    r
}

async fn serve_file(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response<Body> {
    st.peers.lock().unwrap().insert(peer.ip());
    let cfg = st.cfg.read().unwrap().clone();
    let nth = st.requests.fetch_add(1, Ordering::SeqCst);
    let open_now = st.open.fetch_add(1, Ordering::SeqCst) + 1;
    let guard = ConnGuard(st.open.clone());
    if cfg.max_conns.is_some_and(|m| open_now > m) {
        return status(StatusCode::SERVICE_UNAVAILABLE, "too many connections"); // guard drops here
    }
    if let Some(code) = cfg.status_after_first.filter(|_| nth > 0) {
        return status(StatusCode::from_u16(code).unwrap(), "fault mode");
    }
    let text = |n: header::HeaderName| headers.get(n).map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
    st.seen.lock().unwrap().push(Seen {
        cookie: text(header::COOKIE),
        referer: text(header::REFERER),
        user_agent: text(header::USER_AGENT),
    });
    if let Some(to) = &cfg.redirect_to {
        let mut r = status(StatusCode::FOUND, "moved");
        r.headers_mut().insert(header::LOCATION, HeaderValue::from_str(to).unwrap());
        return r;
    }
    if let Some(need) = &cfg.require_cookie {
        if !text(header::COOKIE).is_some_and(|c| c.contains(need.as_str())) {
            return status(StatusCode::FORBIDDEN, "login required");
        }
    }
    let dead = cfg.dead_peer_after.filter(|(ip, _)| *ip == peer.ip());
    if let Some((_, limit)) = dead {
        if st.sent_to_dead.load(Ordering::SeqCst) >= limit {
            return status(StatusCode::INTERNAL_SERVER_ERROR, "network gone");
        }
    }
    if cfg.require_user_agent && !headers.contains_key(header::USER_AGENT) {
        return status(StatusCode::FORBIDDEN, "user agent required");
    }

    let etag_q = format!("\"{}\"", cfg.etag);
    // If-Range: serve the range only if the client's validator is still current.
    let if_range_ok = headers.get(header::IF_RANGE).is_none_or(|v| v.as_bytes() == etag_q.as_bytes());
    let mut range = if cfg.ranges && if_range_ok { parse_range(&headers, cfg.size) } else { None };
    if cfg.shift_ranges {
        range = range.map(|(s, e)| if s > 0 && s < e { (s + 1, e) } else { (s, e) });
    }
    let (start, end) = range.unwrap_or((0, cfg.size.saturating_sub(1)));
    let len = if cfg.size == 0 { 0 } else { end - start + 1 };
    let stall = cfg.stall_once && len > 1 && !st.stalled.swap(true, Ordering::SeqCst);

    let bps = cfg.per_conn_bps;
    let etag = cfg.etag.clone();
    let dead_limit = dead.map(|(_, l)| l);
    let sent_to_dead = st.sent_to_dead.clone();
    let began = Instant::now();
    let stream = futures_util::stream::unfold((start, guard), move |(pos, guard)| {
        let etag = etag.clone();
        let sent_to_dead = sent_to_dead.clone();
        async move {
            if pos > end || len == 0 {
                return None;
            }
            if let Some(limit) = dead_limit {
                if sent_to_dead.fetch_add(CHUNK, Ordering::SeqCst) >= limit {
                    return Some((Err(std::io::Error::other("network gone")), (end + 1, guard)));
                }
            }
            if stall && pos > start {
                std::future::pending::<()>().await; // silent, connection stays open
            }
            let n = CHUNK.min(end + 1 - pos);
            if let Some(bps) = bps {
                let sent_after = pos + n - start;
                sleep_until(began + Duration::from_secs_f64(sent_after as f64 / bps as f64)).await;
            }
            let data: Vec<u8> = (pos..pos + n).map(|i| byte_at_etag(i, &etag)).collect();
            Some((Ok::<_, std::io::Error>(Bytes::from(data)), (pos + n, guard)))
        }
    });

    let mut r = Response::new(Body::from_stream(stream));
    let h = r.headers_mut();
    h.insert(header::ETAG, HeaderValue::from_str(&etag_q).unwrap());
    if let Some(cd) = &cfg.content_disposition {
        h.insert(header::CONTENT_DISPOSITION, HeaderValue::from_bytes(cd.as_bytes()).unwrap());
        // raw UTF-8 allowed
    }
    if cfg.ranges {
        h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    }
    if cfg.content_length {
        h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    }
    if range.is_some() {
        h.insert(header::CONTENT_RANGE, HeaderValue::from_str(&format!("bytes {start}-{end}/{}", cfg.size)).unwrap());
        *r.status_mut() = StatusCode::PARTIAL_CONTENT;
    }
    r
}
