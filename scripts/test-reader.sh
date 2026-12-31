#!/usr/bin/env bash
# Shared checks for the installed Debian and Flatpak apps. The calling script
# supplies launcher, database, cold and warm based on its sandbox.
# shellcheck disable=SC2154
set -euo pipefail
unset WAYLAND_DISPLAY WAYLAND_SOCKET FEEDLIZARD_DB_PATH
start() {
    "${launcher[@]}" "$@" &
    pid=$!
    window=$(timeout 90 xdotool search --sync --onlyvisible --name '^FeedLizard$' | head -1)
    timeout 15 xdotool windowfocus --sync "$window"
}
forward() {
    timeout 30 "${launcher[@]}" "$@"
    kill -0 "$pid"
}
stop() {
    timeout 30 "${launcher[@]}" --quit
    timeout 30 tail --pid="$pid" -f /dev/null
    wait "$pid"
}
expect_sql() {
    local sql=$1 expected=$2
    for _ in {1..120}; do
        kill -0 "$pid"
        if [[ -f "$database" ]] && [[ $(sqlite3 -readonly "$database" "$sql" 2>/dev/null || :) == "$expected" ]]; then
            return
        fi
        sleep 0.25
    done
    echo "Timed out waiting for $sql to return $expected" >&2
    return 1
}
start "${cold[@]}"
expect_sql 'SELECT count(*) FROM feeds' 3
forward "${warm[@]}"
story="FROM articles WHERE title='Second story'"
expect_sql "SELECT count(*) $story" 1
forward --starred
forward --unread
# Let the feed worker finish refreshing the article list before using shortcuts.
for _ in {1..30}; do
    sleep 0.25
    xdotool key j Return
    [[ $(sqlite3 -readonly "$database" "SELECT is_read $story") == 1 ]] && break
done
expect_sql "SELECT is_read $story" 1
sleep 0.5
xdotool key s
expect_sql "SELECT is_starred $story" 1
if [[ -n "${FEEDLIZARD_QA_SCREENSHOT:-}" ]]; then
    # The storage worker commits before the next frame is presented.
    sleep 0.5
    import -window "$window" "$FEEDLIZARD_QA_SCREENSHOT"
fi
# Shortcut letters typed into search must not act on the selected story.
xdotool key ctrl+f
sleep 0.5
xdotool type 'testjkm'
sleep 0.5
expect_sql "SELECT is_read || is_starred $story" 11
xdotool key Escape
# Cross both the magazine heading and sidebar breakpoints with search active.
sleep 0.5
xdotool key v
sleep 0.5
xdotool key ctrl+f
sleep 0.5
timeout 15 xdotool windowsize --sync "$window" 420 620
sleep 0.5
timeout 15 xdotool windowsize --sync "$window" 1180 780
sleep 0.5
xdotool type 'vsm'
sleep 0.5
expect_sql "SELECT is_read || is_starred $story" 11
xdotool key Escape
sleep 0.5
xdotool key v
sleep 0.5
timeout 15 xdotool windowsize --sync "$window" 420 620
forward --add-feed
sleep 0.5
# Only current packages accept browser links. Keep the legacy upgrade fixture intact.
if [[ -n ${panel_service:-} ]]; then
    feeds_before=$(sqlite3 -readonly "$database" 'SELECT count(*) FROM feeds')
    xdotool type draft
    forward 'feedlizard://subscribe?url=https%3A%2F%2Fexample.com%2Fatom.xml'
    sleep 0.5
    xdotool key Escape
    # Render the queued review, then remove and restore its origin label.
    sleep 0.5
    kill -0 "$pid"
    xdotool key ctrl+a BackSpace
    sleep 0.5
    xdotool type example.org
    sleep 0.5
    expect_sql 'SELECT count(*) FROM feeds' "$feeds_before"
fi
xdotool key Escape
stop

start --starred
# Exercise the same host-to-reader bus that the optional COSMIC applet uses.
# The historical upgrade fixture only checks library state.
if [[ -n ${panel_service:-} ]]; then
    panel_call() {
        dbus-send --session --print-reply --reply-timeout=3000 --dest="$panel_service" \
            /io/github/feedlizard/FeedLizard/Integration \
            "io.github.feedlizard.FeedLizard.Integration1.$1"
    }
    for attempt in {1..40}; do
        if panel_call GetUnreadState 2>/dev/null | grep -q protocol_version; then break; fi
        sleep 0.25
    done
    panel_call GetUnreadState | grep -q protocol_version
    panel_call OpenFeedLizard >/dev/null
    echo "Panel methods passed for $panel_service"
fi
expect_sql "SELECT is_read || is_starred $story" 11
expect_sql 'PRAGMA integrity_check' ok
stop
# Check the installed reader after the cold and warm file-opening tests.
expected_version=$(cd "$scripts/.." && GITHUB_REF_NAME= scripts/release-version.sh)
timeout 30 "${launcher[@]}" --version | grep -Fx "FeedLizard $expected_version"
echo "Passed on $(uname -m): OPML and Atom import, desktop actions, read/star, quit and relaunch."
