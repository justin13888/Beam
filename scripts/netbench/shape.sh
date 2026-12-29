#!/bin/sh
# Shape what the bench's TLS proxy sends its clients. Runs in the proxy's own
# network namespace, so nothing else on the host is touched.
#
#   shape none
#   shape RTT_MS RATE_KBIT LOSS_PERCENT QUEUE_MS PORT...
#
# Everything is put on this one direction, the whole round trip included: a
# request's answer is late by it wherever the delay is spent. Packets go through
# an ifb device, not the sender's own queue. A drop there is one TCP has to
# discover, as it would on a router; a drop in its own queue it is told about.
#
# Both devices are shaped, as one link: Docker's published port reaches the
# proxy over eth0, and rootless Podman's from within the namespace, over lo.
set -eu

for dev in eth0 lo; do tc qdisc del dev "$dev" root 2>/dev/null || true; done
ip link del ifb0 2>/dev/null || true
[ "$1" != none ] || exit 0

rtt=$1 rate=$2 loss=$3 queue=$4
shift 4
# Packets of 1514 bytes in flight over the delay, and then those that wait.
packets=$(((rtt + queue) * rate / (1514 * 8) + 10))

ip link add ifb0 type ifb
ip link set ifb0 up
tc qdisc add dev ifb0 root netem limit "$packets" delay "${rtt}ms" \
    loss random "$loss%" rate "${rate}kbit"
ip link set lo mtu 1500
for dev in eth0 lo; do
    ethtool -K "$dev" tso off gso off gro off >/dev/null
    tc qdisc add dev "$dev" root handle 1: prio
    for port in "$@"; do
        tc filter add dev "$dev" parent 1: protocol ip prio 1 u32 \
            match ip protocol 6 0xff match ip sport "$port" 0xffff \
            action mirred egress redirect dev ifb0
    done
done
