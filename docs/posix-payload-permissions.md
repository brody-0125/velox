# POSIX shared-memory payload permissions and recovery

English / [한국어](posix-payload-permissions.ko.md)

The Linux POSIX ring keeps its control header in the first system page and
starts frame slots at the next page boundary. The producer maps both
regions read-write. A consumer maps the control page read-write for its
cursor and counters, but maps the payload read-only. While holding the
initialization lock, the adapter verifies that the leased descriptor and
a fresh descriptor refer to the same object.

## Upgrade from an older ring

Revision 5 adds generation boundaries and per-slot rebind state to the
control page. The frame format and page split are unchanged from
revision 4, but the adapter rejects revision 3 and 4 objects. Stop all
producers and consumers, then remove the object with
`PosixSpmrMapping::unlink_after_shutdown` before creating a revision 5
ring with the same name. Never truncate or replace a live object.

## Recover after producer exit

1. Use `open_producer` to resume the same generation and preserve its
   backlog. Use `open_producer_new_generation` after a discontinuity to
   fence the old backlog without changing the mapped object or internal
   tickets. A live producer returns `LeaseHeld`; a consumer operation
   overlapping the transition can return `Busy`. Retry on the same name
   after yielding, subject to the caller's deadline.
2. When `pop_frame_for` returns `RebindRequired`, call `rebind` on the
   same leased slot before consuming again. This also applies to a slot
   opened after the restart. The rebind advances the cursor to the start
   of the current generation. It counts unconsumed tickets before that
   boundary, including tickets already overwritten but not yet counted
   by the consumer. If several restarts occurred, the consumer binds to
   the newest generation and skips the intervening backlog.
3. Record the returned delta or use `generation_discards` for the
   cumulative per-slot count. The cursor and cumulative generation
   discard count survive process close and reopen while the object exists.
   Repeating a completed rebind returns no delta. If a process exits
   during rebind, the next slot holder finishes the recorded rebind before
   reading. Poll the cumulative counter when the result of a rebind may
   have been lost.

A shared open file description (OFD) read lock covers each consumer pop
and rebind. Advancing the generation needs an exclusive lock on the same
byte range. The producer writes the inactive start boundary before
publishing the generation number. Readers do not return new-generation
frames before rebinding, and restart does not wait on an unbounded lock.

## Buffer and loss policy

The object size is one control page plus a fixed number of frame slots
and is available through `mapped_bytes`. Capacity is a power of two
from 1 through 262,144 slots. The producer lease and the consumer slot
leases remain separate from the generation lock.

| Mode | Full or lagging behavior | Loss reporting |
| --- | --- | --- |
| Single producer, single reader (SPSC) | Reject the newest publish with `Full`; never overwrite an unread slot. An old backlog can keep the ring full until the reader rebinds. | `overrun_count` counts rejected writes. Delivered frames report zero overwrite skips. |
| Single producer, multiple readers (SPMR) | Overwrite by ticket. Each consumer advances independently to the oldest retained ticket. | `overrun_count` counts overwrite skips accounted for by that consumer. The frame's skip delta does not replay counts already recorded at its last open. |

Both modes track generation discards separately from `overrun_count`.
A reused consumer slot inherits its cursor and counters; it is not a new
subscription. A duplicate lease returns `LeaseHeld`, not a drop.

## Verify on Linux

```sh
cargo test --locked --offline -p velox-shm-ipc
cargo test --locked --offline -p velox-shm-ipc --test posix_process \
  process_restart_fences_old_frames_for_live_and_reopened_consumers -- --nocapture
```

The process tests check mapping permissions, producer exit without
Rust destructors, lease reuse, stale live and reopened consumers, and
bounded SPSC and SPMR behavior. Synthetic revision 3 and 4 fixtures model
the historical header prefixes and payload offsets; they are not archived
objects from prior binaries. The timing sample starts after the parent
has observed child exit with `wait`; it includes acquiring the producer
lease and committing the new generation. It does not measure when the
kernel first freed the old lease or establish a real-time bound.

## Limits

This adapter assumes cooperating same-owner processes. Mapping the
payload read-only does not constrain other descriptors that the same
owner can open. The control page remains writable by attachers and does
not isolate consumer fields. The adapter does not approve client or
object identity beyond the checks described above.

Rebind redo covers process restart on the same shared-memory object,
not host restart, unlink, external durable cursors, or acknowledgment by
a downstream sink. Normal frame delivery and overwrite accounting are
not atomic with application processing. A crash mid-publish can
interrupt the oldest retained slot in SPMR; resuming the same
generation does not repair it until a publish overwrites it again.
The explicit new-generation path fences that backlog. Target-side
notifications, hard real-time deadlines, memory locking, core-dump
exclusion, and zeroing reused frame slots are out of scope.
