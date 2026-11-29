# Roadmap

Rough sizes assume one developer with AI help. Each phase ends with a usable build.

## Phase 0 — Decide (1 week)
- [x] Name: SpeedPull (site on speedpull.vercel.app, no domain)
- [x] License: GPL-3.0 + section 7 name terms (LICENSING.md); LICENSE + NOTICE in repo
- [x] Payout route: SupportKori (BD) + Open Collective (international); GitHub Sponsors not available in BD (GROWTH.md)
- [x] Benchmark run 1: curl, aria2, NDM, FDM (bench/RESULTS.md). Bar to beat: 37.5-39.5 MB/s on ThinkBroadband; all tools fail on Vultr 503. IDM not tested.
- [x] GitHub repo: github.com/subrata-mohajan/SpeedPull (main + develop), **private** until the go-public gate below passes

## Phase 1 — Core engine + CLI (3–4 weeks)
- [x] Rust workspace, `crates/core`, `crates/cli`
- [x] Probe (range support, size, ETag), segmented download, single writer, preallocation
- [x] Resume state in SQLite
- [x] Dynamic segment splitting
- [x] Adaptive connection tuner + per-host memory
- [x] Local test server with configurable per-connection cap / 429 behaviour (`bench/`)
- [x] Tests: resume, hash match, rate-limited server
- **Exit:** CLI beats or ties aria2 on the benchmark — local lab: tie on first contact, 1.8x faster with host memory; real server: on par (bench/RESULTS.md Run 2)

## Phase 2 — Desktop app + extension (3–4 weeks)
- [ ] Tauri 2 app, queue UI, progress, settings, tray
- [ ] MV3 extension + native messaging host; Chrome/Edge/Brave/Firefox
- [ ] Scheduler, speed limit, categories, Bengali + English
- [ ] Installer, auto-update, code signing
- **Exit:** daily-driver replacement for NDM on the owner's PC

## Phase 3 — Speed Doctor + launch (2–3 weeks)
- [ ] Line probe, Wi-Fi link rate, disk and per-connection analysis
- [ ] Public benchmark page + `bench` command
- [ ] README, GIF, docs site, winget + Scoop manifests
- [ ] Launch (GROWTH.md)
- **Exit:** v1.0.0 tag on main

## Phase 4 — v2 (after launch, by user demand)
- [ ] Multi-mirror + Metalink
- [ ] HTTP/3
- [ ] Own-account plugins via official APIs (download + parallel chunked upload)
- [ ] BitTorrent/magnet

## Go-public gate (repo stays PRIVATE until every box is checked — then remind the owner)
- [ ] v1.0 features done and working daily on the owner's PC (Phase 1-3 exit criteria met)
- [ ] Beats or ties NDM and aria2 on the benchmark, results published in the README
- [ ] Signed installer + winget manifest ready
- [ ] README with GIF, benchmark chart, FUNDING.yml (SupportKori + Open Collective)
- [ ] Secret scan of full history clean (`gitleaks git`)
- [ ] Owner says "public koro" — only then switch visibility and launch (GROWTH.md)
