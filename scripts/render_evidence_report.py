"""Build a scoped human-readable report from Evidence CI's JSON artifacts."""

from html import escape
import json
import math
import os
from pathlib import Path
import re
import sys

from evidence_report_baseline import acquire

MAX_JSON = 256 * 1024
MAX_REPORT = 192 * 1024
SHA = re.compile(r"[0-9a-f]{40}")
SHA256 = re.compile(r"[0-9a-f]{64}")
STAGES = ("checkout", "synthetic_canary", "lockfile_inventory", "rustsec", "benchmarks", "hil", "sbom")
RING = ("frame_construction_only", "spsc_one_reader", "spmr_one_reader", "spmr_four_readers", "spmr_stalled_reader")
STAGE_CHECKS = {
    "checkout": "The collector checks the actual Git HEAD against the Actions event SHA and records the lockfile hash.",
    "synthetic_canary": "The gate evaluates a complete synthetic fixture and an incomplete fixture; neither may update the rollout matrix.",
    "lockfile_inventory": "The collector lists the packages and versions recorded in Cargo.lock for this commit.",
    "rustsec": "The pinned cargo-audit binary scans the locked package versions against the recorded advisory snapshot.",
    "benchmarks": "The full run measures the local ring observation loop and synthetic dictionary compression.",
    "hil": "Target and hardware-in-the-loop (HIL) measurements come from a separate run on target hardware. Hosted CI does not collect them.",
    "sbom": "The collector does not produce a software bill of materials tied to a built image or binary.",
}
CONTRACT_CHECKS = {
    "VELOX-EV-001": "The complete fixture must return ELIGIBLE_FOR_REVIEW; the incomplete fixture must return HOLD. Both leave the matrix unchanged.",
    "VELOX-EV-002": "The package inventory must match the event commit's lockfile digest. It does not establish which components ship in a binary or image.",
    "VELOX-EV-003": "The scan reports vulnerabilities and advisory warnings for the locked versions. Findings require review; a collection error means no usable scan.",
    "VELOX-EV-004": "The full run observes the ring and dictionary locally. PARTIAL here limits the scope to a host; it does not mean the successful run missed data.",
    "VELOX-EV-005": "Target tests, including HIL, are reviewed outside this hosted workflow. An example report is a template, not a hardware result.",
    "VELOX-EV-006": "Product component inventory is unimplemented here. A lockfile inventory does not qualify as an SBOM for a built product.",
}
RING_CHECKS = {
    "frame_construction_only": "Construct one frame without pushing or reading the ring. This isolates the cost of frame creation.",
    "spsc_one_reader": "Construct a frame, push it to the single-producer/single-consumer ring, and read it back once.",
    "spmr_one_reader": "Use the single-producer/multiple-reader ring with one registered reader; push and read one frame each cycle.",
    "spmr_four_readers": "Push one frame, then read and assert it in four registered slots in sequence. This is not four concurrent readers.",
    "spmr_stalled_reader": "Write repeatedly without reading, then poll once to check the oldest retained value and reader-reported losses.",
}
DICT_INPUTS = ("training_seed", "holdout_seed", "training_batches", "holdout_batches", "input_bytes")
CSS = """body{font:1rem/1.6 system-ui,sans-serif;max-width:76rem;margin:auto;padding:1rem;color:#172333;background:#fff}
h1,h2{line-height:1.25} .table{overflow-x:auto} table{width:100%;border-collapse:collapse;margin:0 0 1rem}
th,td{border-bottom:1px solid #abb7c4;padding:.35rem .6rem;text-align:left;vertical-align:top;overflow-wrap:anywhere}
th{background:#edf2f8} caption{text-align:left;font-weight:700;padding:.5rem 0}
.chart{border:1px solid #77899c;border-radius:.35rem;margin:1rem 0;padding:.8rem}
.chart figcaption,.chart-case{font-weight:700}
.chart p{margin:.45rem 0}
.chart-scale{display:flex;justify-content:space-between;gap:.5rem;border-bottom:2px solid #77899c}
.chart dl{margin:.65rem 0}.chart dt{margin-top:.6rem}
.chart dd{margin:0 0 .35rem}.chart-label{display:flex;justify-content:space-between;flex-wrap:wrap;gap:0 .5rem}
.chart-label span{overflow-wrap:anywhere}.chart-track{display:block;background:#e6edf4;border-left:2px solid #586b7d}
.chart-bar{display:block;height:.65rem;background:#174973}
.chart-series-1{background:#8b370a}"""


def data(root, name):
    path = root / name
    try:
        with path.open("rb") as stream:
            raw = stream.read(MAX_JSON + 1)
        if len(raw) <= MAX_JSON:
            parsed = json.loads(raw)
            if isinstance(parsed, dict):
                return parsed
    except (OSError, ValueError, RecursionError):
        pass
    return {}


def mapping(value):
    return value if isinstance(value, dict) else {}


def sequence(value, limit):
    return value[:limit] if isinstance(value, list) else []


def number(value):
    if type(value) in (int, float) and 0 <= value <= 1e18 and math.isfinite(value):
        return value
    return None


def display(value):
    if value is None or type(value) not in (str, int, float, bool):
        return "Not observed"
    return " ".join(str(value).split())[:220]


def decimal(value, factor=1):
    value = number(value)
    return f"{value / factor:,.3f}" if value is not None else "Not observed"


def count(value):
    value = number(value)
    return f"{value:,.0f}" if value is not None else "Not observed"


def delta(old, new):
    old, new = number(old), number(new)
    if old is None or new is None:
        return "Not observed"
    if old == 0:
        return "Not applicable (baseline is zero)"
    return f"{(new - old) / old * 100:+.2f}%"


def observed_equal(old, new, names):
    return all(type(old.get(name)) in (int, str) and old[name] not in ("", "unknown", "not supplied")
               and type(old[name]) is type(new.get(name)) and old[name] == new[name] for name in names)


def pinned_catalog(report, key):
    rows = sequence(mapping(report.get("catalog")).get(key), 20)
    result = {}
    for row in map(mapping, rows):
        path, digest = row.get("path"), row.get("sha256")
        if not isinstance(path, str) or not isinstance(digest, str) or not SHA256.fullmatch(digest) or path in result:
            return {}
        result[path] = digest
    return result


def performance_eligible(old, new, past, current, kind):
    old_bench, new_bench = mapping(old.get("benchmarks")), mapping(new.get("benchmarks"))
    old_run, new_run = mapping(old.get("checkout")), mapping(new.get("checkout"))
    if old.get("mode") != "full" or new.get("mode") != "full":
        return False, "Both inputs must be full runs."
    if old_bench.get("status") != "MEASURED" or new_bench.get("status") != "MEASURED":
        return False, "Both benchmarks must have completed successfully."
    if any(x.get("status") != "PASS" for x in (old_run, new_run)):
        return False, "Both checkouts must be verified."
    if not observed_equal(mapping(old_run.get("runner")), mapping(new_run.get("runner")),
                          ("RUNNER_OS", "RUNNER_ARCH", "ImageOS", "ImageVersion")):
        return False, "Required runner metadata is missing or different."
    if not observed_equal(old_bench, new_bench, ("rustc",)):
        return False, "Rust compiler identity is missing or different."
    k = "ring_hot_path" if kind == "ring" else "dictionary_benchmark"
    pins = pinned_catalog(old, k)
    if not pins or pins != pinned_catalog(new, k):
        return False, "Benchmark source or workload script identities are missing or different."
    p, c = mapping(past.get(kind)), mapping(current.get(kind))
    if not observed_equal(p, c, ("scope",)):
        return False, "Measurement scope is missing or different."
    if kind == "ring":
        a, b = mapping(p.get("conditions")), mapping(c.get("conditions"))
        if set(a) != set(RING) or set(b) != set(RING):
            return False, "Either input has incomplete ring workload coverage."
        for name in RING:
            keys = ("produced", "capacity") if name == RING[-1] else ("samples", "readers")
            if not observed_equal(mapping(a[name]), mapping(b[name]), keys):
                return False, "Ring workload sizes or reader counts changed."
    else:
        if not observed_equal(p, c, DICT_INPUTS):
            return False, "Dictionary inputs, seeds, or batch counts changed."
        levels = lambda d: [mapping(x).get("level") for x in sequence(d.get("levels"), 4)]
        if levels(p) != [1, 2, 3] or levels(c) != [1, 2, 3] or any(
            type(mapping(row).get("verified_batches")) is not int or mapping(row)["verified_batches"] != doc.get("holdout_batches")
            for doc in (p, c) for row in doc["levels"]
        ):
            return False, "Either input has incomplete dictionary verification."
    return True, "Same mode, runner image, compiler, scope, benchmark sources, and input shape. Observed difference, not a regression verdict; the image does not establish identical CPU models or host load."


def stage(status):
    item = mapping(status)
    reason = display(item.get("reason"))
    if reason == "Not observed":
        reason = "Not recorded by this artifact"
    return display(item.get("state", item.get("status"))), reason


def complete_findings(scan):
    if scan.get("status") not in ("FINDINGS", "NO_FINDINGS") or type(scan.get("findings_omitted")) is not int or scan["findings_omitted"] != 0:
        return None
    vuln, warning = (scan.get(key) for key in ("vulnerability_count", "warning_count"))
    rows = scan.get("findings")
    if any(type(n) is not int or n < 0 for n in (vuln, warning)) or not isinstance(rows, list):
        return None
    if len(rows) > 50 or len(rows) != vuln + warning or (scan["status"] == "FINDINGS") != bool(rows):
        return None
    findings = set()
    for row in map(mapping, rows):
        kind, package, version, advisory = (row.get(k) for k in ("kind", "package", "version", "advisory_id"))
        if kind not in ("vulnerability", "notice", "unmaintained", "unsound", "yanked"):
            return None
        if not isinstance(package, str) or not re.fullmatch(r"[a-zA-Z0-9_-]{1,128}", package):
            return None
        if not isinstance(version, str) or not re.fullmatch(r"[0-9][a-zA-Z0-9.+-]{0,127}", version):
            return None
        if advisory is None and kind != "vulnerability":
            advisory = ""
        elif not isinstance(advisory, str) or not re.fullmatch(r"RUSTSEC-[0-9]{4}-[0-9]{4,8}", advisory):
            return None
        findings.add((kind, package, version, advisory))
    if len(findings) != len(rows) or sum(item[0] == "vulnerability" for item in findings) != vuln:
        return None
    return findings


def finding_changes(before, current, has_baseline):
    if not has_baseline:
        return None, "No prior trusted scan was selected."
    completed = ("FINDINGS", "NO_FINDINGS")
    if any(x.get("status") not in completed for x in (before, current)):
        return None, "At least one scan did not complete."
    keys = ("tool", "archive_sha256", "advisory_db_commit")
    if not observed_equal(before, current, keys) or any(
        not regex.fullmatch(before[key]) for key, regex in (("archive_sha256", SHA256), ("advisory_db_commit", SHA))
    ):
        return None, "Scanner identity or advisory database differs or is missing; observed counts are not attributed to code changes."
    earlier, latest = complete_findings(before), complete_findings(current)
    if earlier is None or latest is None:
        return None, "At least one scan has an incomplete or inconsistent finding list."
    return (sorted(latest - earlier), sorted(earlier - latest)), None


def by_level(doc):
    return {
        row["level"]: row for row in map(mapping, sequence(mapping(doc.get("dictionary")).get("levels"), 4))
        if type(row.get("level")) is int
    }


def performance_charts(coverage, bench, baseline):
    """Use observed values only and keep per-metric scales separate."""
    charts = []
    measured = mapping(coverage.get("benchmarks"))
    if coverage.get("mode") != "full" or not (measured.get("status") == "MEASURED" or (
        measured.get("status") == "ERROR" and measured.get("partial_artifact") is True
    )):
        return charts

    def add(title, unit, series, cases):
        rows = [(label, tuple(map(number, row))) for label, row in cases]
        rows = [(label, row) for label, row in rows if len(row) == len(series) and None not in row]
        maximum = max((value for _, row in rows for value in row), default=0)
        if rows and maximum > 0:
            charts.append((title, unit, series, rows, maximum))

    ring = mapping(mapping(bench.get("ring")).get("conditions"))
    levels = by_level(bench)
    add("Current ring latency", "ns", ("p95", "p99"), (
        (name, (mapping(ring.get(name)).get("p95_ns"), mapping(ring.get(name)).get("p99_ns")))
        for name in RING[:-1]
    ))
    add("Current ring throughput", "operations/s", ("Current",), (
        (name, (mapping(ring.get(name)).get("operations_per_second"),)) for name in RING[:-1]
    ))
    for fields, title, unit in (
        (("baseline_compressed_bytes", "dict_compressed_bytes"), "Within-run dictionary size", "bytes"),
        (("baseline_compress_ns", "dict_compress_ns"), "Within-run dictionary compression time", "ns"),
    ):
        add(title, unit, ("No dictionary", "With dictionary"), (
            (f"Level {level}", tuple(levels.get(level, {}).get(field) for field in fields)) for level in (1, 2, 3)
        ))

    if baseline:
        old, past, _ = baseline
        pairs = ("AS-IS", "TO-BE")
        if performance_eligible(old, coverage, past, bench, "ring")[0]:
            before = mapping(mapping(past.get("ring")).get("conditions"))
            for field, title, unit in (
                ("p95_ns", "Historical ring p95", "ns"),
                ("p99_ns", "Historical ring p99", "ns"),
                ("operations_per_second", "Historical ring throughput", "operations/s"),
            ):
                add(title, unit, pairs, ((name, (mapping(before[name]).get(field), mapping(ring[name]).get(field)))
                                         for name in RING[:-1]))
        if performance_eligible(old, coverage, past, bench, "dictionary")[0]:
            before = by_level(past)
            for field, title, unit in (
                ("dict_compressed_bytes", "Historical dictionary size (with dictionary)", "bytes"),
                ("dict_compress_ns", "Historical compression time (with dictionary)", "ns"),
            ):
                add(title, unit, pairs, ((f"Level {level}", (before[level].get(field), levels[level].get(field)))
                                         for level in (1, 2, 3)))
    return charts


def compose(coverage, inventory, bench, baseline, baseline_reason, expected_sha):
    sections = []
    def para(title, *body):
        sections.append((title, tuple(body), None))
    def table(title, cols, rows, *body):
        sections.append((title, tuple(body), (cols, rows)))

    old, past, run_id = baseline if baseline else ({}, {}, None)
    here = mapping(coverage.get("checkout"))
    before = mapping(old.get("checkout"))
    runner = lambda row: mapping(row.get("runner"))

    para("Interpretation",
         "AS-IS is an earlier successful trusted main run of the same evidence mode. TO-BE is what this run observed; it is not a forecast.",
         "The baseline lookup considers earlier successful main runs of the same mode. If the verified artifact is missing or unavailable, the current evidence is shown without a baseline.",
         "A completed local measurement or a passing contract is not release authorization.")
    provenance = []
    for label, prior, current in (
        ("Run", run_id, os.environ.get("GITHUB_RUN_ID")),
        ("Checked-out commit", before.get("sha"), here.get("sha")),
        ("Event and mode", f"{display(before.get('event'))} / {display(old.get('mode'))}" if old else None,
         f"{display(here.get('event'))} / {display(coverage.get('mode'))}"),
        ("Checkout state", before.get("status"), here.get("status")),
        ("Runner OS / arch", f"{display(runner(before).get('RUNNER_OS'))} / {display(runner(before).get('RUNNER_ARCH'))}" if old else None,
         f"{display(runner(here).get('RUNNER_OS'))} / {display(runner(here).get('RUNNER_ARCH'))}"),
        ("Runner image", f"{display(runner(before).get('ImageOS'))} / {display(runner(before).get('ImageVersion'))}" if old else None,
         f"{display(runner(here).get('ImageOS'))} / {display(runner(here).get('ImageVersion'))}"),
        ("Rust compiler", mapping(old.get("benchmarks")).get("rustc"), mapping(coverage.get("benchmarks")).get("rustc")),
        ("Cargo.lock SHA-256", before.get("cargo_lock_sha256"), here.get("cargo_lock_sha256")),
        ("Release decision", old.get("release_decision"), coverage.get("release_decision")),
    ):
        provenance.append((label, display(prior), display(current)))
    notes = ["AS-IS baseline selected." if baseline else f"AS-IS unavailable: {baseline_reason}."]
    if expected_sha and SHA.fullmatch(expected_sha) and here.get("sha") != expected_sha:
        notes.append(f"Expected event commit {expected_sha}; the current coverage did not verify it.")
    table("Provenance", ("Field", "AS-IS prior main", "TO-BE current"), provenance, *notes)

    selected = ", ".join(map(display, sequence(coverage.get("selected_stages"), 12))) or "Not recorded"
    table("Stage outcomes", ("Stage", "What the collector checks", "TO-BE status", "Reason", "Phase", "Error type", "Partial data"),
          [(key, STAGE_CHECKS[key], *stage(coverage.get(key)), display(mapping(coverage.get(key)).get("stage")),
            display(mapping(coverage.get(key)).get("error_type")),
            "Retained" if mapping(coverage.get(key)).get("partial_artifact") is True
            and mapping(coverage.get(key)).get("status") == "ERROR" else "—") for key in STAGES],
          f"Selected by this mode: {selected}.",
          "The status is the outcome; the reason explains why. The phase names the operation that was attempted. A retained artifact is not a completed stage.")
    table("How to read evidence statuses", ("Status", "Meaning"), (
        ("PASS / COLLECTED / MEASURED", "The expected local check, inventory, or measurement completed."),
        ("FINDINGS / NO_FINDINGS", "A completed RustSec scan reported advisories, or found none in that snapshot."),
        ("SKIPPED / PENDING / BLOCKED", "Not selected for this mode, not started when the report was saved, or blocked because checkout verification failed."),
        ("ERROR", "The collector attempted the operation but did not complete it or could not use its output."),
        ("PARTIAL / EXTERNAL_REVIEW / NOT_SUPPORTED", "Host-only coverage, a finding or target evidence that needs review, or no implemented support."),
        ("NOT_RUN / Not observed", "Legacy artifacts may record only NOT_RUN; missing fields do not prove that a check was run or passed."),
    ))

    def rows(doc):
        contracts = doc.get("runtime_contract_coverage", doc.get("lab_contract_coverage"))
        for entry in sequence(mapping(contracts).get("rows"), 40):
            item = mapping(entry)
            key = item.get("id")
            if isinstance(key, str) and key.startswith("LAB-EV-"):
                item = {**item, "id": "VELOX-EV-" + key[7:]}
            yield item

    old_rows = {display(item.get("id")): display(item.get("status")) for item in rows(old)}
    table("Runtime specification coverage", ("Contract", "Purpose", "AS-IS status", "TO-BE status", "Reason", "Committed evidence"),
          [(display(item.get("id")), CONTRACT_CHECKS.get(display(item.get("id")), display(item.get("purpose"))),
            old_rows.get(display(item.get("id")), "Not observed"),
            display(item.get("status")), display(item.get("reason")),
            ", ".join(map(display, sequence(item.get("committed_refs"), 8))) or "Not observed") for item in rows(coverage)],
          "HIL is external evidence. The Cargo lockfile inventory is not a product SBOM.")

    scan = mapping(coverage.get("rustsec"))
    earlier_scan = mapping(old.get("rustsec"))
    inv_count = inventory.get("packages")
    table("Dependency observations", ("RustSec field", "AS-IS prior main", "TO-BE current"),
          [(label, fmt(earlier_scan.get(key)), fmt(scan.get(key))) for label, key, fmt in (
              ("Outcome", "status", display), ("Scanner", "tool", display),
              ("Scanner archive SHA-256", "archive_sha256", display),
              ("Advisory DB commit", "advisory_db_commit", display),
              ("Dependencies scanned", "dependency_count", count),
              ("Vulnerabilities", "vulnerability_count", count), ("Warnings", "warning_count", count))],
          f"Current Cargo lock inventory: {len(inv_count) if isinstance(inv_count, list) else 'not observed'} packages.",
          "The inventory lists versions from Cargo.lock, not the packages installed in a built product. The scan count comes from cargo-audit, not from inspecting a running system.",
          "A vulnerability matches a locked package to a known advisory. Warnings flag other conditions such as an unmaintained package; neither type alone establishes target exposure.",
          "The advisory DB commit identifies the snapshot of advisories used by the scanner. A different snapshot can change the count even when Cargo.lock does not change.")
    scan_rows = [mapping(x) for x in sequence(scan.get("findings"), 50)]
    if scan_rows:
        table("Current RustSec findings", ("Kind", "Package", "Version", "Advisory"),
              [tuple(display(x.get(k)) for k in ("kind", "package", "version", "advisory_id")) for x in scan_rows],
              f"Additional findings not listed: {count(scan.get('findings_omitted'))}.")
    changes, reason = finding_changes(earlier_scan, scan, baseline is not None)
    if changes is None:
        para("RustSec finding changes", f"No reliable finding diff. {reason}")
    else:
        added, removed = changes
        notes = [
            f"Newly listed: {len(added)}; no longer listed: {len(removed)}.",
            "Both complete scans used the same pinned scanner and advisory DB. A disappearance is not independent proof of remediation.",
        ]
        if len(added) > 15 or len(removed) > 15:
            notes.append("Listing the first 15 records in each category.")
        if not added and not removed:
            notes.append("No finding changes were observed.")
        table("RustSec finding changes", ("Observation", "Kind", "Package", "Version", "Advisory"),
              [(label, kind, package, version, advisory or "None")
               for label, items in (("Newly listed", added), ("No longer listed", removed))
               for kind, package, version, advisory in items[:15]], *notes)

    ring = mapping(mapping(bench.get("ring")).get("conditions"))
    ring_fmt = lambda row: [count(mapping(row).get(k)) for k in ("samples", "operations_per_second", "p50_ns", "p95_ns", "p99_ns")]
    table("Current ring measurements", ("Condition", "Timed work", "Samples", "Operations/s", "p50 (ns)", "p95 (ns)", "p99 (ns)"),
          [(name, RING_CHECKS[name], *ring_fmt(ring[name])) for name in RING[:-1] if name in ring],
          "One sample is one timed loop iteration. p50, p95, and p99 report the 50th, 95th, and 99th percentile cycle times in nanoseconds.",
          "Operations/s is samples divided by the elapsed time of the full loop. One operation is one cycle, even when it reads from four slots.",
          "All conditions run in one process and one thread. These measurements do not establish cross-process latency, concurrent reader performance, or target timing.")
    if RING[-1] in ring:
        row = mapping(ring[RING[-1]])
        para("Current stalled-reader case", RING_CHECKS[RING[-1]],
             "Produced counts written frames; capacity counts frame slots. Reported overruns count overwritten frames skipped at the first read.",
             "First retained is the oldest readable frame's synthetic zero-based value. It is not a time or byte count. This case checks overwrite behavior, not latency.",
             "; ".join(
            f"{label}: {count(row.get(key))}" for label, key in (
                ("Produced", "produced"), ("Capacity", "capacity"), ("First retained", "first_retained_value"),
                ("Reported overruns", "reported_overruns"))))

    now_levels = by_level(bench)
    within = []
    for level in (1, 2, 3):
        if level not in now_levels:
            continue
        row = now_levels[level]
        raw, enc = row.get("baseline_compressed_bytes"), row.get("dict_compressed_bytes")
        t0, t1 = row.get("baseline_compress_ns"), row.get("dict_compress_ns")
        within.append((level, count(raw), count(enc), delta(raw, enc), decimal(t0, 1e6),
                       decimal(t1, 1e6), delta(t0, t1), count(row.get("verified_batches"))))
    dictionary = mapping(bench.get("dictionary"))
    if dictionary:
        table("Dictionary workload", ("Field", "Value", "How to read it"), [
            ("Dictionary size", f"{count(dictionary.get('dictionary_bytes'))} bytes",
             "Size of the trained dictionary alone. The compressed holdout totals do not add dictionary distribution overhead."),
            ("Training time", f"{decimal(dictionary.get('training_ms'))} ms",
             "Wall time for dictionary training only, after constructing the synthetic training batches."),
            ("Training batches", count(dictionary.get("training_batches")),
             "Synthetic batches used to train the dictionary."),
            ("Holdout batches", count(dictionary.get("holdout_batches")),
             "Separate synthetic batches used to compare both compressors and verify decoding. The dictionary is not trained on these batches."),
            ("Uncompressed input", f"{count(dictionary.get('input_bytes'))} bytes",
             "Total uncompressed payload bytes across the same holdout batches used at each level."),
        ])
    table("Within-run dictionary control", ("Level", "No dict (B)", "With dict (B)", "Bytes Δ", "No dict (ms)",
                                            "With dict (ms)", "Time Δ", "Verified batches"), within,
          "Each row uses one Zstandard compression setting (level 1, 2, or 3). The no-dictionary and with-dictionary paths compress the same holdout batches.",
          "Bytes and time are totals over the holdout, not per-batch averages. Time sums compression-call durations; it excludes compressor setup, training, and decode verification.",
          "Verified batches counts batches whose decoded payload exactly matched the input in both paths.",
          "Smaller output can trade off against longer compression time. This within-run comparison is not historical or a measurement of network savings.")

    if baseline:
        ok_ring, ring_reason = performance_eligible(old, coverage, past, bench, "ring")
        ok_dict, dict_reason = performance_eligible(old, coverage, past, bench, "dictionary")
        comparisons = []
        def compare(label, a, b, k, fmt):
            comparisons.append((label, fmt(a.get(k)), fmt(b.get(k)), delta(a.get(k), b.get(k))))
        if ok_ring:
            earlier = mapping(mapping(past.get("ring")).get("conditions"))
            for name in RING[:-1]:
                for k, unit in (("operations_per_second", "ops/s"), ("p95_ns", "p95 ns"), ("p99_ns", "p99 ns")):
                    compare(f"{name} ({unit})", mapping(earlier[name]), mapping(ring[name]), k, count)
        if ok_dict:
            earlier = by_level(past)
            for level in (1, 2, 3):
                for k, label, fmt in (
                    ("dict_compressed_bytes", "dictionary bytes", count),
                    ("dict_compress_ns", "dictionary wall time (ms)", lambda v: decimal(v, 1e6)),
                ):
                    compare(f"Level {level}: {label}", earlier[level], now_levels[level], k, fmt)
        table("Historical performance comparison", ("Metric", "AS-IS", "TO-BE", "Observed Δ"), comparisons,
              f"Ring: {ring_reason}", f"Dictionary: {dict_reason}",
              "Delta = (TO-BE − AS-IS) / AS-IS. A positive delta means an increase, not necessarily an improvement. A zero baseline does not yield a percentage.")
    else:
        para("Historical performance comparison", "No comparable historical run was selected. No historical delta is reported.")
    return sections


def md_text(raw):
    value = escape(display(raw), quote=False)
    return re.sub(r"([\\|*\x60_\[\]()!#~])", r"\\\1", value)


def charts_html(charts):
    """Render labels as text; only bounded, normalized numbers affect widths."""
    def label(value, unit):
        return f"{value:,d} {unit}" if type(value) is int else f"{value!r} {unit}"

    html = ["<h2>Performance graphs</h2>",
            "<p>Each panel has a separate zero-based scale and exact value labels. Bar length shows magnitude, not improvement. "
            "The evidence tables provide a text alternative. Missing, non-finite and all-zero series are not plotted.</p>"]
    for i, (title, unit, series, rows, maximum) in enumerate(charts):
        html += [f'<figure class="chart" aria-labelledby="graph-title-{i}" aria-describedby="graph-scale-{i}">',
                 f'<figcaption id="graph-title-{i}">{escape(title)}</figcaption>',
                 f'<p class="chart-scale" id="graph-scale-{i}"><span>0 {escape(unit)}</span>'
                 f'<span>{escape(label(maximum, unit))}</span></p>', "<dl>"]
        for case, observed in rows:
            html.append(f'<dt class="chart-case">{escape(case)}</dt>')
            for index, (name, value) in enumerate(zip(series, observed, strict=True)):
                normalized = min(100.0, max(0.0, value / maximum * 100))
                html.append(f'<dd><span class="chart-label"><span>{escape(name)}</span>'
                            f'<span>{escape(label(value, unit))}</span></span>'
                            f'<span class="chart-track" aria-hidden="true"><span class="chart-bar chart-series-{index}" '
                            f'style="width:{normalized:.4f}%"></span></span></dd>')
        html.append("</dl></figure>")
    return html


def write_report(root, sections, charts=()):
    md = ["# Evidence CI report", ""]
    html = ['<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">',
            "<title>Evidence CI report</title>", f"<style>{CSS}</style></head><body><main><h1>Evidence CI report</h1>"]
    enc = lambda value: escape(display(value))
    for title, body, tab in sections:
        md += [f"## {md_text(title)}", ""]
        html.append(f"<h2>{enc(title)}</h2>")
        for paragraph in body:
            md += [md_text(paragraph), ""]
            html.append(f"<p>{enc(paragraph)}</p>")
        if not tab:
            continue
        cols, rows = tab
        if not rows:
            md += ["No records available.", ""]
            html.append("<p>No records available.</p>")
            continue
        md += ["| " + " | ".join(map(md_text, cols)) + " |", "| " + " | ".join("---" for _ in cols) + " |"]
        html.append('<div class="table" role="region" tabindex="0" aria-label="' + enc(title) + '"><table>')
        html.append("<thead><tr>" + "".join(f'<th scope="col">{enc(c)}</th>' for c in cols) + "</tr></thead><tbody>")
        for row in rows:
            md.append("| " + " | ".join(map(md_text, row)) + " |")
            html.append("<tr>" + "".join(f"<td>{enc(c)}</td>" for c in row) + "</tr>")
        md.append("")
        html.append("</tbody></table></div>")
    if charts:
        md += ["## Performance graphs", "", "Open report.html to see graphs. The tables above contain the same observed measurements.", ""]
        html.extend(charts_html(charts))
    html.append("</main></body></html>")
    for name, content in (("report.md", "\n".join(md)), ("report.html", "\n".join(html) + "\n")):
        raw = content.encode("utf-8")
        if len(raw) > MAX_REPORT:
            raise ValueError("Report exceeds the size cap")
        temp = root / f".{name}.tmp"
        temp.write_bytes(raw)
        temp.replace(root / name)


def main(root):
    root.mkdir(parents=True, exist_ok=True)
    current, inv, bench = (data(root, name) for name in ("coverage.json", "cargo-inventory.json", "benchmarks.json"))
    expected = os.environ.get("GITHUB_SHA", "")
    checkout = mapping(current.get("checkout"))
    if expected and checkout.get("sha") not in (None, expected):
        current = {}
        checkout = {}
    verified = checkout.get("status") == "PASS" and isinstance(checkout.get("sha"), str) and SHA.fullmatch(checkout["sha"])
    if not verified:
        inv, bench = {}, {}
    baseline, reason = acquire(current.get("mode") if verified else None, expected)
    write_report(root, compose(current, inv, bench, baseline, reason, expected),
                 performance_charts(current, bench, baseline))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: render_evidence_report.py EVIDENCE_DIRECTORY")
    main(Path(sys.argv[1]))
