# Local deployment profiles

English / [한국어](deployment.ko.md)

Use the local replay first. The deployment files describe a finite synthetic job and are not validated production manifests.

## Native Linux

The [quick start](../README.md#quick-start) starts a finite replay under the same local account. The supervisor hands each observer a sealed anonymous file on standard input. Observers use private cursors and separate spool directories. The kernel releases the file on last close.

Manual named POSIX exercises use leases. Stop their processes before invoking `velox_runtime cleanup SHM_NAME` with the exact name used for that exercise. The sealed default needs no cleanup command.

## Container and orchestration profile

Build a local image with a Docker-compatible engine:

```bash
docker build -t localhost/velox-runtime:0.1.0 .
docker run --rm --network=none --cap-drop=ALL --read-only \
  --security-opt=no-new-privileges \
  -v velox-runtime-data:/data localhost/velox-runtime:0.1.0 /data/run
```

The directory must be new and writable by container UID 10001. A new named volume can inherit the image's directory ownership; for an existing volume, confirm ownership rather than recursively changing unrelated data.

The image builds a synthetic AOT fixture in the compiler stage and copies an AOT-only runtime into the final stage. The public fixture signing key is for this replay only. No hardware devices or external network are required.

The [Ankaios manifest](../deploy/ankaios/velox_platform_state.yaml) runs a single finite container with the same logical role arrangement. It requires a local agent named `local_runtime`, the image built above and a dedicated volume. The [slot topology](../deploy/ankaios/slot-topology.json) lists the individual consumer roles. Splitting them into separately managed containers requires a validated shared-memory mount and coordinated lifetime protocol.

The [systemd unit](../deploy/systemd/velox-runtime.service) expects the installed binaries, fixture data at `/opt/velox`, and the local entrypoint at `/usr/local/bin/velox-runtime`. It is a one-shot, isolated replay unit, not a persistent vehicle service.

Container execution, Ankaios execution and systemd sandbox behavior have not been verified on the target. Static configuration parsing does not establish runtime isolation.

## Optional OpenTelemetry collection

The [Compose configuration](../deploy/otel/docker-compose.otel.yml) provides OpenTelemetry Collector 0.132.0 and Jaeger 1.76.0 for a separate localhost test. Its host ports bind to loopback. The collector's internal OTLP connection to Jaeger is not a production TLS profile.

The local replay does not send data to this stack. Its rotating file output
and Jaeger UI provide diagnostics. The Compose deployment remains unverified.
Use the [isolated Collector recovery test](time-retention.md#restart-a-real-collector-during-an-outage)
to exercise mTLS, a persistent queue and a downstream outage with a separate
configuration. It publishes no host ports and leaves the Compose stack alone.
The independent [Jaeger test](time-retention.md#check-the-jaeger-query-window)
uses a private Badger volume and a short test retention period. Its settings
apply only to that test.
The [combined test](time-retention.md#query-traces-after-a-delayed-queue-restore)
delivers a restored Collector queue to Jaeger over mTLS. It checks the
event age and the storage window separately. Keep version 1.76.0 in the
isolated lab. [Jaeger v1 support ended in 2025](https://github.com/jaegertracing/jaeger/issues/6321).
