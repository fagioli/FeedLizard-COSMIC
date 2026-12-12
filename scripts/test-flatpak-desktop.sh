#!/usr/bin/env bash
# Run inside xvfb-run and dbus-run-session on a disposable account.
set -euo pipefail
scripts=$(cd "$(dirname "$0")" && pwd)
fixtures=$(realpath "$scripts/../fixtures/compatibility")
app=io.github.feedlizard.FeedLizard
root="$HOME/.var/app/$app"
if flatpak info --user "$app" >/dev/null 2>&1 || [[ -e "$root" ]]; then
    echo "This packaging test needs a disposable account with no FeedLizard installation or data." >&2
    exit 1
fi
flatpak install --user -y --noninteractive --no-related "$(realpath "$1")"
test -s "$(flatpak info --user --show-location "$app")/files/share/icons/Cosmic/index.theme"
database="$root/data/feedlizard/library.sqlite3"
launcher=(flatpak run --user --file-forwarding "$app")
# Exercise the document portal on both the first and the second invocation.
cold=(@@ "$fixtures/library.opml" @@)
warm=(@@ "$fixtures/atom.xml" @@)
source "$scripts/test-reader.sh"
