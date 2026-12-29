"""Check the public measurement receiver and replay scorer in one process."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile


def check(binary, registry, root):
    for case, count, last_score in [("restart", 9, 8000), ("withdrawal", 7, 12500)]:
        path = root / (case + ".jsonl")
        command = [binary, registry, path]
        data = subprocess.check_output(command, timeout=30)
        if data != subprocess.check_output(command, timeout=30):
            raise ValueError(f"{case}: repeated run differs")
        rows = [json.loads(line) for line in data.splitlines()]
        expected = {3: 12500, 7: last_score}
        if len(rows) != count:
            raise ValueError(f"{case}: incomplete stream")
        for i, row in enumerate(rows, 1):
            execution = row["execution"]
            status = "evaluated" if i in expected else "skipped"
            if (row["event_index"] != i or row["time_trusted"] is not False
                    or execution["status"] != status or execution.get("score") != expected.get(i)):
                raise ValueError(f"{case}: first mismatch at event {i}: {execution}")
        with tempfile.TemporaryDirectory() as tmp:
            bad = Path(tmp) / "bad.jsonl"
            bad.write_bytes(path.read_bytes() + b'\n{"contract":')
            failed = subprocess.run([binary, registry, bad], capture_output=True, timeout=30)
            if not failed.returncode or failed.stdout:
                raise ValueError(f"{case}: published invalid prefix")
        print(case, count, "events, two matching scores, malformed tail rejected")


if __name__ == "__main__":
    check(*(Path(arg).resolve() for arg in sys.argv[1:]))
