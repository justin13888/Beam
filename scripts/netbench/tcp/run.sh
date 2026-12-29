#!/bin/sh
# `mise run perf:network tcp`: TCP settings compared in a virtual machine of
# their own, because congestion control is a kernel module and loading one is a
# change to the host. lab.py says what is measured. Needs /dev/kvm.
set -eu
cd "$(dirname "$0")"
engine=${BEAM_CONTAINER:-$(command -v podman >/dev/null 2>&1 && echo podman || echo docker)}
image=localhost/beam-netbench-tcp:latest
"$engine" build --quiet --tag "$image" . >/dev/null
log=$(mktemp)
trap 'rm -f "$log"' EXIT
"$engine" run --rm --device /dev/kvm --security-opt label=disable "$image" | tee "$log"
grep -q 'lab: done' "$log"
