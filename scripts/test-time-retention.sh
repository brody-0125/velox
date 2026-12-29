#!/usr/bin/env bash
# Linux synthetic replay. No host mounts, routes, clock settings or services are changed.
set -euo pipefail
case "$#:${2:-}" in
    1:|2:--pause-sources|3:--soak-seconds|3:--soak-single-seconds|3:--delay-ms) ;;
    4:--delay-ms) [[ $4 == request || $4 == reply ]] || exit 2 ;;
    3:--recover-sources) [[ $3 == restart || $3 == wait ]] || exit 2 ;;
    *)
        echo 'usage: scripts/test-time-retention.sh NEW_OUTPUT_DIR [--pause-sources | --recover-sources wait|restart | --soak-seconds N | --soak-single-seconds N | --delay-ms 5|75 [request|reply]]' >&2
        exit 2
        ;;
esac
umask 077
for tool in ip chronyd chronyc unshare mount setpriv openssl python3; do
    command -v "$tool" >/dev/null
done
getent passwd _chrony >/dev/null
command -v strace >/dev/null
if [[ ${2:-} == --delay-ms ]]; then
    if [[ $# == 3 ]]; then command -v tc >/dev/null; fi
    [[ $3 == 5 || $3 == 75 ]] || exit 2
fi
cargo build --locked --offline -p velox-metrics-exporter --example retention_probe \
    -p velox-spool --example reconcile_http -p velox-os-adapters --example clock_evidence
bin="$(realpath "${CARGO_TARGET_DIR:-target}/debug/examples")"
exec unshare --net --mount --pid --fork --kill-child=KILL --mount-proc --propagation private \
    bash -euc '
    test "$(readlink /proc/self/ns/net)" != "$1"
    test "$(readlink /proc/self/ns/mnt)" != "$2"
    shift 2
    mount -t tmpfs -o size=8m,mode=0755,nodev,noexec,nosuid tmpfs /run
    mkdir -m 0700 /run/velox-full
    mount -t tmpfs -o size=96k,mode=0700,nodev,noexec,nosuid tmpfs /run/velox-full
    ip link set lo up
    test -z "$(ip route show default)"
    if [[ ${3:-} == --delay-ms && -n ${5:-} ]]; then
        exec setpriv --bounding-set=-sys_time \
            python3 -I scripts/clock_path_probe.py "$1" "$2" "$4" "$5"
    fi
    for n in 1 2 3 4; do ip address add "192.0.2.$n/32" dev lo; done
    if [[ ${3:-} == --delay-ms ]]; then
        tc qdisc add dev lo root netem delay "${4}ms"
        exec setpriv --bounding-set=-sys_time,-sys_admin,-net_admin \
            python3 -I scripts/clock_delay_probe.py "$1" "$2" "$4"
    elif [[ ${3:-} == --pause-sources ]]; then
        exec setpriv --bounding-set=-sys_time,-sys_admin,-net_admin \
            python3 -I scripts/clock_sources_probe.py "$1" "$2"
    elif [[ ${3:-} == --recover-sources ]]; then
        exec setpriv --bounding-set=-sys_time,-sys_admin,-net_admin \
            python3 -I scripts/clock_recovery_probe.py "$1" "$2" "$4"
    fi
    exec setpriv --bounding-set=-sys_time,-sys_admin,-net_admin \
        python3 -I scripts/time_retention_replay.py "$@"
' _ "$(readlink /proc/self/ns/net)" "$(readlink /proc/self/ns/mnt)" "$bin" "$@"
