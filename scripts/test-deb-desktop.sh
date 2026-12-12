#!/usr/bin/env bash
# Run inside xvfb-run and dbus-run-session on a disposable installation.
set -euo pipefail
scripts=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
export XDG_DATA_HOME="$work/data" XDG_CONFIG_HOME="$work/config" XDG_CACHE_HOME="$work/cache"
export XDG_STATE_HOME="$work/state" XDG_RUNTIME_DIR="$work/runtime"
mkdir -m700 "$XDG_RUNTIME_DIR"
test -s /usr/share/feedlizard/icons/Cosmic/index.theme
applet=/usr/bin/feedlizard-applet
entry=/usr/share/applications/io.github.feedlizard.FeedLizardApplet.desktop
icon=/usr/share/icons/hicolor/512x512/apps/io.github.feedlizard.FeedLizardApplet.png
test -x "$applet"
test -s "$icon"
for file in "$applet" "$entry" "$icon"; do
    test "$(dpkg-query -S "$file")" = "feedlizard: $file"
done
grep -Fxq "Exec=\"$applet\"" "$entry"
grep -Fxq 'X-CosmicApplet=true' "$entry"
grep -Fxq 'NoDisplay=true' "$entry"
# Exercise relative filenames forwarded from a second process.
cd "$scripts/../fixtures/compatibility"
database="$XDG_DATA_HOME/feedlizard/library.sqlite3"
launcher=(env LD_BIND_NOW=1 feedlizard)
cold=(library.opml)
warm=(atom.xml)
source "$scripts/test-reader.sh"
