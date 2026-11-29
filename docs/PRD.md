# PRD — SpeedPull

Status: draft, 2026-11-29. Name: SpeedPull. Website: speedpull.vercel.app (no custom domain).

## 1. Problem

A 500 Mbps line (~62 MB/s) rarely reaches full speed on real downloads. Reasons:

- Many servers cap speed **per connection**. One browser connection = one slow stream.
- Some servers punish too many connections (HTTP 429/503, resets) — a fixed "32 connections" setting can make it slower, not faster.
- Users cannot see the real bottleneck: line, Wi-Fi, disk, antivirus, or the server.

Existing tools (IDM, NDM, FDM, aria2) split files into fixed segments. None of them tune themselves per server, pull one file from many mirrors at once with hash checks, *and* explain why a download is slow.

## 2. Goal

The fastest **legal** Windows download manager: free, open source, honest benchmarks.

Success looks like:
- Beats NDM/IDM/FDM/aria2 on a public, reproducible benchmark on servers that allow multi-connection.
- Never slower than a well-tuned NDM on any server.
- Trends on GitHub (daily/weekly), gets sponsors and donations.

## 3. Non-goals and anti-goals (hard rules)

The project **never** does any of these. They break service terms, put users' accounts at risk, and would kill sponsor/GitHub trust.

- Bypassing speed caps or quotas of Mega, TeraBox, or any service.
- Rotating IPs, proxies or VPNs to reset quotas.
- Fake accounts, premium unlocking, cookie/session theft.
- DRM removal, or downloading from sites whose terms forbid it (YouTube etc. out of scope for v1).

Users *may* sign in with their **own paid accounts** through official APIs/SDKs (Phase 4).

## 4. Users

- Primary: Windows 10/11 users with fast lines (100 Mbps+) who download big files (games, ISOs, datasets, software, video files).
- Secondary: power users/devs who want a CLI and scripting.

## 5. Features

### v1 (must)
1. **Adaptive connections** — per host, start small, ramp connections up while throughput rises, stop at the plateau, back off on 429/503/resets. Remember the best number per host.
2. **Dynamic segments** — split the slowest remaining segment when a connection finishes (work stealing); no idle connections at the end.
3. **Browser capture** — Chrome/Edge/Brave/Firefox extension hands downloads to the app.
4. **Resume** — survive app restarts, network drops, sleep; refresh expired links where the browser can supply a new one.
5. **Speed Doctor** — after each download, one line: "Limited by: server (per-connection cap 4 MB/s)" / "Wi-Fi link 300 Mbps" / "disk" / "antivirus scan". Uses a local line-speed probe + per-connection stats + disk write test.
6. **Fast disk path** — preallocate file, large aligned writes, one writer thread; no fragmentation.
7. **Integrity** — SHA-256/MD5 verify when a checksum is given.
8. Queue, scheduler, speed limit, categories, dark/light UI, Bengali + English UI.

### v2 (should)
9. **Multi-mirror** — download one file from several URLs at once (Metalink, user-added mirrors), verified by size/hash.
10. **HTTP/2 + HTTP/3 (QUIC)** where the server supports it.
11. CLI (`speedpull get <url>`) sharing the same core.
12. Public benchmark page + `bench` command anyone can run.

### v3 (could)
13. Own-account plugins via official APIs (e.g. MEGA SDK, S3/R2, Google Drive) — download **and** parallel chunked upload where the API allows it.
14. BitTorrent / magnet support.
15. Plugin system for community site handlers (legal sites only, reviewed).

## 6. Acceptance criteria (v1)

- On a test server allowing 16+ connections, reaches ≥ 90% of measured line speed.
- On a server that rate-limits connections, finishes no slower than NDM at 8 connections, with zero failed downloads.
- Kill the app mid-download → restart → resumes, final hash matches.
- Speed Doctor names the right bottleneck in 4 scripted lab cases (server cap, Wi-Fi cap, slow disk, throttled line).
- Installer < 15 MB, idle RAM < 60 MB, signed binary (no SmartScreen "unknown publisher").

## 7. Open questions

- Name decided: SpeedPull. No domain, no trademark registration.
- License decided: GPL-3.0 + section 7 name terms (LICENSING.md).
- Payout path from Bangladesh for Sponsors / Buy Me a Coffee — see GROWTH.md (must verify).
