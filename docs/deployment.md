# Local deployment profiles

Use the local replay first. The deployment files describe a finite synthetic job and are not validated production manifests.

## Native Linux

The [quick start](../README.md#quick-start) builds the replay and starts each consumer under the same local account. Each observer has a unique leased SPMR slot. The script creates separate spool directories per role and removes the shared-memory object only after observers stop.

If a manual process still holds a lease, cleanup fails rather than unlinking a live region. Stop the lab's own processes before invoking `velox_runtime cleanup SHM_NAME` with the exact name that the run printed.

## Container and orchestration profile

Build a local image with a Docker-compatible engine:

```bash
docker build -t localhost/velox-lab:0.1.0 .
docker run --rm --network=none --cap-drop=ALL --read-only \
  --security-opt=no-new-privileges \
  -v velox-lab-data:/data localhost/velox-lab:0.1.0 /data/run
```

The directory must be new and writable by container UID 10001. A new named volume can inherit the image's directory ownership; for an existing volume, confirm ownership rather than recursively changing unrelated data.

The image builds a synthetic AOT fixture in the compiler stage and copies an AOT-only runtime into the final stage. The public fixture signing key is for this lab only. No hardware devices or external network are required.

The [Ankaios manifest](../deploy/ankaios/velox_platform_state.yaml) runs a single finite container with the same logical role arrangement. It requires a local agent named `local_lab`, the image built above and a dedicated volume. The [slot topology](../deploy/ankaios/slot-topology.json) lists the individual consumer roles. Splitting them into separately managed containers requires a validated shared-memory mount and coordinated lifetime protocol.

The [systemd unit](../deploy/systemd/velox-runtime.service) expects the installed binaries, fixture data at `/opt/velox`, and the local entrypoint at `/usr/local/bin/velox-lab`. It is a one-shot, isolated lab unit, not a persistent vehicle service.

Container execution, Ankaios execution and systemd sandbox behavior have not been verified on the target. Static configuration parsing does not establish runtime isolation.

## Optional OpenTelemetry collection

The [Compose configuration](../deploy/otel/docker-compose.otel.yml) provides OpenTelemetry Collector 0.132.0 and Jaeger 1.76.0 for a separate localhost test. Its host ports bind to loopback. The collector's internal OTLP connection to Jaeger is not a production TLS profile.

The local replay does not send data to this stack. The OTLP library has its own loopback HTTP tests. Running Compose requires Docker and an accessible image registry; that deployment was not executed in the development environment.
