#!/usr/bin/env bash
# Build the optional host-side applet separately from the reader.
set -euo pipefail

version=$(scripts/release-version.sh)
package_version=${version/-/\~}-1
arch=$(dpkg --print-architecture)
output_dir=${1:-dist}
mkdir -p "$output_dir"
output_dir=$(realpath "$output_dir")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
root=$work/package
docs=$root/usr/share/doc/feedlizard-applet
install -Dm644 LICENSE "$docs/copyright"
install -m644 THIRD_PARTY_NOTICES.md TRADEMARKS.md "$docs/"
# Keep the toolkit and font notices. COSMIC already supplies the icon theme.
# The shared helper resolves metadata for the full workspace offline.
if [[ -z ${FEEDLIZARD_LIBCOSMIC:-} ]]; then
    cargo fetch --locked --target "$(rustc -vV | sed -n 's/^host: //p')"
fi
scripts/install-cosmic-assets.sh "$work/icons" "$docs"
scripts/stage-deb-applet.sh "$root" "$docs"

cd "$work"
mkdir -p debian "$root/DEBIAN"
maintainer='Brian Fagioli <63678176+fagioli@users.noreply.github.com>'
cat > debian/control <<CONTROL
Source: feedlizard-applet
Section: net
Priority: optional
Maintainer: $maintainer
Homepage: https://github.com/fagioli/FeedLizard-COSMIC

Package: feedlizard-applet
Architecture: any
Depends: \${shlibs:Depends}, libwayland-client0, libwayland-cursor0, libxkbcommon0
Suggests: cosmic-panel, feedlizard | flatpak
Description: FeedLizard unread counts for the COSMIC panel
 View unread article counts and open feeds from the COSMIC desktop.
 The reader can be installed as a native app or a Flatpak.
CONTROL
cat > debian/changelog <<CHANGELOG
feedlizard-applet ($package_version) unstable; urgency=medium

  * Package the optional FeedLizard panel applet.

 -- $maintainer  $(date -R)
CHANGELOG
dpkg-shlibdeps "$root/usr/bin/feedlizard-applet"
dpkg-gencontrol -P"$root"
file_version=${package_version/\~/.}
dpkg-deb --root-owner-group --build "$root" "$output_dir/feedlizard-applet_${file_version}_${arch}.deb"
