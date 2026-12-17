#!/usr/bin/env bash
# Run in a disposable Freedesktop SDK container with the checkout as cwd.
set -euo pipefail
id=io.github.fagioli.FeedLizard-COSMIC
arch=$(uname -m)
test "$arch" = "${ARCH:?expected runner architecture}"
case "$arch" in x86_64|aarch64) ;; *) exit 1 ;; esac
manifest="flatpak/$id.yml"
version=$(GITHUB_REF_NAME= scripts/release-version.sh)
runtime=26.08
grep -Fxq "runtime-version: '$runtime'" "$manifest"
# Updating a preinstalled SDK inside the container can fail with EXDEV.
# Install missing refs only, then let the builder fetch the pinned sources.
flatpak remote-add --system --if-not-exists flathub https://flathub.org/repo/flathub.flatpakrepo
for ref in org.freedesktop.Platform org.freedesktop.Sdk org.freedesktop.Sdk.Extension.rust-stable; do
    if ! flatpak info --system "$ref//$runtime" >/dev/null 2>&1; then
        flatpak install --system --noninteractive --no-related -y flathub "$ref//$runtime"
    fi
    flatpak info --system "$ref//$runtime"
done
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
commit=$(git -c safe.directory="$PWD" rev-parse HEAD)
xvfb-run -a flatpak-builder --repo="$work/repo" --disable-rofiles-fuse \
    --subject="Built from $commit" --default-branch=release --arch="$arch" \
    --state-dir="$work/state" "$work/app" "$manifest"
flatpak build-bundle --arch="$arch" --runtime-repo=https://flathub.org/repo/flathub.flatpakrepo \
    "$work/repo" "FeedLizard-$version-$arch.flatpak" "$id" release
