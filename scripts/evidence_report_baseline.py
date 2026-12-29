"""Retrieve one bounded prior successful main Evidence CI run, when eligible."""

import hashlib
import io
import json
import os
import re
from urllib.error import HTTPError
from urllib.parse import urlencode, urlsplit
from urllib.request import build_opener, HTTPRedirectHandler, Request
from zipfile import BadZipFile, ZipFile

MAX_ZIP = 512 * 1024
MAX_META = 512 * 1024
MAX_ENTRY = 256 * 1024
SHA = re.compile(r"[0-9a-f]{40}")
REPO = re.compile(r"[\w.-]+/[\w.-]+", re.ASCII)


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *_args, **_kwargs):
        return None


def api_request(url, token):
    return Request(url, headers={"Authorization": "Bearer " + token, "Accept": "application/vnd.github+json",
                                 "X-GitHub-Api-Version": "2022-11-28"})


def metadata(base, path, token):
    with build_opener(NoRedirect()).open(api_request(base + path, token), timeout=4) as response:
        raw = response.read(MAX_META + 1)
    if len(raw) > MAX_META:
        raise ValueError("Metadata exceeds limit")
    return json.loads(raw)


def download(base, artifact, token):
    url = f"{base}/actions/artifacts/{artifact['id']}/zip"
    try:
        with build_opener(NoRedirect()).open(api_request(url, token), timeout=4) as response:
            raw = response.read(MAX_ZIP + 1)
    except HTTPError as error:
        if error.code not in (301, 302, 303, 307, 308):
            raise
        target = urlsplit(error.headers.get("Location", ""))
        host = target.hostname or ""
        if target.scheme != "https" or target.username or target.password or target.port not in (None, 443) or not (
            host.endswith(".blob.core.windows.net") or host.endswith(".actions.githubusercontent.com")
        ):
            raise ValueError("Unexpected artifact storage host") from None
        # The signed storage URL gets no GitHub credentials and cannot redirect further.
        with build_opener(NoRedirect()).open(target.geturl(), timeout=6) as response:
            raw = response.read(MAX_ZIP + 1)
    if len(raw) > MAX_ZIP:
        raise ValueError("Archive exceeds limit")
    digest = artifact.get("digest")
    if digest is not None and digest != "sha256:" + hashlib.sha256(raw).hexdigest():
        raise ValueError("Unexpected archive digest")
    return raw


def archive(raw):
    if len(raw) > MAX_ZIP:
        raise ValueError("Archive exceeds limit")
    with ZipFile(io.BytesIO(raw)) as zf:
        entries = zf.infolist()
        names = {info.filename for info in entries}
        allowed = {"coverage.json", "cargo-inventory.json", "benchmarks.json", "report.md", "report.html"}
        if len(entries) != len(names) or "coverage.json" not in names or not names <= allowed or any(
            x.file_size > MAX_ENTRY for x in entries
        ):
            raise ValueError("Unexpected artifact members")
        def read(name):
            if name not in names:
                return {}
            # No archive members are written to disk.
            with zf.open(name) as stream:
                raw = stream.read(MAX_ENTRY + 1)
            if len(raw) > MAX_ENTRY:
                raise ValueError("Archive member exceeds limit")
            result = json.loads(raw)
            if not isinstance(result, dict):
                raise ValueError("Unexpected JSON structure")
            return result
        return read("coverage.json"), read("benchmarks.json")


def choose_run(runs, mode, current_number, repo):
    events = {"push"} if mode == "refresh" else {"schedule", "workflow_dispatch"}
    eligible = [
        run for run in runs if run.get("event") in events and run.get("conclusion") == "success"
        and run.get("head_branch") == "main"
        and (run.get("repository") or {}).get("full_name") == repo
        and (run.get("head_repository") or {}).get("full_name") == repo
        and type(run.get("run_number")) is int and 0 < run["run_number"] < current_number
        and type(run.get("id")) is int and run["id"] > 0
        and type(run.get("run_attempt")) is int and run["run_attempt"] > 0
        and isinstance(run.get("head_sha"), str) and SHA.fullmatch(run["head_sha"])
    ]
    return max(eligible, key=lambda row: row["run_number"], default=None)


def acquire(mode, expected_sha, env=os.environ, get=metadata, get_zip=download):
    repo, token = env.get("GITHUB_REPOSITORY", ""), env.get("BASELINE_TOKEN", "")
    event = env.get("GITHUB_EVENT_NAME")
    if mode not in ("refresh", "full") or event not in ("push", "schedule", "workflow_dispatch"):
        return None, "no trusted same-mode history is requested for this trigger"
    if env.get("GITHUB_REF") != "refs/heads/main" or not token or not REPO.fullmatch(repo) or not SHA.fullmatch(expected_sha):
        return None, "trusted main baseline lookup is unavailable"
    api = f"https://api.github.com/repos/{repo}"
    try:
        query = urlencode({"branch": "main", "status": "success", "per_page": 15})
        run = choose_run(get(api, f"/actions/workflows/evidence-ci.yml/runs?{query}", token)["workflow_runs"],
                         mode, int(env["GITHUB_RUN_NUMBER"]), repo)
        if run is None:
            return None, "no prior successful main run with the same mode was found"
        suffix = f"{run['id']}-{run['run_attempt']}"
        # During migration the last successful main run may use the earlier name.
        names = (f"velox-runtime-evidence-{suffix}", f"velox-lab-evidence-{suffix}")
        items = get(api, f"/actions/runs/{run['id']}/artifacts?per_page=10", token)["artifacts"]
        matches = [
            item for item in items if item.get("name") in names and item.get("expired") is False
            and type(item.get("size_in_bytes")) is int and 0 < item["size_in_bytes"] <= MAX_ZIP
            and type(item.get("id")) is int and item["id"] > 0
        ]
        if len(matches) != 1:
            return None, "the prior run's artifact is missing, expired, ambiguous or oversized"
        coverage, bench = archive(get_zip(api, matches[0], token))
        checkout = coverage["checkout"]
        if coverage["mode"] != mode or checkout["status"] != "PASS" or checkout["sha"] != run["head_sha"] or checkout["event"] != run["event"]:
            return None, "the prior archive did not verify against its run"
        return (coverage, bench, run["id"]), None
    except (OSError, AttributeError, KeyError, ValueError, TypeError, RecursionError, RuntimeError, BadZipFile):
        return None, "the read-only history lookup or archive validation did not complete"
