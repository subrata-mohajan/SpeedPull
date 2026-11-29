"""Phase 0 benchmark: measure real download speed of existing tools on public test files.

Speed = bytes the tool itself reports as downloaded / test duration.
(The Windows adapter counter was tried first and read 1.3-2x too high, so it is not used.)

Usage:
    python -I bench/run_bench.py                       # all tools, 30 s per test
    python -I bench/run_bench.py --seconds 20 --tools aria2c-4 aria2c-16
Results are appended to bench/results/results.csv.
"""

import argparse
import csv
import datetime as dt
import re
import shutil
import subprocess
import tempfile
import time
from pathlib import Path

SERVERS = {
    "vultr-singapore": "https://sgp-ping.vultr.com/vultr.com.1000MB.bin",
    "vultr-london": "https://lon-gb-ping.vultr.com/vultr.com.1000MB.bin",
    "ovh-france": "https://proof.ovh.net/files/1Gb.dat",
    "thinkbroadband-uk": "http://ipv4.download.thinkbroadband.com/1GB.zip",
    # local lab: target/release/testserver.exe --size 1G --per-conn 5M --port 8765
    "local-lab": "http://127.0.0.1:8765/file",
}

SPEEDPULL_EXE = Path(__file__).resolve().parent.parent / "target" / "release" / "speedpull.exe"

UNITS = {"B": 1, "KiB": 1024, "MiB": 1024**2, "GiB": 1024**3}
# aria2 progress readout, e.g. "[#b63bad 8.5MiB/0.9GiB(0%) CN:1 DL:1.2MiB"
ARIA2_READOUT = re.compile(rb"\[#\w+ ([\d.]+)(B|KiB|MiB|GiB)/")
# speedpull progress line, e.g. "47.0 MB/s  9 conn  28%  303.6 MB" (decimal units)
SPEEDPULL_LINE = re.compile(rb"(\d+) conn.*?([\d.]+) (MB|GB)\s*$", re.M)


def run_curl(url: str, seconds: int, _out: Path) -> tuple[int, str]:
    """Single connection, like a browser."""
    r = subprocess.run(
        ["curl", "-s", "-L", "-m", str(seconds), "-o", "NUL",
         "-w", "%{size_download} %{http_code}", url],
        capture_output=True, text=True,
    )
    size, code = r.stdout.split()
    return int(size), f"http {code}"


def run_aria2(url: str, seconds: int, out: Path, conns: int) -> tuple[int, str]:
    proc = subprocess.Popen(
        ["aria2c", f"-x{conns}", f"-s{conns}", "-k1M", "--file-allocation=none",
         "--allow-overwrite=true", "--summary-interval=0", "--console-log-level=error",
         "-d", str(out), "-o", "f.bin", url],
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
    )
    time.sleep(seconds)
    proc.kill()
    output = proc.stdout.read()
    readouts = ARIA2_READOUT.findall(output)
    done = int(float(readouts[-1][0]) * UNITS[readouts[-1][1].decode()]) if readouts else 0
    note = "server 503 (rejects many connections)" if b"status=503" in output else ""
    return done, note


def run_speedpull(url: str, seconds: int, out: Path) -> tuple[int, str]:
    proc = subprocess.Popen([str(SPEEDPULL_EXE), "get", url, "-o", str(out / "f.bin")],
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    try:
        output, _ = proc.communicate(timeout=seconds)
    except subprocess.TimeoutExpired:
        proc.kill()
        output, _ = proc.communicate()
    lines = SPEEDPULL_LINE.findall(output)
    if not lines:
        return 0, output.decode(errors="replace").strip().splitlines()[-1][:80]
    conns, amount, unit = lines[-1]
    done = int(float(amount) * (1e9 if unit == b"GB" else 1e6))
    return done, f"{int(conns)} conn at end"


TOOLS = {
    "speedpull": run_speedpull,
    "curl": run_curl,
    "aria2c-4": lambda u, s, o: run_aria2(u, s, o, 4),
    "aria2c-16": lambda u, s, o: run_aria2(u, s, o, 16),
}


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--seconds", type=int, default=30)
    ap.add_argument("--tools", nargs="+", default=list(TOOLS))
    ap.add_argument("--servers", nargs="+", default=list(SERVERS))
    args = ap.parse_args()

    results = Path(__file__).parent / "results" / "results.csv"
    results.parent.mkdir(exist_ok=True)
    new_file = not results.exists()
    with results.open("a", newline="") as f:
        w = csv.writer(f)
        if new_file:
            w.writerow(["time", "server", "tool", "seconds", "MB_downloaded", "avg_MBps", "avg_Mbps", "note"])
        for server in args.servers:
            for tool in args.tools:
                out = Path(tempfile.mkdtemp(prefix="speedpull-bench-"))
                try:
                    done, note = TOOLS[tool](SERVERS[server], args.seconds, out)
                finally:
                    shutil.rmtree(out, ignore_errors=True)
                mbps = done / 1e6 / args.seconds
                w.writerow([dt.datetime.now().isoformat(timespec="seconds"), server, tool, args.seconds,
                            f"{done / 1e6:.0f}", f"{mbps:.1f}", f"{mbps * 8:.0f}", note])
                f.flush()
                print(f"{server:18} {tool:9} {mbps:6.1f} MB/s ({mbps * 8:4.0f} Mbps) {note}")
                time.sleep(3)  # let the line go idle between tests


if __name__ == "__main__":
    main()
