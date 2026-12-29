#!/usr/bin/env python3
"""Record the memory of a running Taarof over hours or days, and show the curve.

``watch`` follows an app that you already use. It only reads /proc and stops
when the app ends. ``soak`` starts its own app with a private HOME, keeps eight
panes busy, and opens and closes a tab every 30 seconds. ``report`` prints a
recorded file as a table.
"""

from __future__ import annotations

import argparse
import csv
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time

FIELDS = ["utc", "app_seconds", "rss_kib", "anon_kib", "swap_kib", "threads", "fds", "cpu_seconds"]
BUSY = "while :; do head -c 6000 /dev/urandom | base64; sleep 1; done"


def sample(pid: int) -> dict[str, object] | None:
    """Read one point, or None when the process is gone."""
    proc = Path("/proc") / str(pid)
    try:
        status = dict(line.split(":", 1) for line in (proc / "status").read_text().splitlines())
        # The command name can hold spaces, so count fields after its closing bracket.
        stat = (proc / "stat").read_text().rsplit(")", 1)[1].split()
        fds = len(os.listdir(proc / "fd"))
        uptime = float(Path("/proc/uptime").read_text().split()[0])
        kib = {name: int(status[name].split()[0]) for name in ("VmRSS", "RssAnon", "VmSwap")}
    except (OSError, KeyError):
        return None
    tick = os.sysconf("SC_CLK_TCK")
    return {
        "utc": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "app_seconds": round(uptime - int(stat[19]) / tick),
        "rss_kib": kib["VmRSS"],
        "anon_kib": kib["RssAnon"],
        "swap_kib": kib["VmSwap"],
        "threads": int(status["Threads"]),
        "fds": fds,
        "cpu_seconds": round((int(stat[11]) + int(stat[12])) / tick, 2),
    }


def record(pid: int, output: Path, interval: float, hours: float | None, each=None) -> None:
    """Append one line per interval. A stopped recorder can go on with the same file."""
    new = not output.exists()
    end = time.monotonic() + hours * 3600 if hours else None
    with output.open("a", newline="") as handle:
        writer = csv.DictWriter(handle, FIELDS)
        if new:
            writer.writeheader()
        while (row := sample(pid)) and (end is None or time.monotonic() < end):
            writer.writerow(row)
            handle.flush()
            if each:
                each()
            time.sleep(interval)


def report(path: Path, points: int = 24) -> None:
    with path.open() as handle:
        rows = [{key: value if key == "utc" else float(value) for key, value in row.items()}
                for row in csv.DictReader(handle)]
    if len(rows) < 2:
        raise SystemExit("not enough samples")
    step = max(1, (len(rows) - 1) // points)
    chosen = rows[::step]
    if chosen[-1] is not rows[-1]:
        chosen.append(rows[-1])
    print("| App age h | Memory MiB | Anonymous MiB | Swap MiB | Threads | Files | CPU s |")
    print("| ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for row in chosen:
        print(f"| {row['app_seconds'] / 3600:.2f} | {row['rss_kib'] / 1024:.0f} | {row['anon_kib'] / 1024:.0f} "
              f"| {row['swap_kib'] / 1024:.0f} | {row['threads']:.0f} | {row['fds']:.0f} | {row['cpu_seconds']:.0f} |")
    # The first half holds the start-up. Swapped memory still belongs to the app.
    half = rows[len(rows) // 2:]
    hours = (half[-1]["app_seconds"] - half[0]["app_seconds"]) / 3600
    used = [row["anon_kib"] + row["swap_kib"] for row in half]
    if hours > 0:
        print(f"\nGrowth in the second half: {(used[-1] - used[0]) / 1024 / hours:.1f} MiB an hour over {hours:.2f} hours.")


def soak(binary: Path, cli: Path, output: Path, interval: float, hours: float) -> None:
    # A Unix socket path has room for about 107 characters, so keep the names short.
    with tempfile.TemporaryDirectory(prefix="ts-") as temp:
        home, runtime = Path(temp) / "home", Path(temp) / "run"
        (home / ".config/taarof").mkdir(parents=True)
        (home / ".config/taarof/config.toml").write_text("[tasks]\nenabled = false\n")
        runtime.mkdir(mode=0o700)
        env = {key: value for key, value in os.environ.items() if not key.startswith(("TAAROF_", "CODEX_", "XDG_"))}
        name = f"soak-{os.getpid()}"
        env.update(HOME=str(home), XDG_RUNTIME_DIR=str(runtime), TAAROF_SESSION=name)
        app = subprocess.Popen([str(binary)], env=env, cwd=home, start_new_session=True,
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

        def ask(*arguments: str) -> dict:
            done = subprocess.run([str(cli), "--session", name, *arguments], env=env, capture_output=True,
                                  text=True, timeout=30)
            if done.returncode:
                raise RuntimeError(f"taarof {arguments[0]}: {done.stderr.strip() or done.stdout.strip()}")
            return json.loads(done.stdout)

        try:
            for attempt in range(20):
                try:
                    ask("query-state")
                    break
                except RuntimeError:
                    time.sleep(0.5)
            else:
                raise SystemExit("the app did not open its socket; is TMPDIR too long?")
            for number in range(8):
                ask("create-tab", "--name", f"busy {number}", "--command", BUSY)
            last = time.monotonic()
            tabs = 0

            def churn() -> None:
                nonlocal last, tabs
                if time.monotonic() - last >= 30:
                    last = time.monotonic()
                    made = ask("create-tab", "--name", "short", "--command", "seq 1 5000; exec cat")
                    time.sleep(1)
                    ask("close-tab", str(made["tab_id"]))
                    tabs += 1

            record(app.pid, output, interval, hours, churn)
            if app.poll() is not None:
                raise SystemExit(f"the app ended early with code {app.returncode}")
            print(f"{tabs} tabs were opened and closed")
        finally:
            if app.poll() is None:
                os.killpg(app.pid, signal.SIGTERM)
                try:
                    app.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    os.killpg(app.pid, signal.SIGKILL)
                    app.wait()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    watch = commands.add_parser("watch")
    watch.add_argument("--pid", type=int, required=True)
    watch.add_argument("--hours", type=float)
    run = commands.add_parser("soak")
    run.add_argument("--binary", type=Path, required=True)
    run.add_argument("--cli", type=Path, required=True)
    run.add_argument("--hours", type=float, default=5.0)
    for item in (watch, run):
        item.add_argument("--output", type=Path, required=True)
        item.add_argument("--interval", type=float, default=60.0)
    show = commands.add_parser("report")
    show.add_argument("file", type=Path)
    args = parser.parse_args()
    if args.command == "watch":
        record(args.pid, args.output, args.interval, args.hours)
    elif args.command == "soak":
        soak(args.binary.resolve(), args.cli.resolve(), args.output, args.interval, args.hours)
    else:
        report(args.file)


if __name__ == "__main__":
    main()
