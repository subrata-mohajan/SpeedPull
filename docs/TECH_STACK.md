# Tech stack

| Part | Choice | Why |
| --- | --- | --- |
| Download core | **Rust** + `tokio` + `reqwest`/`hyper` (rustls, HTTP/2) | Native speed, no GC pauses, small memory; same core for app + CLI |
| HTTP/3 | `quinn` / `h3` (reqwest `http3` feature, still unstable) | QUIC where servers support it (v2) |
| Desktop app | **Tauri 2** | ~10 MB installer vs ~100 MB Electron; Rust backend shares the core directly |
| UI | React + TypeScript + Tailwind + shadcn/ui, built with **pnpm** | Owner's usual stack |
| Storage | SQLite (`rusqlite`) | Queue, history, per-host tuning memory, resume state |
| Browser capture | Manifest V3 extension (Chrome/Edge/Brave, Firefox) + **native messaging** host | Official, store-approved way to hand downloads to a desktop app |
| Installer | Tauri NSIS/MSI bundler; also publish to **winget** and Scoop | Easy install = more users |
| Code signing | **SignPath Foundation** (free for OSS) — verify eligibility | Removes SmartScreen warning |
| Auto-update | Tauri updater, signed, from GitHub Releases | |
| CI | GitHub Actions: build, test, bench, release on tag | |

Rejected:
- Electron — big installer and RAM; this app's selling point is lean speed.
- Wrapping aria2 — fast to start, but caps how far adaptive tuning and Speed Doctor can go, and the result would be "another aria2 GUI".
- C++ — fast, but slower to build safely; Rust gives the same speed with fewer crash bugs.
