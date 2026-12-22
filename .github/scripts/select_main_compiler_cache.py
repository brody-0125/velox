"""Select one main-scoped cache key without trusting a PR-ref cache entry."""

import json
import os
import re
import sys
from urllib.parse import urlencode
from urllib.request import HTTPRedirectHandler, Request, build_opener


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *_args, **_kwargs):
        return None


def select(prefix, pr_ref, list_caches):
    valid_key = re.compile(re.escape(prefix) + r"[0-9a-f]{40}-end")
    main_ref = "refs/heads/main"
    candidates = [
        item for item in list_caches(main_ref, prefix)
        if item["ref"] == main_ref and valid_key.fullmatch(item["key"])
    ]
    if not candidates:
        return None
    key = max(candidates, key=lambda item: item["created_at"])["key"]
    # Cache restore searches the merge ref first; refuse a shadowing entry.
    if any(item["key"] == key for item in list_caches(pr_ref, key)):
        return None
    return key


def list_caches(ref, key):
    query = urlencode({"ref": ref, "key": key, "per_page": 30, "sort": "created_at", "direction": "desc"})
    url = f"{os.environ['GITHUB_API_URL']}/repos/{os.environ['GITHUB_REPOSITORY']}/actions/caches?{query}"
    request = Request(url, headers={
        "Authorization": "Bearer " + os.environ["CACHE_METADATA_TOKEN"],
        "Accept": "application/vnd.github+json",
        "X-GitHub-Api-Version": "2022-11-28",
    })
    with build_opener(NoRedirect()).open(request, timeout=5) as response:
        return json.loads(response.read(262_145))["actions_caches"]


if __name__ == "__main__":
    try:
        candidate = select(sys.argv[1], os.environ["GITHUB_REF"], list_caches)
        if candidate:
            print(candidate)
    except (AttributeError, IndexError, KeyError, OSError, TypeError, ValueError):
        print("Could not verify a main-scoped compiler cache; using the direct compiler.", file=sys.stderr)
        sys.exit(1)
