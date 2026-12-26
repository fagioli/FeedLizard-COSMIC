#!/usr/bin/env bash
# Run from the workspace root. DESTDIR stages files without changing Exec.
set -euo pipefail

if (( $# > 1 )) || [[ $# == 1 && $1 != --uninstall ]]; then
    echo "Usage: scripts/install-applet.sh [--uninstall]" >&2
    exit 2
fi
prefix=${PREFIX:-"$HOME/.local"}
if [[ $prefix != /* || $prefix == *[[:cntrl:]%=]* ]]; then
    echo "PREFIX must be an absolute path without control characters, % or =" >&2
    exit 2
fi
prefix=${prefix%/}
root=${DESTDIR:-}$prefix
id=io.github.feedlizard.FeedLizardApplet
exe=$root/bin/feedlizard-applet
entry=$root/share/applications/$id.desktop
metadata=$root/share/metainfo/$id.metainfo.xml
icons=$root/share/icons/hicolor
svg=$icons/scalable/apps/$id.svg
png=$icons/512x512/apps/$id.png

if [[ ${1:-} == --uninstall ]]; then
    rm -f -- "$entry" "$metadata" "$svg" "$png" "$exe"
    exit
fi

binary=${FEEDLIZARD_APPLET_BINARY:-}
if [[ -z $binary ]]; then
    cargo build --release --locked -p feedlizard-applet
    binary=${CARGO_TARGET_DIR:-target}/release/feedlizard-applet
fi

# The panel's PATH may omit ~/.local/bin. Escape the quoted executable for
# both the desktop entry's string parser and its Exec command parser.
escaped=$(printf '%s' "$prefix/bin/feedlizard-applet" | sed 's/\\/\\\\\\\\/g; s/["$`]/\\\\&/g')
desktop=$(mktemp)
trap 'rm -f "$desktop"' EXIT
sed '/^Exec=/d' "data/$id.desktop" > "$desktop"
printf 'Exec="%s"\n' "$escaped" >> "$desktop"
install -Dm755 "$binary" "$exe"
install -Dm644 data/io.github.feedlizard.FeedLizard.svg "$svg"
install -Dm644 data/io.github.feedlizard.FeedLizard.png "$png"
install -Dm644 "data/$id.metainfo.xml" "$metadata"
install -Dm644 "$desktop" "$entry"
