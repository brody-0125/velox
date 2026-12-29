# Velox host receiver

English / [한국어](README.ko.md)

From the repository root, build the receiver at HEAD.
Run `bash tests/embedded/receiver/build.sh . /tmp/receiver`
with a fresh destination, then `python3 tests/embedded/receiver/host.py /tmp/receiver`.

The build adds a private test module in a disposable archive. This allows
one receiver to process each virtual tick and delivery incrementally without
publishing internal types. The test compares all decisions to the same
schedule through the finite replay entry point and checks selected states
independently. Treat incremental rows as tentative until END and successful
exit. No partial results are published to the default runtime. The upstream
checkout stays clean.
