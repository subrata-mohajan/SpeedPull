# Growth, trending and income

## How GitHub Trending works

There is no official "repo of the day" award. GitHub Trending (daily/weekly/monthly) ranks repos by **star velocity** — many stars in a short time. So launch has to concentrate stars into 1–3 days.

## Launch plan

1. Before launch: working v1, signed installer, winget package, README with a 20-second GIF and a benchmark chart.
2. Collect early users quietly (friends, Bengali tech groups) for feedback, not stars.
3. Launch day (Tuesday–Thursday, US morning):
   - Hacker News "Show HN"
   - Reddit: r/software, r/windows, r/opensource, r/DataHoarder, r/rust (core write-up)
   - Product Hunt
   - X/LinkedIn post with benchmark chart
   - Bengali Facebook tech groups + YouTube short demo
4. Day 2–7: answer every issue fast, ship a quick fix release (shows an active project).
5. Submit to awesome-lists (awesome-windows, awesome-rust, awesome-selfhosted-adjacent), AlternativeTo (as IDM/NDM alternative).

## What makes people star

- Honest, reproducible benchmark vs IDM/NDM/FDM/aria2.
- Speed Doctor screenshot ("finally tells me why it's slow").
- Free, no ads, open source, tiny installer.

## Income (software stays free) — checked 2026-11-29

| Channel | Works from Bangladesh? | Note |
| --- | --- | --- |
| **SupportKori** (supportkori.com/subratamohajan) | Yes — already in use | Local donors; payout to BD |
| **Open Collective** (Open Source Collective host) | Likely | Host pays out via Wise bank transfer; Wise sending BDT to a BD bank must be confirmed on first payout. Host fee ~10% |
| **Patreon** | Likely | Bank transfer in BDT via Payoneer listed for Bangladesh; 10% platform fee + $0.25 + 1.55% per payout |
| GitHub Sponsors | **No** | Bangladesh not a supported region to receive funds |
| Buy Me a Coffee / Ko-fi / Polar | No | Depend on Stripe/PayPal payouts, not available to BD residents |
| Corporate sponsors | Via Open Collective | Logo in README once stars > ~2k |

Plan: SupportKori for Bangladeshi donors + Open Collective for international donors and companies.
Add both to `.github/FUNDING.yml` (`open_collective:` + `custom:` SupportKori URL) at launch.
