"""Validate the checkout used by the runtime CI jobs and record bounded provenance."""

import hashlib
import json
import os
import re
import subprocess
import sys
from pathlib import Path


def git(*args):
    return subprocess.check_output(
        ["git", *args], text=True, encoding="utf-8", errors="replace"
    ).strip()


def sha(value):
    if not isinstance(value, str) or not re.fullmatch(r"[0-9a-f]{40}", value):
        raise ValueError("Expected a full Git commit SHA")
    return value


def checkout_evidence(env):
    event = env["GITHUB_EVENT_NAME"]
    if event not in {"pull_request", "push", "workflow_dispatch"}:
        raise ValueError("Unsupported verification trigger")

    expected = sha(env["GITHUB_SHA"])
    actual = sha(git("rev-parse", "--verify", "HEAD"))
    if actual != expected:
        raise ValueError("Checked-out HEAD does not match the Actions event SHA")

    evidence = {"Event": event, "Event SHA": expected, "Checked-out HEAD": actual}
    if event == "pull_request":
        payload = json.loads(Path(env["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
        number = payload["number"]
        if type(number) is not int or number < 1 or env["GITHUB_REF"] != f"refs/pull/{number}/merge":
            raise ValueError("Pull request must use its GitHub merge ref")
        pr = payload["pull_request"]
        base, head = sha(pr["base"]["sha"]), sha(pr["head"]["sha"])

        # Read commit headers directly: shallow clones hide parents in commit traversal.
        headers = git("cat-file", "-p", actual).split("\n\n", 1)[0]
        parents = [sha(line[7:]) for line in headers.splitlines() if line.startswith("parent ")]
        if parents != [base, head]:
            raise ValueError("Merge commit parents do not match the event base and head")
        evidence.update({"PR base SHA": base, "PR head SHA": head})
    return evidence


def safe_metadata(value):
    # Never copy event text or Git commit messages into Markdown or command output.
    return re.sub(r"[^a-zA-Z0-9 ._()+/-]", "?", value[:120])


def main():
    try:
        evidence = checkout_evidence(os.environ)
        evidence.update({
            "Runner OS": safe_metadata(os.environ["RUNNER_OS"]),
            "Runner architecture": safe_metadata(os.environ["RUNNER_ARCH"]),
            "Runner image": safe_metadata(os.environ.get("ImageOS", "not supplied")),
            "Runner image version": safe_metadata(os.environ.get("ImageVersion", "not supplied")),
            "Rust compiler": safe_metadata(subprocess.check_output(
                ["rustc", "--version"], text=True
            ).strip()),
            "Cargo.lock SHA-256": hashlib.sha256(Path("Cargo.lock").read_bytes()).hexdigest(),
        })
        with Path(os.environ["GITHUB_STEP_SUMMARY"]).open("a", encoding="utf-8") as summary:
            summary.write("### Verified checkout\n\n")
            summary.writelines(f"- {label}: `{value}`\n" for label, value in evidence.items())
    except (KeyError, TypeError, ValueError, OSError, subprocess.CalledProcessError):
        print("CI checkout evidence failed: verify the event SHA, pull request parents, and runner inputs.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
