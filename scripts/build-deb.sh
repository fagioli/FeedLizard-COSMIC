#!/usr/bin/env bash
# Run on the target distribution and architecture from the checkout root.
set -euo pipefail

version=$(scripts/release-version.sh)
arch=$(dpkg --print-architecture)
output_dir=${1:-dist}
mkdir -p "$output_dir"
output_dir=$(realpath "$output_dir")
# The asset helpers read metadata for both packages in offline mode.
if [[ -z ${FEEDLIZARD_LIBCOSMIC:-} || -z ${FEEDLIZARD_COSMIC_PANEL:-} ]]; then
    cargo fetch --locked --target "$(rustc -vV | sed -n 's/^host: //p')"
fi
if [[ -z ${FEEDLIZARD_BINARY:-} ]]; then
    cargo build --locked --release -p feedlizard-app
fi
binary=$(realpath "${FEEDLIZARD_BINARY:-${CARGO_TARGET_DIR:-target}/release/feedlizard}")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$work/package
app_id=io.github.fagioli.FeedLizard-COSMIC

exe="$root/usr/libexec/feedlizard/feedlizard"
install -Dm755 "$binary" "$exe"
# dpkg-shlibdeps can miss symbol versions unavailable in the container,
# including libm symbols from a newer Fedora toolchain.
if ! ldd -r "$exe" >"$work/linked" 2>&1 || grep -Eq 'not found|undefined symbol' "$work/linked"; then
    cat "$work/linked" >&2
    exit 1
fi
install -d "$root/usr/bin"
cat > "$root/usr/bin/feedlizard" <<'LAUNCH'
#!/bin/sh
export XDG_DATA_DIRS="${XDG_DATA_DIRS:-/usr/local/share:/usr/share}:/usr/share/feedlizard"
exec /usr/libexec/feedlizard/feedlizard "$@"
LAUNCH
chmod 755 "$root/usr/bin/feedlizard"
install -Dm644 "data/$app_id.desktop" "$root/usr/share/applications/$app_id.desktop"
install -Dm644 "data/$app_id.metainfo.xml" "$root/usr/share/metainfo/$app_id.metainfo.xml"
install -Dm644 "data/io.github.feedlizard.FeedLizard.svg" "$root/usr/share/icons/hicolor/scalable/apps/$app_id.svg"
install -Dm644 "data/io.github.feedlizard.FeedLizard.png" "$root/usr/share/icons/hicolor/512x512/apps/$app_id.png"
docs=$root/usr/share/doc/feedlizard
install -Dm644 LICENSE "$docs/copyright"
install -m644 THIRD_PARTY_NOTICES.md TRADEMARKS.md "$docs/"
scripts/install-cosmic-assets.sh "$root/usr/share/feedlizard/icons" "$docs"
scripts/stage-deb-applet.sh "$root" "$docs"

cd "$work"
mkdir -p debian "$root/DEBIAN"
package_version=${version/-/\~}-3
maintainer='Brian Fagioli <63678176+fagioli@users.noreply.github.com>'
cat > debian/control <<CONTROL
Source: feedlizard
Section: net
Priority: optional
Maintainer: $maintainer
Homepage: https://github.com/fagioli/FeedLizard-COSMIC

Package: feedlizard
Architecture: any
Conflicts: feedlizard-applet
Replaces: feedlizard-applet
Depends: \${shlibs:Depends}, libwayland-client0, libwayland-cursor0, libx11-6, libx11-xcb1, libxi6, libxkbcommon-x11-0, ca-certificates
Recommends: default-dbus-session-bus | dbus-session-bus, xdg-desktop-portal, xdg-desktop-portal-backend, xdg-utils
Suggests: gnome-keyring
Description: Native RSS, Atom, and JSON Feed reader
 Read feeds offline, import OPML subscriptions and optionally back them up
 using encrypted Nostr snapshots.
 Includes an optional COSMIC panel applet for unread counts and quick access.
CONTROL
cat > debian/changelog <<CHANGELOG
feedlizard ($package_version) unstable; urgency=medium

  * Bundle the FeedLizard reader and optional COSMIC panel applet.

 -- $maintainer  $(date -R)
CHANGELOG
# The display backends also dlopen libraries listed explicitly above.
dpkg-shlibdeps "$exe" "$root/usr/bin/feedlizard-applet"
dpkg-gencontrol -P"$root"
# GitHub normalizes tildes in release asset names. Keep checksums portable.
file_version=${package_version/\~/.}
dpkg-deb --root-owner-group --build "$root" "$output_dir/feedlizard_${file_version}_${arch}.deb"
