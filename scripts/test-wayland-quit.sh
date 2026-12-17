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
