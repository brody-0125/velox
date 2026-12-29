# Verify time and retained traces in the local runtime

English / [한국어](time-retention.ko.md)

Use this procedure to check when a synthetic trace may leave a process and
which batches survived a collector restart. Keep the release decision on
HOLD. Each path uses a separate receiver and a separate set of probes.

| Path | Confirmation at the sender | Independent check |
| --- | --- | --- |
| Rust exporter to the reference receiver | Exact `commit-v1` receipt over mutual TLS (mTLS) | Compare a closed backup with the sender journal |
| OpenTelemetry Collector to a test backend | Count HTTP 200 responses for the outage experiment | Recover the persistent queue and compare all normalized spans with the generated inputs |
| Direct OTLP to Jaeger with Badger | Count HTTP 200 responses from the local test instance | Query both groups of synthetic traces before and after expiry and restart |
| Restored Collector queue to Jaeger with Badger | Count admission at the Collector while Jaeger is absent | Query the same trace IDs after restoration, at the event age limit and across the storage window |

## Decide whether to send

The host adapter uses a protected Unix socket and local
[chrony reports](https://chrony-project.org/doc/4.8/chronyc.html). Network
Time Security (NTS) authenticates time exchanges. Accuracy still depends on
the sources, the path and the host. The following limits define the Linux
test policy.

| Check | Required evidence |
| --- | --- |
| Selection | One selected NTP server and at most seven combined servers. Check address, stratum, NTS mode, packet authentication, leap state and packet tests. Compare both snapshots of the selection, reference timestamp and socket identity. |
| Freshness | Every contributor must have the low bit of its octal reach register set. Bound the last good sample age by adding one second to the whole-second `LastRx` reading and including the query interval. Reject if any age or the tracking reference exceeds 300 seconds, including elapsed time at use. |
| Error | Take the larger of the tracking estimate and the worst contributing sample estimate. Add the query interval and 3 ns of decimal rounding allowance. Include observed clock drift and the span offset discrepancy at admission. Reject totals above 50 ms. |
| Continuity | Limit the query to 100 ms and the lifetime of each completed measurement to 250 ms. Reject a discrepancy above 2 ms between wall and boot time or between boot and active monotonic time. |

The tracking estimate adds absolute system correction, half the root delay
rounded up and root dispersion. Each source estimate adds the absolute
adjusted offset and that sample's root distance. Use the worse reading at
each end of the query. A poll can fail before chrony deselects the source.
The adapter withholds UTC on the first observed missed poll, including
while a new reply is still pending. It cannot detect an outage before
the reports reflect it. No source address, socket identity or absolute time
appears in the diagnostic JSON.

Create checked spans with `process_host_span`. If the clock check fails
when the exporter validates the completed envelope, it discards that
envelope and returns a boot-relative `LocalOnly` audit without UTC.
Persist that outcome locally. A later reading cannot upgrade it. Other
guard errors still propagate. Choose one of the following calls on
`ResilientOtlpHttpSink`.

- `send_with_time` checks the supplied measurement before staging and
  immediately before executing HTTP. If storage takes too long, the
  authorization expires.
- `send_with_time_recheck` first requires a valid measurement and checked
  events. After the durable write it queries chrony again on the Tokio
  blocking pool. It checks both readings, even on loopback. The socket,
  selected address and contributing addresses and strata must match.
  The reference timestamp cannot go backwards. The two readings and the
  final check must fit within 3 seconds of the initial reading. The sum of
  the observed wall/boot discrepancies must fit both 2 ms and the remaining
  50 ms budget after the larger error estimate. Each measurement still
  expires after 250 ms. This checks continuity at the observation points.
  It cannot exclude a transient change that reversed between them.

The standard policy can accept one qualified source. To require two
contributors, filter the actual measurement with
`host_clock::measure().filter(|c| c.has_minimum_contributors(2))`.
Pass that filtered evidence to `process_host_span` and use the same
evidence for the remeasurement path. A separate earlier diagnostic can
see a different contributor set. The count includes selected and combined
sources only. It supplies no time authorization by itself. Every clock
check still applies. A source change during staging invalidates the
remeasurement.

A missing, stale or inconsistent second reading never starts a request.
The sender atomically marks the original complete batch `clock-expired`.
The duplicate barrier stays in place. A crash or write failure during that
transition can leave `delivery-unknown`. Inspect the actual journal before
taking action. Upgrade [journal readers](../crates/delivery/velox-spool/examples/reconcile_http.rs)
before enabling new writers. Older readers reject the new state.

## Verify a commit receipt

`new_committing_otlp` selects the extension for an mTLS OTLP/HTTP JSON
endpoint. The request carries `X-Velox-Receipt: commit-v1` and the existing
`Idempotency-Key`. Ordinary endpoints retain the [standard receipt
policy](guarded-egress.md#eg-05-interpreting-the-response).

The [reference receiver](../scripts/time_retention_replay.py) accepts only
the pinned client certificate and the canonical two-span `retention_probe`
fixture. It reconstructs the ordered delivery ID from the checked envelopes
and rejects different bytes or a different client for a stored ID. Use a
new ID for each distinct observation. A repeat of the same ID, bytes and
client returns the original receipt, including when the archive is full.

The receiver uses one writer, SQLite rollback journaling in `DELETE` mode
and [`synchronous=EXTRA`](https://www.sqlite.org/pragma.html#pragma_synchronous).
It commits the body, ID, client certificate digest, sequence and chain
digest together before responding. Each chain entry covers the preceding
digest, client digest and receipt fields apart from the new chain digest.
The [storage module](../scripts/retention_store.py) contains the exact encoding.

The sender requires a single HTTP 200 JSON response with exactly one
`veloxCommit` object. Keys use sorted compact JSON. The object carries
`version` 1, a positive `sequence`, `chainSha256`, `deliveryId`, `count`,
`wireSha256` and `endpointSha256`. All digests are lowercase SHA-256 hex.
A missing or mismatched binding leaves the attempt unresolved. A successful
check records the response digest and returns `AcceptedByHttpEndpoint`.
The sender cannot verify the remote chain from a response alone.

### Restore and reconcile

Keep the store under a protected parent on a persistent Linux filesystem.
The receiver requires an owner-only directory (0700), single-link regular
files (0600) and an exclusive directory lock. The limits are 64 KiB per
body, 16,384 batches, 32 MiB of request bodies and 64 MiB for the database.
Budget additional space for journals and snapshots. Whichever limit is
reached first stops new writes. The separate sender limit remains 4,096
HTTP entries per class. Monitor both limits and archive before either fills.
The runtime never deletes rows based on a timestamp.

1. Stop writers. Save the sender inventory with `reconcile_http` in a closed
   regular file with one link, up to 8 MiB. The verifier rejects streams,
   symlinks and oversized inventories. Preserve
   the last verified sequence and chain digest separately from the active
   receiver.
2. Use `Archive.snapshot` to create a new backup. Record the resulting
   file SHA-256 in a separately protected location. For a new receiver
   directory use `restore_snapshot`, which checks the digest before and
   after copying. Reopen with the saved checkpoint to detect a truncated
   or older prefix. A pin supplied together with an untrusted file cannot
   establish its origin.
3. Compare all batches with the paused sender. Reloaded records must match
   the delivery ID, endpoint, wire digest, count and any accepted response
   digest. An interrupted write, missing accepted batch, duplicate ID,
   receiver-only row or unexpected receipt fails the check.

| Sender state | Receiver result | Action |
| --- | --- | --- |
| `clock-expired` | Absent | Keep the checked source. A matching receiver row is inconsistent. |
| `delivery-unknown` | Present or absent | Record the two counts separately. Keep the journal and investigate without replay. |
| `http-accepted` | Matching stored batch and receipt | Record the verified backup checkpoint. Keep duplicate detection through the review period. |

## Run the Linux fault tests

Use an isolated Linux amd64 machine with root privileges, a native Linux
filesystem, the repository's locked Rust dependencies, Python 3.11 or later,
SQLite 3.37 or later, OpenSSL 3, iproute2, util-linux, strace and NTS-enabled
chrony. The tested chrony version is 4.8 with the `_chrony` service account.
Use new output directories. The example directories under `replay-output-*`
are excluded from Git and the Docker build context. Keep any other output
outside both. Run from a trusted checkout.

```bash
cargo fetch --locked
scripts/test-time-retention.sh ./replay-output-faults
```

The wrapper creates private network, mount and PID namespaces. It mounts
a private `/run` and a separate 96 KiB filesystem for the full-disk test.
The default tests use only loopback. Addresses in `192.0.2.0/24` on
that interface exercise the nonlocal Rust checks. The one-way delay test
adds a private bridge and three virtual Ethernet pairs. Both chrony processes use
[`-x`](https://chrony-project.org/doc/4.8/chronyd.html) with system-clock
control disabled. The wrapper drops clock control, network administration
and mount privileges for both time endpoints. Only the isolated bridge
supervisor retains administration privileges to set up the links and read
queue counters. The emulated reference and the client share the host clock.
The default combined-source test uses two addresses of the same server.

Inspect `report.json`. The tests cover an untrusted CA, plain NTP, a mixed
pair, a fully authenticated pair, an 80 ms correction, loss and reacquisition.
A 350 ms delay on completion of the sender's first `fsync` exercises both
authorization paths. A separate run stops the private chrony client during
staging. Collector failures occur before commit, after commit before reply
and after commit with an ordinary success body.

For the final fault snapshot, the following check should return 2 because
the test deliberately leaves unresolved attempts. This local example reads
the digest from the test report. Use an independently preserved digest for
a real review.

```bash
run=./replay-output-faults
pin=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["faults"]["restored"]["snapshot_sha256"])' "$run/report.json")
python3 scripts/retention_store.py "$run/late" --sha256 "$pin" --journal "$run/late.json"
```

Exit 0 means a consistent inventory with no unknown attempts. Exit 1 signals
a failed integrity or reconciliation check. Exit 2 preserves unresolved
attempts even if the receiver contains their bytes. None authorizes deployment.

### Pause one contributing server

```bash
scripts/test-time-retention.sh ./replay-output-pair --pause-sources
```

The [two-server test](../scripts/clock_sources_probe.py) uses a separate
chrony process and certificate authority for each server. The private
client requires two selectable sources. Both servers still use the same
host clock. See the [chrony configuration reference](https://chrony-project.org/doc/4.8/chrony.conf.html)
for address binding and certificate sets.

The paired sender first receives a single authenticated source within
budget. It must keep that probe local. With both contributors present,
the test pauses the combined source first and the selected source next.
Each pause lasts at least 12 seconds. Count a missed poll only when both
source roles stay unchanged across the read, the paused source has the
same even reach value and the other server has a recent reply. During
such an interval UTC must stay withheld and the test probe must remain
local. A reading can still qualify before a missed poll appears. Expect
one initial receipt, one after each recovery and no unresolved deliveries.

### Check recovery after a longer outage

Use distinct output directories for the two recovery policies.

```bash
scripts/test-time-retention.sh ./replay-output-wait --recover-sources wait
scripts/test-time-retention.sh ./replay-output-restart --recover-sources restart
```

Each [recovery run](../scripts/clock_recovery_probe.py) pauses both private
servers for six minutes. One resumes for a minute before the other.
The test samples on both sides of 300 seconds and requires all 27 probes
to stay local. A source can lose selection well before the age limit.
The receiver then resumes from a checked copy in a new directory.

`wait` keeps the existing client. `restart` replaces only the test client
inside the private namespace. Both modes allow up to 120 seconds to observe
two authenticated contributors together. If that condition remains unmet,
the test publishes the unchanged inventory and exits 2. Examine
`readings.jsonl`, `recovery.jsonl` and `report.json`. Check
`recovery.pair_confirmed` to distinguish this outcome from invalid arguments.
An unexpected failure can prevent publication of the final report.

After recovery the test delays one storage operation by 3,350 ms. That
batch must stay on the sender even with a fresh clock reading. A separate
probe with 350 ms of delay must reach the restored receiver. The final
backup must match both receipts. These commands do not restart the host
daemon or provide an automatic recovery policy for deployed equipment.

### Add delay to the private loopback interface

On Linux with `tc` and [netem](https://man7.org/linux/man-pages/man8/tc-netem.8.html),
run each setting in a fresh namespace. The wrapper sets up the queueing
discipline on the private loopback interface before it drops privileges.

```bash
scripts/test-time-retention.sh ./replay-output-low --delay-ms 5
scripts/test-time-retention.sh ./replay-output-high --delay-ms 75
```

Each case records 60 samples, starting with an authenticated recent poll.
At 5 ms, require at least one usable reading and one confirmed delivery.
At 75 ms, require estimates above budget for every authenticated recent poll,
zero usable readings and a local-only probe. Check the measured fields in
`samples.jsonl` and the stored count in `report.json`. The configured delay
describes the loopback queue. Use the chrony reports for the observed delay.

### Delay one direction between the time endpoints

To test path asymmetry, use a private bridge between the client, a UDP relay
and the server in three network namespaces. The Linux kernel must support bridges, veth pairs,
[PRIO](https://man7.org/linux/man-pages/man8/tc-prio.8.html),
[flower](https://man7.org/linux/man-pages/man8/tc-flower.8.html) and
netem. The setup process creates the namespaces under the private `/run`.
Neither endpoint can administer the network or change the clock.

```bash
scripts/test-time-retention.sh ./replay-output-request-low --delay-ms 5 request
scripts/test-time-retention.sh ./replay-output-request-high --delay-ms 75 request
scripts/test-time-retention.sh ./replay-output-reply-low --delay-ms 5 reply
scripts/test-time-retention.sh ./replay-output-reply-high --delay-ms 75 reply
```

Only the chosen direction of UDP time traffic crosses the delayed queue.
NTS key exchange stays direct. The server advertises the relay address for
time packets. The relay forwards each datagram unchanged to its fixed peer.
Netem acts before the relay reads the datagram, so the receiving clock sees
a fresh packet timestamp after the delay. Telemetry stays local. A queue on
the endpoint itself can precede the [kernel transmit timestamp](https://docs.kernel.org/networking/timestamping.html).
Check both the queue counters and the path the clock actually observed.
Require delayed packets, zero queue drops and a median root delay of at
least 90% of the configured delay among authenticated recent polls.
This is a fixture check. The same 50 ms admission limit applies throughout.
The endpoints still share a host clock.

## Separate elapsed time from event timestamps

```bash
scripts/test-time-retention.sh ./replay-output-soak --soak-seconds 72000
scripts/test-time-retention.sh ./replay-output-single --soak-single-seconds 72000
python3 -I scripts/retention_calendar.py ./replay-output-calendar
```

The first two commands each observe 20 hours of monotonic time. The first
requests a new measurement before HTTP. The second uses the original reading
for both checks. Both start with a confirmed transfer and then sample once
per minute. Each hour, the harness stops the receiver, reopens the database,
verifies a backup copy and compares the sender ledger. After 10 hours it
restores the verified backup into a fresh directory and continues there.
At the end it verifies the first backup again.

Inspect `samples.jsonl`, `report.json` and the checkpoint inventories. Count
the initial transfer separately from scheduled samples. Check the longest
process duration, observations over 12 seconds, skipped slots, time-based
denials and uncertain HTTP outcomes. A 120-second supervisor deadline allows
for slow storage during both delayed writes and soaks. The sender still enforces
its original clock limits and 3-second HTTP timeout. A failed supervised
probe stops the run and leaves `interrupted.json` if the marker can be written.
Preserve both stores and reconcile the actual records before further action.
Treat an incomplete run separately. Never retry the same staged delivery.

### Verify the complete history offline

Stop the writers before capturing a digest. On the trusted lab machine
run the following command for each completed test. Use `single` with
`replay-output-single` and `recheck` with `replay-output-soak`.

```bash
python3 -I scripts/verify_retention_history.py ./replay-output-soak \
    --seconds 72000 --policy recheck --capture
```

Store `history_sha256` separately. The digest covers the report with all
backup hashes, the samples and each sender inventory. For a later audit,
use the saved digest in `HISTORY_PIN`. Preserve directory and file modes
when copying the closed files to a private Linux filesystem.

```bash
python3 -I scripts/verify_retention_history.py ./replay-output-soak \
    --seconds 72000 --policy recheck --sha256 "$HISTORY_PIN"
```

The [history verifier](../scripts/verify_retention_history.py) checks each
backup and receipt, the order of receiver records and continuity of the
sender entries. It matches the synthetic trace sequence to each observation.
The initial probe uses IDs 0 through 9. Timed probes start at 100 and
advance once per actual sample, even when a sample stays local. Skipping a
scheduled slot does not consume a probe number.

Inspect `unconfirmed_samples` when a response is missing. Each entry lists
the probe number, scheduled elapsed seconds and whether the verified backup
contains its two spans. Presence requires a matching sender binding. Absence
refers only to the checked archive. Neither result authorizes a replay or
changes the sender's receipt state.

The verifier also recomputes the initial error estimate and checks
the recorded admission limits on staged attempts. The redacted diagnostics
cannot reconstruct the sender's private source identities or its final
live clock check. The verifier compares observation times and decisions
with each checkpoint and the final totals. Exit 1 rejects incomplete
or inconsistent evidence. Exit 2 preserves unresolved deliveries. Exit 0
means all checks passed. Only a comparison with a supplied digest sets
`checked_against_pin` to true. A fresh digest cannot authenticate earlier
files. The verifier never retries a delivery or modifies a backup.

### Replay a synthetic calendar

The `retention_calendar.py` command writes 16,384 deterministic fixtures marked one hour
apart starting on 1 January 2028. It restores a copy at day 180, verifies
the original receipt at each checkpoint and exercises refusal at capacity.
The final event label is 16,383 hours after the first. The command leaves
the system clock untouched. `calendar.json` records the actual runtime.
Verify the final backup with `--verify-sha256` and its saved pin.

## Restart a real Collector during an outage

With a local Linux amd64 Docker engine, fetch the two pinned images and run
the [Collector test](../scripts/test_otel_recovery.py). Omit `--pull` for a
fully local run with both images already present.

```bash
python3 -I scripts/test_otel_recovery.py --pull
python3 -I scripts/test_otel_recovery.py --hold-seconds 64800
```

The [test configuration](../deploy/otel/retention-replay.yaml) uses Collector
Contrib 0.132.0, mTLS on both hops and a 128-request
[persistent sending queue](https://github.com/open-telemetry/opentelemetry-collector/blob/v0.132.0/exporter/exporterhelper/README.md#persistent-queue)
with [file synchronization](https://github.com/open-telemetry/opentelemetry-collector-contrib/blob/v0.132.0/extension/storage/filestorage/README.md).
The two processes share an isolated Docker network namespace with no
uplink. The receiver first returns HTTP 503. After killing the Collector,
the test records the size and SHA-256 inventory of the closed queue. It
checks the digest again before copying to an empty volume, synchronizes the
copy and verifies its bytes before starting a new Collector there. The
queue copy excludes TLS credentials. The backend also returns 503 once
after a commit to exercise duplicate detection. Test volumes and containers
are removed on completion.

The first command runs the short CI case. The second adds nine hours of
retries and nine hours with the Collector stopped. The test checks the
backend refusal counter every hour. It must advance during the outage and
remain unchanged during offline storage. Compare the active and boot time
deltas from the Linux guest with the requested intervals. The original and
replacement volumes use the same Docker storage. This procedure exercises
recovery from a process crash on one host.

This experiment counts ingress HTTP responses, including an empty
`partialSuccess` object. The Rust receipt policy continues to reject that
object. The Collector re-encodes OTLP. The backend normalizes the omitted
empty status message and checks all generated content before committing it.
This path does not carry the custom Rust commit receipt back through the
Collector. Persistent queue retries occur inside the Collector only.

## Check the Jaeger query window

Use [the separate test](../scripts/test_jaeger_retention.py) to observe
the lifetime of traces in the same Jaeger version as the Compose example.
This test uses [Badger on a private volume](https://www.jaegertracing.io/docs/1.76/deployment/#badger---local-storage).
It submits synthetic OTLP directly over plaintext loopback in a Docker
network namespace with no uplink or published ports. All generated time
and trust attributes are fixtures. The time gate and mTLS checks run
separately. Leave the Compose services and production routes unchanged.

```bash
python3 -I scripts/test_jaeger_retention.py --pull
python3 -I scripts/test_jaeger_retention.py --ttl-seconds 57600
```

The first command sets a 180-second time to live (TTL). The second sets
16 hours. The test submits 32 traces, kills Jaeger and checks the same IDs
after restarting on the original volume. Halfway through the interval, it
adds another 32 traces. Inspect `checks` for the elapsed active, boot and
wall times, the ages of the synthetic events and both visible counts.
Before expiry expect 32 and 32. After expiry and a second restart expect
0 and 32. Each visible trace must retain both span IDs, start times,
durations, service name, operation and the three Velox attributes.

The test pins the version because it uses Jaeger's
[internal query interface](https://www.jaegertracing.io/docs/1.76/architecture/apis/#http-json-internal).
A missing query result shows a change in visibility. Physical deletion,
retention in backups and legal hold enforcement require separate evidence.

## Query traces after a delayed queue restore

Use [the combined test](../scripts/test_collector_jaeger.py) to distinguish
elapsed time in the Collector queue from time in query storage. Use the same
three pinned Linux amd64 images as the preceding tests. Add `--pull` to fetch missing
images before the isolated test. The default uses local images. It publishes no ports and uses separate mTLS
credentials at Collector ingress and Jaeger ingress. Only the isolated
fixture queries the loopback HTTP API. All time fields are synthetic.

```bash
python3 -I scripts/test_collector_jaeger.py --pull
python3 -I scripts/test_collector_jaeger.py --hold-seconds 14400 --ttl-seconds 43200
```

The default holds the stopped queue for one minute with a three-minute
Badger TTL. The longer command uses a four-hour hold and a twelve-hour TTL.
Allow the sum of both intervals plus time for startup, checks and restarts.
The queue must stay offline for at least 60 seconds and at most a third
of the TTL. The maximum test TTL is 18 hours. Capture standard output and
the progress log separately. Save the queue hash from the log at shutdown.

1. Admit 32 synthetic traces while the backend is absent. Observe a refused
   connection, kill the Collector and hash the closed queue. Copy the queue
   to a fresh volume after the hold. Check the digest before and after copying.
2. Confirm that none of the 32 IDs is visible before starting the replacement
   Collector. Check both spans of every trace after drain and again after
   killing and restarting Jaeger. These queries bound the first storage time.
3. Send 32 more traces through the live Collector. Observe both groups
   before the first event timestamp reaches the TTL. Record visibility
   again after it crosses the TTL while the oldest possible stored copy
   is still younger. Keep the actual result for that interval.
4. After a full TTL from the first confirmed drain, require the first group
   to be absent and the newer group to remain intact. Repeat after another
   forced restart. Compare active, boot and wall times in `checks`.

The test uses the Compose example's Jaeger 1.76.0 for compatibility.
[Jaeger v1 support ended on 31 December 2025](https://github.com/jaegertracing/jaeger/issues/6321).
Keep it isolated. Before field use, select a supported deployment and repeat
the tests against its storage and deletion policies. Set an explicit limit
on queue residence if the retention requirement starts at event creation.

## Evidence still needed for release

Verify the target clock against an independent calibrated source, including
suspend, drift and real network delay. Establish the operational retention
period, storage quota, access policy, independent checkpoint custody,
recovery objectives and deletion policy. Test power loss and disaster
recovery on the actual storage and receiver. Local copies share a failure
domain. Neither experiment demonstrates a field retention period, external
immutability or exactly-once transport. Vehicle tests, hardware-in-the-loop
validation, independent review and release authority remain outstanding.
