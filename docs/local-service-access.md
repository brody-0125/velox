# Local service registry and access policy

English / [한국어](local-service-access.ko.md)

For requests from real Linux child processes use the [kernel-bound peer gate](software-boundaries.md#choose-the-process-boundary). The synthetic interface below exists for direct in-process tests.

Use `velox_bridge::local_access::LocalServiceGate` to exercise service
registration, discovery, and publish authorization with synthetic identities.
The gate owns a [guarded local transport](local-transport.md) and does not
expose its send queue to caller requests.

## Policy

The test setup assigns a fixed role for each nonzero synthetic
principal ID when opening the gate. An empty policy allows nothing, and
duplicate IDs invalidate the policy. The gate denies unknown IDs and
asserted roles that do not match their provisioned bindings.

| Interface | Register | Discover | Publish |
| --- | --- | --- | --- |
| Telemetry | Telemetry sink | Telemetry producer or observer | Telemetry producer |
| Audit | Audit sink | Audit producer or observer | Audit producer |

Both interfaces start unregistered. The matching provider can register its
interface once; a second registration does not replace it. The gate checks
the role before revealing whether an interface is registered. Discovering a
registered interface returns its typed interface and provider role, not a
provider ID or address.

The gate selects the publish interface from the guarded event's priority.
Normal telemetry requires a `telemetry` subject and critical audit requires
an `audit` subject. See the [subject rules](guarded-egress.md). The gate
checks both namespace and authorization before exposing registration state. A
denied request does not touch queue state or the transport clock. Publish
success means admission to that local queue, not an adapter or recipient
acknowledgement.

## Audit and verification

The gate retains the most recent 128 request decisions in memory. Each
record contains only the operation, interface, and a typed outcome. The gate
does not include principal IDs, asserted roles, trace IDs, keys, payloads,
or addresses in those records. Restarting the process clears the records. A new record evicts
the oldest record when the ring is full.

Run the focused tests from the repository root:

```sh
cargo test --locked -p velox-bridge --test local_access
```

The tests cover empty and duplicate-identity policies, denied registration
and discovery, claim mismatches, cross-interface and unauthorized publishes,
admission failures, the bounded redacted audit, and publication of a
guarded synthetic observation over IPv4 loopback.

## Boundary

The in-process test evaluates policy using supplied identities. Matching an ID
and role cannot establish the OS process or partition that sent a request. The gate does not inspect peer credentials, protect
a socket from unrelated local processes, or change the authorization of
existing transport or runtime entry points. Host or partition binding and
durable audit collection require separate deployment evidence. This module
adds no vehicle command route and provides no vehicle or production
qualification.
