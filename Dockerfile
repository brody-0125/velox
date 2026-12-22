# Local synthetic AOT lab only. The public fixture key is not deployment trust.
FROM rust:1.100.1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY canonical_model ./canonical_model
COPY adapters ./adapters
COPY examples ./examples
RUN cargo fetch --locked && \
    cargo run --locked --offline -p velox-runtime --example build_lab_aot -- /lab-fixture && \
    cargo build --locked --offline --release -p velox-runtime --no-default-features --features aot --bins && \
    cargo build --locked --offline --release -p velox-vss-adapter --bins
FROM debian:bookworm-slim
RUN mkdir -p /data /opt/velox && chown 10001:10001 /data
COPY --from=build /src/target/release/rt_collector /src/target/release/signal_sentinel /src/target/release/spool_writer /src/target/release/metrics_exporter /src/target/release/local_diag_cli /src/target/release/velox_runtime /src/target/release/vss_adapter /usr/local/bin/
COPY --from=build /lab-fixture /opt/velox/fixture
COPY canonical_model /opt/velox/canonical_model
COPY adapters /opt/velox/adapters
COPY examples/replay.jsonl /opt/velox/examples/replay.jsonl
COPY deploy/container/run-aot-lab.sh /usr/local/bin/velox-lab
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/velox-lab"]
CMD ["/data/run"]
