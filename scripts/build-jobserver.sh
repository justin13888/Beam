#!/bin/sh
# build-jobserver.sh -- one compile-job budget shared by every checkout on this
# host, so parallel worktrees stop oversubscribing the CPU.
#
# Each cargo sizes its own job pool to the core count. Two worktrees building at
# once therefore ran 2 x nproc compiles, three ran 3 x nproc, and every one of
# them slowed down, including the ones that only wanted a quick test.
# GNU make's jobserver protocol fixes that: a named FIFO holds one byte per job
# slot, and every client takes a byte before it starts a job and puts it back
# afterwards. Cargo is such a client. It reads the pool from CARGO_MAKEFLAGS,
# and hands the same pool to build scripts (cc, cmake, make) and to any cargo
# it runs (cargo-ndk, cargo-llvm-cov, cargo-mutants). So with this pool the
# whole host runs at most BEAM_BUILD_TOKENS jobs, plus the one job each cargo
# is always allowed without a token. No build is refused; builds that start
# while the pool is empty just queue for a token.
#
# Prints the CARGO_MAKEFLAGS value naming the pool, starting the pool's holder
# process first if it is not running. mise.toml's [env] calls this. It prints
# nothing, and so leaves cargo on its own pool, when any of these holds:
#   * CI is set (each runner is its own host);
#   * the host is not Linux (this relies on /proc and on cargo's FIFO support);
#   * BEAM_BUILD_TOKENS is 0, which is how to opt out;
#   * the holder could not be started.
# A FIFO without a live holder would hand out no tokens and drop every cargo
# to one job, so this never prints a pool it has not confirmed is alive.
#
# The holder keeps the FIFO open, which is what keeps its bytes in the kernel.
# A client that is SIGKILLed while holding tokens never returns them, so once a
# minute the holder checks whether any other process has the FIFO open. If
# none does, it empties the pool and refills it to the full count.
#
#   BEAM_BUILD_TOKENS  pool size (default: nproc; 0 disables)
#   scripts/build-jobserver.sh --stop   stop the holder (the next build restarts it)
set -eu

dir="${XDG_RUNTIME_DIR:-/tmp}/beam-jobserver-$(id -u)"
fifo="$dir/fifo"
pidfile="$dir/holder.pid"

holder_alive() {
    [ -p "$fifo" ] && [ -f "$pidfile" ] && kill -0 "$(cat "$pidfile")" 2>/dev/null
}

# Holder mode: run detached for as long as the host is up.
if [ "${1:-}" = "--hold" ]; then
    tokens=$2
    exec 3<>"$fifo" # read-write, so the open never blocks and never sees EOF
    seed() { head -c "$tokens" /dev/zero | tr '\0' '+' >&3; }
    seed
    echo $$ >"$pidfile.tmp" && mv "$pidfile.tmp" "$pidfile"
    # Children close fd 3, so the scan below finds only real clients.
    while sleep 60 3>&-; do
        # Exit if a later run replaced the FIFO or the pid file.
        [ -p "$fifo" ] && [ "$(cat "$pidfile" 2>/dev/null)" = "$$" ] || exit 0
        others=$(
            exec 3>&-
            find /proc/[0-9]*/fd -lname "$fifo" 2>/dev/null | grep -v "^/proc/$$/" | head -n 1 || true
        )
        if [ -z "$others" ]; then
            # No other process has the FIFO open, so no token is legitimately
            # out. Empty the pool, then refill it to exactly the full count.
            timeout 1 cat <&3 >/dev/null || true
            seed
        fi
    done
fi

if [ "${1:-}" = "--stop" ]; then
    if holder_alive; then kill "$(cat "$pidfile")"; fi
    rm -f "$pidfile" "$fifo"
    exit 0
fi

[ -z "${CI:-}" ] || exit 0
[ "$(uname -s)" = Linux ] || exit 0
tokens=${BEAM_BUILD_TOKENS:-$(nproc)}
case $tokens in '' | *[!0-9]*) exit 0 ;; esac
[ "$tokens" -gt 0 ] || exit 0

if ! holder_alive; then
    mkdir -p "$dir"
    chmod 700 "$dir"
    # Several mise processes can load their environment at the same moment.
    # Only one of them may create the FIFO and start the holder.
    exec 9>"$dir/lock"
    flock 9
    if ! holder_alive; then
        rm -f "$fifo" "$pidfile"
        mkfifo -m 600 "$fifo"
        setsid sh "$0" --hold "$tokens" </dev/null >/dev/null 2>&1 &
        # Wait up to 2s for the holder to seed the FIFO and write its pid file.
        i=0
        while [ $i -lt 20 ] && ! holder_alive; do
            sleep 0.1
            i=$((i + 1))
        done
    fi
    exec 9>&-
    holder_alive || exit 0
fi

printf -- '-j --jobserver-auth=fifo:%s' "$fifo"
