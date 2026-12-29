# Linux observation boundaries and recovery

English / [한국어](software-boundaries.ko.md)

Use this profile for synthetic, finite observations. The vehicle-control
surface remains empty. All time and size limits below are test defaults.

| Boundary | Enforcement | Verification |
| --- | --- | --- |
| Origin | The supervisor binds a UID, GID, process handle and one role per child. Each datagram carries kernel credentials and an increasing sequence. | `peer_gate::kernel_credentials_and_durable_audit` integration test |
| Shared data | The finite collector seals both the header and frames before handoff. Each observer has a private cursor. | `same_uid_observer_cannot_modify_header_payload_or_length` and `verify_replay_outputs.py` |
| Time | The host checks the local synchronization daemon, contributors, measurement age and uncertainty. | `host_clock` tests and `clock_evidence` example |
| Transfer | Check the complete envelope, the original flush, the transport and the host clock before remote delivery. | `remote_policy`, `preflight` and native loopback tests |
| Recovery | Stage a complete transaction, record the exact receipt digest, and expose attempts for inspection after interruption. | `delivery`, killed-writer and killed-sender tests |
| Review | Bind the binary inventory, offline replay and Git revision to an image ID. | [Image evidence](image-evidence.md) |

## Choose the process boundary

For finite replay use `scripts/run-local-replay.sh` or the AOT container.
The supervisor writes a bounded, anonymous [memfd](https://man7.org/linux/man-pages/man2/memfd_create.2.html).
It requires the [write, grow, shrink and seal restrictions](https://man7.org/linux/man-pages/man2/F_ADD_SEALS.2const.html),
reads back the bytes against its validated frames and passes the descriptor to
five fixed sibling executables. Readers verify seals, magic, count, length,
sequence, frame validity and the absence of UTC trust. Positional reads leave
other cursors untouched. A seal failure stops startup. The maximum is 262,144
frames. Protect the supervisor, executable directory and output directory.

The [named POSIX ring](posix-payload-permissions.md) remains a separate test
interface for leases, live writes, overwrite counters and recovery. A process
sharing its owner's OS credentials can reopen that named object. Never use
that interface as a privilege boundary. Sealing protects the contents of an
already published finite snapshot. It does not authenticate an arbitrary
descriptor supplied to a manually started reader or prevent process tracing.

For an actual local caller boundary, bind a Unix datagram socket in a protected
directory, start the expected child processes paused, and provision each with
`PeerGrant::child`. Call `PeerGate::open` with an exclusive persistent audit
queue before releasing the children. Use `Request::send` on the connected
client socket. The first eight bytes are a nonzero increasing big-endian
sequence. A one-byte operation selects registration or lookup. A guarded
`VLT1` packet selects publication. No field accepts a caller identity.

`serve_next` checks [SCM_CREDENTIALS](https://man7.org/linux/man-pages/man7/unix.7.html)
and the [live pidfd](https://man7.org/linux/man-pages/man2/pidfd_open.2.html),
refuses malformed or repeated requests, and applies the existing service
role matrix. The sequence is local to one grant. Recreate the gate when
replacing a process. A compromised authorized child, privileged kernel
credentials, or execution of a different program within that child remain
supervisor concerns. The [in-process test interface](local-service-access.md)
still accepts synthetic identities for direct tests.

## Measure the local clock

```sh
cargo run --locked --offline -p velox-os-adapters --example clock_evidence
```

The adapter calls `/usr/bin/chronyc` only over `/run/chrony/chronyd.sock`
with numeric output and a bounded local query. It checks ownership and
permissions. No synchronization marker can grant trust. A missing protected
socket, unsupported output, selection change or failed query yields no usable
evidence. The report omits time-server addresses and absolute timestamps.

The selected and combined sources must all report NTS and authenticated,
valid server packets. Check the latest poll and last good sample for every
contributor. The selected reference and each sample must be at most 300 seconds
old. Add absolute correction, half the root delay rounded up and root dispersion.
Take the larger of that estimate and the worst source's adjusted offset
magnitude plus root distance. Add the query interval and decimal rounding
allowance. The runtime rejects estimates
above 50 ms, queries over 100 ms, wall/boot discrepancies above 2 ms,
resume transitions and evidence older than 250 ms. These thresholds implement
a conservative local policy based on [chrony tracking and NTP reports](https://chrony-project.org/doc/4.6/chronyc.html).
An estimate depends on the host and upstream time sources. It is not an
independent measurement against a calibrated reference.

`ResilientOtlpHttpSink::new` is restricted to loopback. For a nonlocal HTTPS
endpoint provision `new_mutual_tls` with a dedicated CA and client identity.
Automatic proxy discovery, redirects and HTTP retries are disabled. Create
spans with `process_host_span` and a fresh `host_clock::measure()` result.
The original time flag, boot stamp and UTC interval must agree. Reject future
ingest and end timestamps. The estimate, clock drift and span offset mismatch
must fit a single 50 ms budget. A failed host-time check at admission,
including one during validation of the completed envelope, yields a
boot-relative `LocalOnly` audit. Persist it without UTC. The legacy
`process_span` method remains available for synthetic loopback tests.
Provide fresh evidence to `send_with_time` before each transfer. For slow
storage, `send_with_time_recheck` also measures after the durable write and
requires [continuity between readings](time-retention.md#decide-whether-to-send).
If authorization fails after staging and before HTTP starts, the journal
retains the full batch as `clock-expired`. Upgrade readers before writers.
Use `segment_paths` to list retained payloads, including expired attempts.
Use the journal inventory below to distinguish expiry from an unknown response.
The host must verify how a real server enforces client certificates.

## Reconcile delivery

Use independent, private primary and fallback directories under protected
parents. On Unix, provision the leaf directories for the queue's effective
UID with mode 0700 and keep records at 0600. The queue refuses group or
other access, foreign owners, linked records and symlinked leaf directories.
Review older stores with writers stopped before migration. The queue never
repairs their permissions automatically. The primary must support atomic rename, directory locking and
[durable file and directory synchronization](https://man7.org/linux/man-pages/man2/fsync.2.html).
Only one supervisor should manage the queue and its budget. A temporary
filesystem can lose all contents at reboot.

1. Encode all rows before publication. An oversized batch never commits a prefix.
2. Persist the checked batch under an ID derived from its ordered keys and events.
   The HTTP `Idempotency-Key` is also the suffix of its journal filename.
   Repeated equivalent observations require distinct source event identities.
   Changing a URL or dictionary cannot authorize a second attempt.
3. A primary write failure before commit can retain a single `not-sent` batch
   on fallback. A quota refusal, ambiguous commit or unavailable fallback returns
   an error. No wire attempt is made without the primary record. The caller
   must retain its source data until it receives a successful result.
4. A verified HTTP receipt atomically replaces the payload with a compact record
   containing the count and digests of the endpoint, request and response.
   Transport failures, interruptions and partial receipts retain `delivery-unknown`.
   If synchronization fails after rename, inspect the actual state before deciding.
5. Pause writers and inspect the redacted report. Compare ID, count, wire digest
   and receiver storage manifest independently. Quarantine any mismatch.
   Only operators with downstream evidence can resolve uncertain delivery.
   The [local archive verifier](time-retention.md#restore-and-reconcile) checks
   a pinned backup against the complete synthetic sender inventory.
   For a completed time and retention run, compare the
   [entire history](time-retention.md#verify-the-complete-history-offline)
   with the saved digest, including earlier sender entries.

```sh
cargo run --locked --offline -p velox-spool --example reconcile_http -- PRIMARY FALLBACK
```

`uncommitted_files` counts abandoned temporary writes separately. The report
does not promote, erase or retransmit any record. Recovery freezes fallback
segments before copying, syncs the destination and then removes the source.
Re-running recovery with the same frozen source is idempotent. Successful
HTTP acceptance alone cannot establish remote durability.

Each class holds at most 4,096 HTTP entries and a journal byte ceiling equal
to the segment size times the segment count. Optional class budgets count
journal bytes and temporary replacements. No unconfirmed data is pruned.
Plan archival before either bound is reached. Retain the journal for the
entire duplicate-detection period. Replacing the primary or deleting a receipt
removes its protection. The file digests detect corruption only within the
protected directory. Use [external audit seals](local-audit-segments.md) for
longer retention. The Linux peer gate records intent and completion without
event contents. An unmatched intent is unresolved. If persistent audit fails
before admission, the operation cannot start.

## Isolation and interruption tests

```sh
cargo test --locked --offline -p velox-spool -p velox-metrics-exporter -p velox-bridge -- --nocapture
cargo test --locked --offline -p velox-bridge --test peer_gate -- --ignored --exact separated_users_share_only_the_request_channel --nocapture
bash scripts/test-spool-enospc.sh
```

Run the last two checks only in an isolated Linux environment. The peer test needs
Python 3 at `/usr/bin/python3`, permission to change file owners and the
ability to drop child credentials to UIDs and GIDs 65533 and 65534. It
creates no accounts. Three children share the same connected socket.
Two can perform their assigned operation, the third has no grant and
all three must be unable to read or modify the supervisor's audit directory.

The last command needs permission to create a private mount namespace.
It uses a 64 KiB tmpfs and a fixed transaction, never fills the host filesystem,
and checks recovery onto a replacement store. Local process termination,
disk errors and authenticated loopback receipts cannot prove power-loss
behavior of a vehicle storage controller.
