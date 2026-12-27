#!/usr/bin/env python3
"""Focused provenance and failure-diagnostic tests for the performance recorder."""

import importlib.util
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location(
    "record_performance_baseline",
    ROOT / "testing/record-performance-baseline.py",
)
baseline = importlib.util.module_from_spec(spec)
spec.loader.exec_module(baseline)


class PerformanceBaselineTests(unittest.TestCase):
    def test_terminal_matrix_preserves_provenance_and_repetitions(self):
        def run(binary, workload, panes):
            return dict(baseline.expected_sample(workload, panes), elapsed_ns=50)

        with patch.object(baseline, "run_sample", side_effect=run) as sample, patch.object(
            baseline, "source_identity", return_value=("fixture-sha", False)
        ), patch.object(baseline, "command_output", return_value="fixture-version"):
            record = baseline.record(Path("fixture"), 1, 2, None, None, None, terminal=True)

        self.assertEqual(record["source_sha"], "fixture-sha")
        self.assertEqual(record["schema"], "taarof.terminal-profile.v1")
        self.assertEqual([w["panes"] for w in record["workloads"]], [8, 32, 64])
        self.assertEqual(sample.call_count, 9)
        for workload in record["workloads"]:
            self.assertEqual(len(workload["warmup_samples"]), 1)
            self.assertEqual(len(workload["samples"]), 2)
            self.assertEqual(workload["summary"]["median_ns"], 50)

    def test_terminal_contract_rejects_content_work_and_recovery_drift(self):
        sample = dict(
            baseline.expected_sample("terminal-profile", 8),
            elapsed_ns=50, cpu_ns=5, observer_released_ns=10, recovery_ns=7, replay_ns=6,
            checkpoint=dict(checkpoint_ns=3, hash_under_lock_ns=2, serialize_ns=1,
                            ansi_bytes=3, base64_bytes=4, json_bytes=25),
            sibling_roundtrip_ns=[1] * 8,
        )
        with patch.object(baseline, "command_output", return_value=json.dumps(sample)):
            self.assertEqual(baseline.run_sample(Path("fixture"), "terminal-profile", 8), sample)
        for key, wrong in (
            ("native_sha256", "same length, wrong bytes"),
            ("final_state_hash", "wrong projection"),
            ("native_bytes", 0),
            ("replay_suffix_bytes", 0),
            ("observer_released_ns", 51),
            ("replay_ns", 0),
            ("checkpoint", {}),
            ("sibling_roundtrip_ns", [1] * 7),
        ):
            with self.subTest(key=key), patch.object(
                baseline, "command_output", return_value=json.dumps({**sample, key: wrong})
            ), self.assertRaises(RuntimeError):
                baseline.run_sample(Path("fixture"), "terminal-profile", 8)

    def test_source_identity_comes_from_the_checked_out_repository(self):
        with tempfile.TemporaryDirectory() as directory:
            repo = Path(directory)
            subprocess.run(["git", "init", "-q", str(repo)], check=True)
            (repo / "fixture").write_text("clean\n", encoding="utf-8")
            subprocess.run(["git", "-C", str(repo), "add", "fixture"], check=True)
            subprocess.run(
                [
                    "git",
                    "-C",
                    str(repo),
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                    "commit",
                    "-qm",
                    "fixture",
                ],
                check=True,
            )
            expected = subprocess.check_output(
                ["git", "-C", str(repo), "rev-parse", "HEAD"],
                text=True,
            ).strip()

            self.assertEqual(baseline.source_identity(repo), (expected, False))
            (repo / "fixture").write_text("dirty\n", encoding="utf-8")
            self.assertEqual(baseline.source_identity(repo), (expected, True))

    def test_git_failure_reports_bounded_stderr_without_stdout_or_arguments(self):
        with tempfile.TemporaryDirectory() as directory:
            tools = Path(directory)
            git = tools / "git"
            git.write_text(
                "#!/bin/sh\n"
                "printf 'captured stdout must stay private\\n'\n"
                "printf 'fatal: detected dubious ownership\\nat synthetic checkout\\n' >&2\n"
                "exit 128\n",
                encoding="utf-8",
            )
            git.chmod(0o755)
            environment = {"PATH": str(tools) + os.pathsep + os.environ["PATH"]}

            with patch.dict(os.environ, environment), self.assertRaises(RuntimeError) as raised:
                baseline.command_output("git", "rev-parse", "HEAD", cwd=tools)

            message = str(raised.exception)
            self.assertEqual(
                message,
                "git exited with status 128: fatal: detected dubious ownership at synthetic checkout",
            )
            self.assertNotIn("captured stdout", message)
            self.assertNotIn("rev-parse", message)


if __name__ == "__main__":
    unittest.main()
