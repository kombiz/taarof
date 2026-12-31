#!/usr/bin/env python3
"""Real-GTK check for issue 35: a large Codex history must not look like a failure.

Run it at a desktop, or hidden with
``env -u WAYLAND_DISPLAY dbus-run-session -- xvfb-run -a``. The app gets a
private HOME and session name, an inert process named ``codex`` and synthetic
rollout files. It never reads your own history or your saved tabs.

Case ``later``: the second record is 2 MiB. Codex must stay healthy, and the
autosave must link the pane to that session without a warning.
Case ``first``: the first record is 2 MiB. Codex cannot read that file, so the
warning must appear. This proves that the check can see a failure.

Both cases run at the same time. The app saves once a minute, so allow 75 seconds.
"""

from __future__ import annotations

import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time

WARNING = "could not discover codex history"
OVERSIZED = "x" * (2 * 1024 * 1024)


def eventually(check, label: str, timeout: float = 15.0):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        try:
            if result := check():
                return result
        except subprocess.CalledProcessError as error:
            last = error.stderr.strip() or error.stdout[:500]
        except (OSError, subprocess.TimeoutExpired, json.JSONDecodeError) as error:
            last = error
        time.sleep(0.5)
    raise AssertionError(f"timed out waiting for {label}: {last}")


def write_rollout(home: Path, project: Path, case: str) -> None:
    folder = home / ".codex/sessions/2026/01/01"
    folder.mkdir(parents=True)
    now = datetime.now(timezone.utc).isoformat().replace("+00:00", "Z")
    meta = {"id": "synthetic-oversized", "cwd": str(project), "timestamp": now}
    if case == "first":
        meta["instructions"] = OVERSIZED
    records = [
        {"type": "session_meta", "timestamp": now, "payload": meta},
        {"type": "event_msg", "timestamp": now, "payload": {"type": "item_completed", "text": OVERSIZED}},
    ]
    (folder / "rollout-synthetic-oversized.jsonl").write_text("".join(json.dumps(r) + "\n" for r in records))


def run_case(binary: Path, cli: Path, case: str) -> dict:
    with tempfile.TemporaryDirectory(prefix="t35-") as temp:
        root = Path(temp)
        home, runtime, project = root / "home", root / "run", root / "project"
        for path in (home / ".config/taarof", home / ".config/ghostty", runtime, project):
            path.mkdir(parents=True)
        runtime.chmod(0o700)
        (home / ".config/taarof/config.toml").write_text("[tasks]\nenabled = false\n")
        (home / ".config/ghostty/config").write_text("command = /bin/bash --noprofile --norc\n")
        fake_codex = root / "codex"
        # OSC 7 tells Taarof the folder, as an interactive shell would.
        fake_codex.write_text("#!/bin/sh\nprintf '\\033]7;file://%s%s\\033\\\\' \"$(uname -n)\" \"$PWD\"\n"
                              "while :; do sleep 60; done\n")
        fake_codex.chmod(0o755)
        write_rollout(home, project, case)

        name = f"issue35-{case}-{os.getpid()}"
        env = {key: value for key, value in os.environ.items()
               if not key.startswith(("TAAROF_", "CODEX_", "XDG_DATA", "XDG_STATE", "XDG_CONFIG", "XDG_CACHE"))}
        # A Wayland desktop keeps its socket in the real runtime directory.
        if env.get("WAYLAND_DISPLAY") and not env["WAYLAND_DISPLAY"].startswith("/"):
            env["WAYLAND_DISPLAY"] = str(Path(os.environ["XDG_RUNTIME_DIR"]) / env["WAYLAND_DISPLAY"])
        env.update(HOME=str(home), XDG_RUNTIME_DIR=str(runtime), TAAROF_SESSION=name)
        log = root / "stderr"
        with log.open("wb") as stderr:
            app = subprocess.Popen([str(binary)], env=env, cwd=project, stdout=subprocess.DEVNULL, stderr=stderr,
                                   start_new_session=True)

        def ask(*arguments: str) -> dict:
            done = subprocess.run([str(cli), "--session", name, *arguments], env=env, capture_output=True,
                                  text=True, timeout=30, check=True)
            return json.loads(done.stdout)

        def saved() -> str:
            return "".join(path.read_text() for path in (home / ".local/share/taarof").glob("session-*.json"))

        try:
            eventually(lambda: ask("query-state"), "the app socket")
            ask("create-tab", "--name", "issue 35", "--cwd", str(project), "--command", str(fake_codex))
            if case == "later":
                eventually(lambda: "synthetic-oversized" in saved(), "the linked session in the autosave", 75)
            else:
                eventually(lambda: WARNING in log.read_text(errors="replace"), "the expected warning", 75)
                eventually(lambda: str(project) in saved(), "the saved session file")
            codex = eventually(lambda: next(p for p in ask("agent", "sessions")["data"]["providers"]
                                            if p["name"] == "codex"), "the provider list")
            assert codex["ok"] == (case == "later"), f"codex provider: {codex}"
            warned = WARNING in log.read_text(errors="replace")
        except AssertionError as error:
            print(f"case {case}: {error} (app exit code: {app.poll()})")
            print(log.read_text(errors="replace")[-3000:])
            raise
        finally:
            os.killpg(app.pid, signal.SIGTERM)
            try:
                app.wait(timeout=10)
            except subprocess.TimeoutExpired:
                os.killpg(app.pid, signal.SIGKILL)
                app.wait()
        assert warned == (case == "first"), f"case {case}: warning shown = {warned}"
        return {"case": case, "codex_healthy": codex["ok"], "codex_warning": warned, "session_saved": True}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--binary", type=Path, required=True, help="taarof-app payload binary")
    parser.add_argument("--cli", type=Path, required=True, help="taarof CLI of the same build")
    args = parser.parse_args()
    with ThreadPoolExecutor() as pool:
        results = list(pool.map(lambda case: run_case(args.binary.resolve(), args.cli.resolve(), case),
                                ("later", "first")))
    print(json.dumps({"binary": str(args.binary.resolve()), "results": results}, indent=2))
    print("PASS")


if __name__ == "__main__":
    main()
