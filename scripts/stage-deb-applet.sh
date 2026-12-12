#!/usr/bin/env bash
# Both the native reader and the Flatpak companion use this exact panel entry.
set -euo pipefail
root=$1
docs=$2
PREFIX=/usr DESTDIR="$root" scripts/install-applet.sh

exe=$root/usr/bin/feedlizard-applet
if ! linked=$(ldd -r "$exe" 2>&1) || grep -Eq 'not found|undefined symbol' <<<"$linked"; then
    printf '%s\n' "$linked" >&2
    exit 1
fi

panel=${FEEDLIZARD_COSMIC_PANEL:-}
if [[ -z $panel ]]; then
    panel=$(cargo metadata --locked --offline --format-version 1 --filter-platform "$(rustc -vV | sed -n 's/^host: //p')" |
        python3 -c 'import json, pathlib, sys
pkg, = [p for p in json.load(sys.stdin)["packages"] if p["name"] == "cosmic-panel-config"]
print(pathlib.Path(pkg["manifest_path"]).parent.parent)')
fi
install -m644 "$panel/LICENSE.md" "$docs/cosmic-panel-LICENSE.md"
