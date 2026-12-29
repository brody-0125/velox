# Local synthetic AOT replay only. The public fixture key is not deployment trust.
FROM rust:1.100.1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS build
WORKDIR /src
ENV CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=4
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY canonical_model ./canonical_model
COPY adapters ./adapters
COPY examples ./examples
RUN cargo fetch --locked
RUN --network=none cargo run --locked --offline -p velox-runtime --example build_replay_aot -- /test-fixture
COPY deploy/container/replay-aot.sha256 deploy/container/
RUN --network=none cd /test-fixture && sha256sum --strict --check /src/deploy/container/replay-aot.sha256
COPY scripts/image_build.py scripts/
COPY Dockerfile ./
COPY deploy/container/run-aot-replay.sh deploy/container/
RUN --network=none python3 scripts/image_build.py
FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
RUN mkdir -p /data /opt/velox && chown 10001:10001 /data
COPY --from=build /src/target/release/rt_collector /src/target/release/signal_sentinel /src/target/release/spool_writer /src/target/release/metrics_exporter /src/target/release/local_diag_cli /src/target/release/velox_runtime /src/target/release/vss_adapter /usr/local/bin/
COPY --from=build /test-fixture /opt/velox/fixture
COPY --from=build /src/deploy/container/replay-aot.sha256 /opt/velox/replay-aot.sha256
COPY --from=build /runtime-build.json /opt/velox/runtime-build.json
COPY canonical_model /opt/velox/canonical_model
COPY adapters /opt/velox/adapters
COPY examples/replay.jsonl /opt/velox/examples/replay.jsonl
COPY --chmod=0755 deploy/container/run-aot-replay.sh /usr/local/bin/velox-runtime
ARG VELOX_REVISION=unversioned
LABEL org.opencontainers.image.revision=$VELOX_REVISION
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/velox-runtime"]
CMD ["/data/run"]
