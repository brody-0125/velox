# POSIX shared-memory payload permissions

Revision 4 of the Linux POSIX ring places its control header in the first
system page and starts frame slots at the next page boundary. The producer
maps both areas read-write. A consumer maps the control page read-write for
its cursor and drop counter, but maps all frame slots read-only from a
read-only descriptor. The adapter checks that the descriptors refer to the
same file while it holds the initialization lock.

This changes the shared-memory layout, not the Rust API or frame format. Stop all
users of a revision 3 ring and remove its shared-memory object before
starting a revision 4 producer with the same name. Attach rejects the old
layout. Do not delete or resize a live object.

## Verify on Linux

With the locked dependencies available, run:

```sh
cargo test --locked --offline -p velox-shm-ipc
```

The subprocess test checks that the kernel reports a writable control page
and a read-only payload mapping in the consumer. It then reads actual
frames published by another process. The suite also checks lease exclusion,
overrun accounting, cleanup, and reopening after producer exit. A separate
test builds a synthetic revision 3 object and verifies that both revision 4
roles reject it.

## Boundary

This split protects payload through the consumer mapping used by the
adapter. The kernel mapping check does not establish owner isolation: an
owner process can open other descriptors.
The control page is still shared and writable to all attachers; consumers'
control fields are not isolated from one another. The adapter still requires
cooperating processes that never truncate or replace live objects. The
revision does not implement a creator manifest, rebind epochs, memory
locking, core-dump exclusion, or clearing a slot on reuse.
