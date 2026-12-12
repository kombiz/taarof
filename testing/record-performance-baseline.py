#!/usr/bin/env python3
"""Run and validate the deterministic release performance workloads."""

from __future__ import annotations

import argparse
import datetime as dt
import json
import os
import platform
import statistics
import subprocess
import sys
from pathlib import Path


SCHEMA = "taarof.performance-baseline.v1"
U64_MODULUS = 1 << 64
CONTRACTS = {
    "runtime-probe": {
        "fixture": "runtime-probe-v1-8x4x12",
        "iterations": 200,
        "checksum_per_iteration": 12_978_782_536_162_598_354,
        "source_reads_per_iteration": 1_569,
        "work_units_per_iteration": 384,
    },
    "session-restore": {
        "fixture": "session-restore-v1-8x16x4",
        "iterations": 200,
        "checksum_per_iteration": 7_725_976_349_535_212_874,
        "source_reads_per_iteration": 0,
        "work_units_per_iteration": 648,
    },
}

# SHA-256 over just the heavy native streams, in round then pane order.
TERMINAL_DIGESTS = {
    8: "6d4cd0346569c1b36c37e35a78aa826bb24f25b17cf327282ce47c8c9ad45035",
    32: "466fb3c55e650c4d998014dd0a54916e38c9a51e623fdd12cdda106c5cf282da",
    64: "0084cd3438b4f6319e48621fceff57df106a53b5754f68ebf587c2184058c1f1",
}


def command_output(*command: str, cwd: Path | None = None) -> str:
    result = subprocess.run(
        command,
        cwd=cwd,
        check=False,
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        executable = Path(command[0]).name
        message = f"{executable} exited with status {result.returncode}"
        # The recorder's Git commands carry no credentials. Include only their
        # bounded stderr so CI can distinguish trust/ownership failures without
        # echoing captured stdout or arbitrary subprocess arguments.
        if executable == "git":
            detail = " ".join(result.stderr.split())
            if len(detail) > 500:
                detail = detail[:497] + "..."
            if detail:
                message += f": {detail}"
        raise RuntimeError(message)
    return result.stdout.strip()


def source_identity(repo: Path) -> tuple[str, bool]:
    return (
        command_output("git", "rev-parse", "HEAD", cwd=repo),
        bool(command_output("git", "status", "--porcelain", cwd=repo)),
    )


def cpu_model() -> str:
    try:
        for line in Path("/proc/cpuinfo").read_text(encoding="utf-8").splitlines():
            if line.startswith("model name"):
                return line.split(":", 1)[1].strip()
    except OSError:
        pass
    return platform.processor() or "unknown"


def expected_sample(workload: str, iterations: int) -> dict[str, int | str]:
    if workload == "terminal-profile":
        panes = iterations
        return {
            "workload": workload,
            "fixture": "pty-v1",
            "panes": panes,
            "heavy": panes // 8,
            "native_receivers": panes,
            "stalled_observers": 1,
            "cols": 80,
            "rows": 24,
            "rounds": 640,
            "block_bytes": 8192,
            "period_ms": 8,
            "pipe_bytes": 4096,
            "native_bytes": 640 * 8192 * (panes // 8),
            "native_sha256": TERMINAL_DIGESTS[panes],
            "replay_suffix_bytes": 9 * 8192 + 31,
            "final_state_hash": "sha256:82ea63cf578c0ff1113834568ecb5f08a6e942b62f63be951cf8b9a1ba696aae",
        }
    contract = CONTRACTS[workload]
    return {
        "workload": workload,
        "fixture": contract["fixture"],
        "iterations": iterations,
        "checksum": contract["checksum_per_iteration"] * iterations % U64_MODULUS,
        "source_reads": contract["source_reads_per_iteration"] * iterations,
        "work_units": contract["work_units_per_iteration"] * iterations,
    }


def run_sample(binary: Path, workload: str, iterations: int) -> dict[str, int | str]:
    raw = command_output(str(binary), workload, str(iterations))
    try:
        sample = json.loads(raw)
    except json.JSONDecodeError as error:
        raise RuntimeError(f"{workload} emitted invalid JSON: {error}") from error

    expected = expected_sample(workload, iterations)
    actual_contract = {key: sample.get(key) for key in expected}
    if actual_contract != expected:
        raise RuntimeError(
            f"{workload} correctness contract changed:\n"
            f"expected {json.dumps(expected, sort_keys=True)}\n"
            f"actual   {json.dumps(actual_contract, sort_keys=True)}"
        )
    elapsed_ns = sample.get("elapsed_ns")
    if not isinstance(elapsed_ns, int) or elapsed_ns <= 0:
        raise RuntimeError(f"{workload} emitted invalid elapsed_ns: {elapsed_ns!r}")
    if workload == "terminal-profile":
        for key in ("observer_released_ns", "recovery_ns", "replay_ns", "cpu_ns"):
            if type(sample.get(key)) is not int or sample[key] <= 0:
                raise RuntimeError(f"invalid terminal measurement: {key}")
        cost = sample.get("checkpoint")
        if not isinstance(cost, dict) or any(
            type(cost.get(key)) is not int or cost[key] <= 0
            for key in ("checkpoint_ns", "hash_under_lock_ns", "serialize_ns", "ansi_bytes",
                        "base64_bytes", "json_bytes")
        ):
            raise RuntimeError("invalid checkpoint measurements")
        probes = sample.get("sibling_roundtrip_ns")
        if not isinstance(probes, list) or len(probes) != 8 or any(
            type(ns) is not int or ns <= 0 for ns in probes
        ):
            raise RuntimeError("expected eight completed sibling probes")
        if sample["observer_released_ns"] > elapsed_ns:
            raise RuntimeError("observer was not released during output")
    return sample


def summarize(samples: list[dict[str, int | str]]) -> dict[str, int | float]:
    elapsed = [int(sample["elapsed_ns"]) for sample in samples]
    median_ns = int(statistics.median(elapsed))
    return {
        "min_ns": min(elapsed),
        "median_ns": median_ns,
        "max_ns": max(elapsed),
        "range_percent_of_median": round((max(elapsed) - min(elapsed)) * 100 / median_ns, 2),
    }


def record(
    binary: Path,
    warmups: int,
    repetitions: int,
    ci_event_name: str | None,
    ci_head_sha: str | None,
    ci_base_sha: str | None,
    terminal: bool = False,
) -> dict[str, object]:
    repo = Path(__file__).resolve().parents[1]
    source_sha, source_dirty = source_identity(repo)
    workloads = []
    cases = (
        [("terminal-profile", panes) for panes in TERMINAL_DIGESTS]
        if terminal
        else [(name, int(c["iterations"])) for name, c in CONTRACTS.items()]
    )
    for workload, iterations in cases:
        expected = expected_sample(workload, iterations)
        warmup_samples = [run_sample(binary, workload, iterations) for _ in range(warmups)]
        samples = [run_sample(binary, workload, iterations) for _ in range(repetitions)]
        workloads.append(
            {
                "workload": workload,
                "fixture": expected["fixture"],
                "panes" if terminal else "iterations": iterations,
                "expected": expected,
                "warmup_samples": warmup_samples,
                "samples": samples,
                "summary": summarize(samples),
            }
        )

    baseline = {
        "schema": "taarof.terminal-profile.v1" if terminal else SCHEMA,
        "captured_at_utc": dt.datetime.now(dt.timezone.utc).isoformat(),
        "source_sha": source_sha,
        "source_dirty": source_dirty,
        "build_profile": "release",
        "toolchain": {
            "rustc": command_output("rustc", "--version"),
            "cargo": command_output("cargo", "--version"),
        },
        "host": {
            "os": platform.system(),
            "kernel": platform.release(),
            "architecture": platform.machine(),
            "logical_cpus": os.cpu_count(),
            "cpu_model": cpu_model(),
        },
        "method": {
            "warmups": warmups,
            "repetitions": repetitions,
            "timing_gate": "none; elapsed times are observational until runner variance is reviewed",
        },
        "workloads": workloads,
    }
    if ci_event_name:
        baseline["ci"] = {
            "event_name": ci_event_name,
            "head_sha": ci_head_sha,
            "base_sha": ci_base_sha,
            "checkout_sha": source_sha,
            "checkout_context": (
                "pull-request merge checkout"
                if ci_event_name == "pull_request"
                else "branch push checkout"
            ),
        }
    return baseline


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--warmups", type=int, default=1)
    parser.add_argument("--repetitions", type=int, default=5)
    parser.add_argument("--terminal", action="store_true", help="profile 8, 32 and 64 PTYs")
    parser.add_argument("--ci-event-name")
    parser.add_argument("--ci-head-sha")
    parser.add_argument("--ci-base-sha")
    args = parser.parse_args()
    if args.warmups < 1 or args.repetitions < 1:
        parser.error("--warmups and --repetitions must be positive")
    return args


def main() -> int:
    args = parse_args()
    binary = args.binary.resolve()
    if not binary.is_file():
        raise SystemExit(f"performance harness not found: {binary}")

    try:
        baseline = record(
            binary,
            args.warmups,
            args.repetitions,
            args.ci_event_name,
            args.ci_head_sha,
            args.ci_base_sha,
            args.terminal,
        )
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        print(f"performance baseline failed: {error}", file=sys.stderr)
        return 1

    encoded = json.dumps(baseline, indent=2, sort_keys=True) + "\n"
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(encoded, encoding="utf-8")
        print(f"performance baseline: {args.output}")
    else:
        print(encoded, end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
