# Observer service lifecycle

The finite Linux observers (`sentinel`, `spool`, `metrics`, and `diag`)
emit one JSON object per state transition on standard error. The object
contains `kind: "service_lifecycle"`, the observer `role`, and its `state`.
Observation records and metrics summaries keep their existing standard-output
formats. The `cleanup` command does not emit lifecycle events.

| State | Observer behavior |
| --- | --- |
| `STARTING` | The observer validates configuration and opens its required local shared-memory object. |
| `READY` | Configuration and required local resources are valid, and the observer holds its consumer lease. The state does not imply that a frame has arrived. |
| `DEGRADED` | The sentinel reports that its optional scoring function has been quarantined. Valid local observations can still use the existing fallback path. |
| `FAILED` | Startup or observation failed; the process exits with an error. |

If the shared-memory object does not exist yet, the observer retries up to
three times after delays of 100, 200, and 400 ms, each with deterministic
jitter of up to 10% of its nominal delay. Permission, invalid layout, and
duplicate lease errors fail immediately. The retry helper accepts elapsed time
from a monotonic clock. It counts retry attempts in a rolling ten-second
window. Startup also has a hard cap of three retries even if a scheduling
pause outlasts that window. A successful recovery can reset the delay without
refunding retries. The CLI uses this helper only during startup; it does not restart
processes or rebind to a new shared-memory generation.

Run `cargo test --locked --offline -p velox-runtime --test lifecycle_cli`
after fetching locked dependencies to verify the missing-object behavior
through the actual CLI. The observer state reports only the software-lab
process. It does not attest to the health of a vehicle, an external service,
or a deployment platform.
