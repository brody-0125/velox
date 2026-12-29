# Velox host receiver

English / [한국어](README.ko.md)

Use a separate checkout of Velox at ff299e45605dbe08153217abd6a33eb042ef3112 from #79.
Run `bash tests/embedded/receiver/build.sh /path/to/checkout /tmp/receiver`
with a fresh destination, then `python3 tests/embedded/receiver/host.py /tmp/receiver`.

The build adds a private test module in a disposable archive. This allows
one receiver to process each virtual tick and delivery incrementally without
publishing internal types. The test compares all decisions to the same
schedule through the finite replay entry point and checks selected states
independently. Treat incremental rows as tentative until END and successful
exit. No partial results are published to the default runtime. The upstream
checkout stays clean. Revisit this pin once the shared receiver lands on main.
