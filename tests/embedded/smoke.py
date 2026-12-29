"""Require a real sender handshake, numeric metadata, value-free states and clean EOF."""
import json
import subprocess
import sys

result = subprocess.run([sys.argv[1]], text=True, capture_output=True, timeout=20,
                        input="12500000\n0\nunavailable\ndisabled\nstop\n")
sys.stderr.write(result.stderr)
print(result.stdout, end="")
result.check_returncode()
records = [s[5:] for s in result.stdout.splitlines() if s.startswith("EIT1 ")]
if len(records) != 6 or records[0] != "READY" or records[-1] != "END 4":
    raise ValueError("missing sender markers or sample count mismatch")
accuracy = dict(kind="symmetric", bias=0, deviation=3, scale=-1)
expected = [
    dict(kind="reading", raw=12500000, scale=-6, accuracy=accuracy),
    dict(kind="reading", raw=0, scale=-6, accuracy=accuracy),
    dict(kind="temporarily_unavailable"),
    dict(kind="disabled"),
]
for seq, payload in enumerate(expected, 1):
    if json.loads(records[seq]) != dict(contract="eit-source/1", channel="GroundSpeed",
                                       sequence=seq, unit="m/s", result=payload):
        raise ValueError(f"unexpected sample at {seq}")
