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
app=io.github.fagioli.FeedLizard-COSMIC
panel=io.github.feedlizard.FeedLizardApplet
entry=/usr/share/applications/$panel.desktop
icons=/usr/share/icons/hicolor
test -x "$applet"
for file in "$applet" "$entry" \
    "$icons/scalable/apps/$app.svg" "$icons/scalable/apps/$panel.svg" \
    "$icons/512x512/apps/$app.png" "$icons/512x512/apps/$panel.png"; do
    test -s "$file"
    test "$(dpkg-query -S "$file")" = "feedlizard: $file"
done
grep -Fq '<id>com.system76.CosmicApplication</id>' "/usr/share/metainfo/$app.metainfo.xml"
grep -Fq '<id>com.system76.CosmicApplet</id>' "/usr/share/metainfo/$panel.metainfo.xml"
for id in "$app" "$panel"; do
    cmp "$scripts/../data/$id.metainfo.xml" "/usr/share/metainfo/$id.metainfo.xml"
    cmp "$scripts/../data/io.github.feedlizard.FeedLizard.svg" "$icons/scalable/apps/$id.svg"
    cmp "$scripts/../data/io.github.feedlizard.FeedLizard.png" "$icons/512x512/apps/$id.png"
done
grep -Fxq "Icon=$app" "/usr/share/applications/$app.desktop"
grep -Fq "x-scheme-handler/feedlizard;" "/usr/share/applications/$app.desktop"
grep -Fxq "Icon=$panel" "$entry"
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
panel_service="$app.Integration"
source "$scripts/test-reader.sh"

database="$work/upgrade.sqlite3"
launcher=(env LD_BIND_NOW=1 "FEEDLIZARD_DB_PATH=$database" feedlizard)
source "$scripts/test-upgrade.sh"
