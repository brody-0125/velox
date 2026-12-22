"""Exercise the CI entry point against an actual shallow Git checkout."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


VERIFIER = Path(__file__).resolve().parents[2] / ".github/scripts/verify_ci_checkout.py"


def git(cwd, *args):
    return subprocess.check_output(
        ["git", "-C", str(cwd), *args], text=True, stderr=subprocess.PIPE
    ).strip()


class CheckoutEvidenceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.root = Path(tmp.name)
        repo = cls.root / "repo"
        repo.mkdir()
        git(repo, "init", "-b", "main")
        git(repo, "config", "user.name", "CI fixture")
        git(repo, "config", "user.email", "ci@example.invalid")
        git(repo, "config", "commit.gpgsign", "false")
        (repo / "Cargo.lock").write_text("# fixture lockfile\n", encoding="utf-8")
        git(repo, "add", "Cargo.lock")
        git(repo, "commit", "-m", "initial")
        git(repo, "checkout", "-b", "topic")
        git(repo, "commit", "--allow-empty", "-m", "topic <do not print>")
        cls.head = git(repo, "rev-parse", "HEAD")
        git(repo, "checkout", "main")
        git(repo, "commit", "--allow-empty", "-m", "base")
        cls.base = git(repo, "rev-parse", "HEAD")
        git(repo, "merge", "--no-ff", "topic", "-m", "test merge")
        cls.merge = git(repo, "rev-parse", "HEAD")

        cls.checkout = cls.root / "checkout"
        git(cls.root, "clone", "--depth=1", repo.as_uri(), str(cls.checkout))
        if git(cls.checkout, "rev-parse", "--is-shallow-repository") != "true":
            raise AssertionError("Git fixture must be shallow")
        cls.bin = cls.root / "bin"
        cls.bin.mkdir()
        rustc = cls.bin / "rustc"
        rustc.write_text("#!/bin/sh\nprintf '%s\\n' 'rustc 1.100.1 (ci fixture)'\n", encoding="utf-8")
        rustc.chmod(0o755)

    def run_verifier(self, **overrides):
        summary = self.root / "summary.md"
        summary.unlink(missing_ok=True)
        event_file = self.root / "event.json"
        payload = overrides.pop("payload", {
            "number": 42,
            "pull_request": {"base": {"sha": self.base}, "head": {"sha": self.head}},
        })
        event_file.write_text(
            payload if isinstance(payload, str) else json.dumps(payload), encoding="utf-8"
        )
        env = dict(
            os.environ,
            GITHUB_EVENT_NAME="pull_request",
            GITHUB_SHA=self.merge,
            GITHUB_REF="refs/pull/42/merge",
            GITHUB_EVENT_PATH=str(event_file),
            GITHUB_STEP_SUMMARY=str(summary),
            RUNNER_OS="Linux",
            RUNNER_ARCH="X64",
            PATH=str(self.bin) + os.pathsep + os.environ["PATH"],
            ImageOS="ubuntu",
            ImageVersion="1.0 [bad](https://example.invalid)",
        )
        env.update(overrides)
        result = subprocess.run(
            [sys.executable, str(VERIFIER)], cwd=self.checkout, env=env,
            text=True, capture_output=True, check=False,
        )
        return result, summary.read_text(encoding="utf-8") if summary.exists() else ""

    def test_pr_shallow_merge_and_safe_summary(self):
        result, summary = self.run_verifier()
        self.assertEqual(result.returncode, 0, result.stderr)
        for key, value in (
            ("Checked-out HEAD", self.merge), ("PR base SHA", self.base), ("PR head SHA", self.head)
        ):
            self.assertIn(f"{key}: `{value}`", summary)
        self.assertRegex(summary, r"Cargo\.lock SHA-256: `[0-9a-f]{64}`")
        self.assertNotIn("[bad]", summary)
        self.assertNotIn("do not print", summary)
        self.assertLess(len(summary), 2048)

    def test_push_and_dispatch_do_not_require_pr_payload(self):
        for event in ("push", "workflow_dispatch"):
            with self.subTest(event=event):
                result, summary = self.run_verifier(GITHUB_EVENT_NAME=event, payload="unused")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertIn(f"Event: `{event}`", summary)
                self.assertNotIn("PR head", summary)

    def test_checkout_sha_mismatch_fails(self):
        result, summary = self.run_verifier(GITHUB_SHA=self.head)
        self.assertEqual(result.returncode, 1)
        self.assertEqual(summary, "")

    def test_wrong_or_reversed_parents_fail(self):
        for base, head in ((self.base, self.merge), (self.head, self.base)):
            with self.subTest(base=base, head=head):
                result, summary = self.run_verifier(payload={
                    "number": 42,
                    "pull_request": {"base": {"sha": base}, "head": {"sha": head}},
                })
                self.assertEqual(result.returncode, 1)
                self.assertEqual(summary, "")

    def test_bad_payload_or_ref_fails(self):
        for overrides in (
            {"payload": "{"},
            {"GITHUB_REF": "refs/pull/42/head"},
            {"payload": {"number": "42"}},
            {"payload": {"number": 42, "pull_request": {}}},
        ):
            with self.subTest(overrides=overrides):
                result, summary = self.run_verifier(**overrides)
                self.assertEqual(result.returncode, 1)
                self.assertEqual(summary, "")


if __name__ == "__main__":
    unittest.main()
