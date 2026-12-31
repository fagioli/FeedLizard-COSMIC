#!/usr/bin/env bash
# Run inside xvfb-run and dbus-run-session on a disposable account.
set -euo pipefail
scripts=$(cd "$(dirname "$0")" && pwd)
fixtures=$(realpath "$scripts/../fixtures/compatibility")
app=io.github.fagioli.FeedLizard-COSMIC
root="$HOME/.var/app/$app"
if flatpak info --user "$app" >/dev/null 2>&1 || [[ -e "$root" ]]; then
    echo "This packaging test needs a disposable account with no FeedLizard installation or data." >&2
    exit 1
fi
flatpak install --user -y --noninteractive --no-related "$(realpath "$1")"
share="$(flatpak info --user --show-location "$app")/files/share"
test -s "$share/icons/Cosmic/index.theme"
grep -Fq '<id>com.system76.CosmicApplication</id>' "$share/metainfo/$app.metainfo.xml"
cmp "$scripts/../data/io.github.feedlizard.FeedLizard.svg" "$share/icons/hicolor/scalable/apps/$app.svg"
cmp "$scripts/../data/io.github.feedlizard.FeedLizard.png" "$share/icons/hicolor/512x512/apps/$app.png"
grep -Fxq "Icon=$app" "$share/applications/$app.desktop"
grep -Fq "x-scheme-handler/feedlizard;" "$share/applications/$app.desktop"
database="$root/data/feedlizard/library.sqlite3"
launcher=(flatpak run --user --file-forwarding "$app")
# Exercise the document portal on both the first and the second invocation.
cold=(@@ "$fixtures/library.opml" @@)
warm=(@@ "$fixtures/atom.xml" @@)
panel_service="$app.Integration"
source "$scripts/test-reader.sh"

database="$root/data/upgrade.sqlite3"
launcher=(flatpak run --user "--env=FEEDLIZARD_DB_PATH=$database" "$app")
source "$scripts/test-upgrade.sh"
