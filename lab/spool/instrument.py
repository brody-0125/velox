"""Install timing hooks only in a detached benchmark worktree."""
from pathlib import Path
import shutil
import sys

root = Path.cwd()
if root == Path(__file__).resolve().parents[2] or not (root / ".git").is_file():
    raise RuntimeError("expected a separate git worktree")

spool = root / "crates/delivery/velox-spool/src"
sink = root / "crates/observability/velox-metrics-exporter/src"


def insert(path, marker, line, *, after=False):
    source = path.read_text()
    if source.count(marker) != 1:
        raise RuntimeError(f"unexpected {path} marker {marker!r}")
    path.write_text(source.replace(marker, marker + line if after else line + marker))


shutil.copyfile(Path(__file__).with_name("timing.rs"), spool / "timing.rs")
with (spool / "lib.rs").open("a") as lib:
    lib.write("\npub mod timing;\n")
for method, stage in [("stage_http", "true"), ("acknowledge_http", "false")]:
    path = spool / "delivery.rs"
    source = path.read_text()
    start = source.index(f"    pub fn {method}(")
    end = source.index("{\n", start) + 2
    insert(path, source[start:end], f"        let _timer = crate::timing::disk({stage});\n", after=True)

insert(sink / "http_sink.rs", "        let response = self\n",
       "        let http_timer = velox_spool::timing::http();\n")
insert(sink / "http_sink.rs", "receipt::check(response, self.commit_receipt.then_some(&pending)).await?;\n",
       "        drop(http_timer);\n", after=True)
if sys.argv[1] != "base":
    insert(sink / "http_sink/writer.rs", "            let wait = elapsed(enqueued);\n",
           "            velox_spool::timing::queued(wait);\n", after=True)
