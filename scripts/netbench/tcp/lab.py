"""What the TCP settings of the machine that sends the film change (#691).

Three network namespaces stand for the server's proxy, a router and the viewer.
The router delays, limits and loses what goes to the viewer, so nothing tells
the sender of a loss but TCP. For each network and setting a sender with an
endless film is asked for it over one connection, and after eight seconds told
to send from elsewhere, as a seek over a shared HTTP/2 connection does.

Printed for each: the Mbit/s that arrived in those eight seconds, and how long
after the seek its first byte did, which is what was already queued being
delivered first.
"""

import json
import os
import select
import socket
import statistics
import subprocess
import sys
import time

REPEATS = 5
SECONDS = 8
# As ../profiles.json, and one fast enough to need more than the default buffer.
NETWORKS = {
    "nearby": (20, 100_000, 0, 100),
    "continent": (200, 25_000, 0.1, 100),
    "mobile": (80, 12_000, 0.5, 300),
    "hotel": (120, 5_000, 2, 200),
    "fast": (200, 300_000, 0, 100),
}
WMEM = "4096 16384 "
SETTINGS = {
    "cubic (default)": {},
    "cubic, unsent 128 KiB": {"tcp_notsent_lowat": "131072"},
    "cubic, buffer 32 MiB": {"tcp_wmem": WMEM + str(32 << 20)},
    "BBR": {"tcp_congestion_control": "bbr"},
    "BBR, unsent 128 KiB": {"tcp_congestion_control": "bbr", "tcp_notsent_lowat": "131072"},
    "BBR, unsent 128 KiB, buffer 32 MiB": {
        "tcp_congestion_control": "bbr",
        "tcp_notsent_lowat": "131072",
        "tcp_wmem": WMEM + str(32 << 20),
    },
}
DEFAULTS = {
    "tcp_congestion_control": "cubic",
    "tcp_notsent_lowat": "4294967295",
    "tcp_wmem": WMEM + str(4 << 20),
}


def run(command):
    subprocess.run(command, shell=True, check=True)


def inside(namespace):
    """Move this process into `namespace`."""
    with open(f"/run/netns/{namespace}") as handle:
        os.setns(handle.fileno(), os.CLONE_NEWNET)


def build():
    for name in ("sender", "router", "viewer"):
        run(f"ip netns add {name} && ip -n {name} link set lo up")
    for name, subnet in (("sender", "10.0.1"), ("viewer", "10.0.2")):
        run(f"ip link add {name} netns router type veth peer name eth0 netns {name}")
        run(f"ip -n router addr add {subnet}.1/24 dev {name} && ip -n router link set {name} up")
        run(f"ip -n {name} addr add {subnet}.2/24 dev eth0 && ip -n {name} link set eth0 up")
        run(f"ip -n {name} route add default via {subnet}.1")
        run(f"ip netns exec router ethtool -K {name} tso off gso off gro off >/dev/null")
        run(f"ip netns exec {name} ethtool -K eth0 tso off gso off gro off >/dev/null")
    run("ip netns exec router sysctl -qw net.ipv4.ip_forward=1")


def shape(rtt, rate, loss, queue):
    packets = (rtt + queue) * rate // (1514 * 8) + 10
    run(
        f"ip netns exec router tc qdisc replace dev viewer root netem limit {packets} "
        f"delay {rtt}ms loss random {loss}% rate {rate}kbit"
    )


def send():
    """The proxy: write film until told of a seek, then write the other part."""
    inside("sender")
    listener = socket.create_server(("10.0.1.2", 80))
    while True:
        peer, _ = listener.accept()
        peer.setblocking(False)
        part = b"a" * 16384
        try:
            while True:
                readable, writable, _ = select.select([peer], [peer], [])
                if readable:
                    if not peer.recv(1):
                        break
                    part = b"b" * 16384
                if writable:
                    try:
                        peer.send(part)
                    except BlockingIOError:
                        pass
        except ConnectionError:
            pass
        peer.close()


def watch():
    """The viewer: read for a while, seek, and wait for the other part."""
    inside("viewer")
    peer = socket.create_connection(("10.0.1.2", 80))
    started = time.monotonic()
    received = 0
    while time.monotonic() - started < SECONDS:
        received += len(peer.recv(1 << 20))
    rate = received * 8 / (time.monotonic() - started) / 1e6
    sought = time.monotonic()
    peer.send(b"s")
    while b"b" not in peer.recv(1 << 20):
        pass
    print(json.dumps((rate, time.monotonic() - sought)))


def spread(values):
    return f"{statistics.median(values):.2f} ({min(values):.2f}-{max(values):.2f})"


def main():
    build()
    print(f"Linux {os.uname().release}, {REPEATS} runs each: median (lowest-highest)\n")
    print("| Network | Sender | Mbit/s | Seconds to seek |\n|---|---|---|---|", flush=True)
    sender = subprocess.Popen([sys.executable, __file__, "send"])
    for network, shaped in NETWORKS.items():
        shape(*shaped)
        for setting, values in SETTINGS.items():
            for name, value in (DEFAULTS | values).items():
                run(f'ip netns exec sender sysctl -qw net.ipv4.{name}="{value}"')
            runs = []
            for _ in range(REPEATS):
                # What one connection learned of the path is not the next one's.
                run("ip -n sender tcp_metrics flush")
                watched = subprocess.run(
                    [sys.executable, __file__, "watch"], check=True, capture_output=True
                )
                runs.append(json.loads(watched.stdout))
            rates, seeks = zip(*runs)
            print(f"| {network} | {setting} | {spread(rates)} | {spread(seeks)} |", flush=True)
    sender.kill()
    print("lab: done")


{"send": send, "watch": watch}.get(sys.argv[-1], main)()
