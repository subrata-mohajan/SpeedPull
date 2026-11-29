//! testserver --size 1G --per-conn 5M --max-conns 2 --port 8765 [--no-ranges] [--no-length] [--etag v2]

use testserver::{router, Config};

/// "1G" / "5M" / "64K" / "1000" -> bytes.
fn parse_size(s: &str) -> u64 {
    let (num, mult) = match s.chars().last() {
        Some('G' | 'g') => (&s[..s.len() - 1], 1u64 << 30),
        Some('M' | 'm') => (&s[..s.len() - 1], 1 << 20),
        Some('K' | 'k') => (&s[..s.len() - 1], 1 << 10),
        _ => (s, 1),
    };
    (num.parse::<f64>().expect("bad size") * mult as f64) as u64
}

#[tokio::main]
async fn main() {
    let mut cfg = Config::default();
    let mut port = 8765u16;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = || args.next().expect("missing value");
        match a.as_str() {
            "--size" => cfg.size = parse_size(&val()),
            "--per-conn" => cfg.per_conn_bps = Some(parse_size(&val())),
            "--max-conns" => cfg.max_conns = Some(val().parse().expect("bad number")),
            "--port" => port = val().parse().expect("bad port"),
            "--etag" => cfg.etag = val(),
            "--no-ranges" => cfg.ranges = false,
            "--no-length" => cfg.content_length = false,
            other => panic!("unknown argument: {other}"),
        }
    }
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
    println!("testserver on http://127.0.0.1:{port}/file  {cfg:?}");
    axum::serve(listener, router(cfg)).await.unwrap();
}
