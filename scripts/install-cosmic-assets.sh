#!/usr/bin/env bash
# Linux libcosmic looks up the Cosmic theme at run time. Use its own pinned
# icons as a fallback on desktops that don't include the theme.
set -euo pipefail
icons=$1/Cosmic
notices=$2
cosmic=${FEEDLIZARD_LIBCOSMIC:-}
if [[ -z $cosmic ]]; then
    host=$(rustc -vV | sed -n 's/^host: //p')
    cosmic=$(cargo metadata --format-version 1 --locked --offline --filter-platform "$host" |
        python3 -c 'import json, pathlib, sys
pkg, = [p for p in json.load(sys.stdin)["packages"] if p["name"] == "libcosmic"]
print(pathlib.Path(pkg["manifest_path"]).parent)')
fi
install -Dm644 "$cosmic/cosmic-icons/index.theme" "$icons/index.theme"
for section in freedesktop extra; do
    cp -R "$cosmic/cosmic-icons/$section/scalable" "$icons/"
done
install -Dm644 "$cosmic/LICENSE" "$notices/libcosmic-LICENSE"
install -m644 "$cosmic/iced/LICENSE" "$notices/iced-LICENSE"
install -m644 "$cosmic/res/open-sans/LICENSE" "$notices/OpenSans-LICENSE"
install -m644 "$cosmic/res/noto/LICENSE" "$notices/NotoSansMono-LICENSE"
install -m644 "$cosmic/cosmic-icons/LICENSE" "$notices/Cosmic-Icons-LICENSE"
install -m644 "$cosmic/cosmic-icons/README.md" "$notices/Cosmic-Icons-README.md"
