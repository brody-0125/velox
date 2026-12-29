"""Check the public measurement receiver and replay scorer in one process."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

from scored_replay_evidence import capture, verify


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
            for rule in ("identity", "trap"):
                target = Path(tmp) / rule
                record = capture(binary, registry, path, target, rule)
                summary = verify(target)["summary"]
                if (summary != record["summary"] or summary["events"] != count
                        or summary["degraded"] != (rule == "trap")
                        or summary["quarantine_transitions"] != int(rule == "trap")
                        or summary["executions"]["fallback" if rule == "trap" else "evaluated"] != 2):
                    raise ValueError(f"{case}: incorrect {rule} evidence")
                result = target / "decisions.jsonl"
                result.write_bytes(result.read_bytes()[:-5])
                try:
                    verify(target)
                except ValueError:
                    pass
                else:
                    raise ValueError(f"{case}: truncated evidence accepted")
            incomplete = Path(tmp) / "failed"
            try:
                capture(binary, registry, bad, incomplete)
            except subprocess.CalledProcessError:
                if incomplete.exists():
                    raise ValueError("partial failure published")
            else:
                raise ValueError("damaged schedule completed")
        print(case, count, "events, two matching scores, malformed tail rejected")


if __name__ == "__main__":
    check(*(Path(arg).resolve() for arg in sys.argv[1:]))
