#!/usr/bin/env bash
# Run on a Wayland desktop, ideally COSMIC. Use a private library and bus
# so --quit can never reach a reader already running in the user's session.
set -euo pipefail
: "${WAYLAND_DISPLAY:?Run this test inside a Wayland session}"
reader=${1:-target/debug/feedlizard}
test -x "$reader"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export XDG_DATA_HOME="$work/data" XDG_STATE_HOME="$work/state"
export XDG_CACHE_HOME="$work/cache" XDG_CONFIG_HOME="$work/config"
unset DISPLAY FEEDLIZARD_DB_PATH

dbus-run-session -- bash -euo pipefail -s -- "$reader" <<'SESSION'
reader=$1
cleanup() {
    if [[ -n ${pid:-} ]]; then
        kill "$pid" 2>/dev/null || :
        wait "$pid" 2>/dev/null || :
    fi
}
trap cleanup EXIT
# An unavailable socket during desktop startup must produce a clean error,
# then release the single-instance name so a normal launch still works.
status=0
output=$(timeout 15 env -u WAYLAND_SOCKET WAYLAND_DISPLAY="$XDG_STATE_HOME/missing" "$reader" 2>&1) || status=$?
if [[ $status != 1 || $output != *"Wayland or X11 session"* || $output == *"panicked at"* ]]; then
    printf 'Unexpected launch result for a missing display (exit %s)\n%s\n' "$status" "$output" >&2
    exit 1
fi
echo "Missing Wayland display handled cleanly"
# Alternate quitting as soon as the launcher is live with closing a
# configured surface. The latter exercises the compositor's window effects.
for round in {1..6}; do
    for delay in 0 2; do
        "$reader" &
        pid=$!
        gdbus wait --session --timeout 20 io.github.fagioli.FeedLizard-COSMIC
        sleep "$delay"
        kill -0 "$pid"
        timeout 15 "$reader" --quit
        timeout 20 tail --pid="$pid" -s 0.1 -f /dev/null
        wait "$pid"
        unset pid
        echo "Wayland quit passed (round $round, delay ${delay}s)"
    done
done
SESSION
