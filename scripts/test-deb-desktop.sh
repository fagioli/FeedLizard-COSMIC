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
app=io.github.feedlizard.FeedLizard
entry=/usr/share/applications/${app}Applet.desktop
icons=/usr/share/icons/hicolor
test -x "$applet"
for file in "$applet" "$entry" \
    "$icons/scalable/apps/$app.svg" "$icons/scalable/apps/${app}Applet.svg" \
    "$icons/512x512/apps/$app.png" "$icons/512x512/apps/${app}Applet.png"; do
    test -s "$file"
    test "$(dpkg-query -S "$file")" = "feedlizard: $file"
done
for id in "$app" "${app}Applet"; do
    cmp "$scripts/../data/$app.svg" "$icons/scalable/apps/$id.svg"
    cmp "$scripts/../data/$app.png" "$icons/512x512/apps/$id.png"
done
grep -Fxq "Icon=$app" "/usr/share/applications/$app.desktop"
grep -Fxq "Icon=${app}Applet" "$entry"
grep -Fxq "Exec=\"$applet\"" "$entry"
grep -Fxq 'X-CosmicApplet=true' "$entry"
grep -Fxq 'X-HostWaylandDisplay=true' "$entry"
grep -Fxq 'NoDisplay=true' "$entry"
# Exercise relative filenames forwarded from a second process.
cd "$scripts/../fixtures/compatibility"
database="$XDG_DATA_HOME/feedlizard/library.sqlite3"
launcher=(env LD_BIND_NOW=1 feedlizard)
cold=(library.opml)
warm=(atom.xml)
source "$scripts/test-reader.sh"
