# Benchmark results

## Run 1 — 2026-11-29, owner's PC (Chattogram, wired Ethernet, ISP line ~500 Mbps = ~62 MB/s)

20 s per test. Speed = bytes the tool reports / 20 s. Raw data: `results/results.csv`.

| Server | curl (1 conn) | aria2c 4 conn | aria2c 16 conn |
| --- | --- | --- | --- |
| ThinkBroadband UK | 22.3 MB/s | 26.4 MB/s | **39.5 MB/s** (63% of line) |
| Vultr London | 22.2 MB/s | 0 — HTTP 503 | 0 — HTTP 503 |
| Vultr Singapore | 1.5 MB/s | 0 — HTTP 503 | 0 — HTTP 503 |
| OVH France | 0 — blocked | 0 | 0 |

## What this shows

1. **Multi-connection helps when the server allows it** (ThinkBroadband: 22 → 39.5 MB/s). Still only 63% of the line — room to win.
2. **Some servers punish multi-connection.** Vultr answers HTTP 503 to aria2's extra connections, and aria2 gets *nothing* (worse than 1 connection). A fixed connection count fails here. This is the core case for SpeedPull's adaptive tuner: detect 503/429, fall back, still beat 1 connection.
3. **Servers rate-limit repeated tests from one IP.** OVH went from working to blocked, Vultr Singapore dropped to 1.5 MB/s after earlier runs today. Benchmarks must use a local test server (`bench/` lab, Phase 1) for repeatable numbers, plus a few real servers run rarely.

## Method notes

- Adapter byte counter (`Get-NetAdapterStatistics`) was tried first and read 1.3–2x higher than the bytes curl actually received, so it is not used.
- NDM not measured yet: it is a GUI app; killing it after each test would close the owner's NDM. Needs a separate manual run.
- IDM, FDM not installed.
