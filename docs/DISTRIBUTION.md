# FeedLizard Linux distribution

FeedLizard uses [GitHub](https://github.com/fagioli/FeedLizard-COSMIC) for source,
CI and releases. It uses libcosmic on both Wayland and X11. The app ships its
own fallback icons so it can run outside the COSMIC desktop.

## Version and release gate

The application version is the workspace package version in the root
`Cargo.toml`. The graphical application inherits it, AppStream carries the same machine version, tags
are `vVERSION`, and release filenames derive from that tag. The
`scripts/release-version.sh` gate rejects a mismatched tag or AppStream entry.

Pushes to main and pull requests run formatting, tests, Clippy, release builds
and dependency checks. Relevant changes to main also trigger Flatpak validation.
Beta, RC, and stable 1.x tags must match the workspace version.
The release workflow checks dependency policy again before publishing.
A replacement RC build adds a numeric suffix, for example `1.1.0-rc.1.2`
for RC1 build 2. This preserves the original tag and Debian upgrade order.
Only beta and RC builds are marked as GitHub prereleases. Each release contains
architecture-specific bundles and checksums generated from those bundles.
Add installation or upgrade instructions in `docs/releases/VERSION.md`
before tagging. If the file is missing or empty, GitHub generates the notes.

## Application identity and channel

The [1.0.0 downloads](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.0.0)
use `io.github.feedlizard.FeedLizard` and Freedesktop 25.08. Builds from this
branch use `io.github.fagioli.FeedLizard-COSMIC` and Freedesktop 26.08.
Both use the GitHub Flatpak branch `release`. FeedLizard has no self-updater.
Use a matching reader and panel applet. Native builds keep their existing
library path and Secret Service lookup.

### Moving a library from the 1.0 Flatpak

Flatpak treats the new ID as a separate application. If you are starting
fresh, skip this section. To keep an existing library, quit both copies,
[back up the original folder](#repository-retention-and-rollback), then copy
the data before opening the new build. These commands refuse to replace an
existing destination. Run them on the host with both apps closed.

```sh
(
  set -eu
  umask 077
  old="$HOME/.var/app/io.github.feedlizard.FeedLizard/data/feedlizard"
  new="$HOME/.var/app/io.github.fagioli.FeedLizard-COSMIC/data/feedlizard"
  test -f "$old/library.sqlite3"
  mkdir -p "$(dirname "$new")"
  mkdir "$new"
  cp -a "$old/." "$new/"
)
```

Check your folders, starred stories and reading position before removing the old
installation. The two copies are independent. Preferences and image caches
start fresh. If you use Nostr, make sure you have your private key stored
securely before switching. The new sandbox may require you to enter it again.
The library copy does not move private keys. Never share the database or keys
in a support request.

## COSMIC in a virtual machine

On some VMs without accelerated graphics, minimizing **any** window can
restart the COSMIC session and lose unsaved work. This affects both Debian
and Flatpak users because the guest desktop handles window management.
Until the guest is updated, switch workspaces instead of minimizing windows.

On Pop!_OS, save your work and run these commands **inside the VM**.

```sh
sudo apt update
sudo apt install --only-upgrade cosmic-comp
```

Restart the guest to load the updated compositor. There is no need to
reinstall FeedLizard. On other distributions, use the guest's package
manager to get a build of `cosmic-comp` that includes the
[software renderer fix](https://github.com/pop-os/cosmic-comp/commit/aef7e8ba4867202633d7aff5654893a368cf7c0c).

On Pop!_OS 26.04 ARM64, we reproduced the crash with `0681eaf` and verified
minimize and restore with `93efbab`. You can check the installed and available
package versions with `apt policy cosmic-comp`. If your distribution has
not shipped the fix, avoid minimizing windows until it does.

## Standalone bundle

Install a downloaded bundle for your architecture.

```sh
flatpak install --user ./FeedLizard-VERSION-ARCH.flatpak
```

Flatpak can fetch the required Freedesktop runtime if it is missing. Verify the
download first with `sha256sum --ignore-missing -c SHA256SUMS` in the directory
containing the downloaded assets and checksum file.

The 1.1 Flatpak allows networking and Wayland, with X11 fallback and shared IPC for X11 compatibility. The application
ID grants the session bus name used for single-instance actions. File forwarding
uses the document portal. The app requires a working desktop portal backend for
file dialogs.

The Flatpak contains the reader only. On COSMIC, you can install the
[optional panel applet on the host](APPLET.md#flatpak-reader) with
`scripts/install-applet.sh` or build a separate `feedlizard-applet` package
with `scripts/build-applet-deb.sh`.

### Rebuilding the Flatpak

Run these commands from the checkout root with Flatpak Builder and a user
Flathub remote installed.

```sh
flatpak install --user flathub org.freedesktop.Platform//26.08 org.freedesktop.Sdk//26.08 org.freedesktop.Sdk.Extension.rust-stable//26.08
flatpak-builder --user --force-clean --repo=flatpak/repo --default-branch=release flatpak/build flatpak/io.github.fagioli.FeedLizard-COSMIC.yml
```

Flatpak Builder downloads the sources in `flatpak/cargo-sources.json` before
the sandboxed `cargo build --frozen` step. After changing `Cargo.lock`, regenerate
that file on Linux with the pinned Flatpak Cargo generator. Use Git sources
so the pinned Iced and Cosmic Icons submodules are present.

```sh
generator=$(mktemp --suffix=.py)
curl -fsSL https://raw.githubusercontent.com/flatpak/flatpak-builder-tools/9d86d336a39b9af38b86f114b6ce5820fe260f91/cargo/flatpak-cargo-generator.py -o "$generator"
echo "0a2db6be87d75910facef28ab46d4d6460802e8419ab850d0caa6a364d26b380  $generator" | sha256sum -c -
uv run --script "$generator" Cargo.lock -o flatpak/cargo-sources.json
rm "$generator"
```

## Native Debian-format package

Debian 13 (Trixie) and Ubuntu 26.04 use the same `feedlizard` package per
architecture (amd64 or arm64). Starting with **1.0 Beta 3**, a single package
installs both the reader and the optional COSMIC panel applet.

To build that file, install Rust 1.93 or later, `build-essential`, `git`,
`pkg-config`, `python3`, `libxkbcommon-dev` and `libwayland-dev`. Run
`scripts/build-deb.sh` at the checkout root. The package appears in `dist/`.

If you installed the applet locally, [remove the per-user copy](APPLET.md#remove-it)
first. Install or upgrade with APT from a directory containing one build
for your architecture.

```sh
sudo apt install ./feedlizard_*_"$(dpkg --print-architecture)".deb
```

When upgrading the two-package preview, APT removes the old
`feedlizard-applet` package because `feedlizard` now owns those files.
The bundled applet needs no separate install and leaves the panel layout
unchanged. [Add it in COSMIC Settings](APPLET.md#add-it-to-the-panel) if
you want it.

The native app uses the user's normal XDG data directory. To bring over
subscriptions from the Flatpak, export OPML there and import it in the native
app. OPML carries subscriptions and folders. Read and starred state belongs
to the original library.

The reader launcher forwards all arguments and appends a private Cosmic
icon directory to `XDG_DATA_DIRS`.

Release CI builds the executables inside Debian 13 to keep their glibc and libm
requirements compatible with the baseline. The package declares libraries
opened dynamically by the display backends, including `libxkbcommon-x11-0`,
alongside dependencies inferred by `dpkg-shlibdeps`. Clean Debian 13 and Ubuntu
26.04 containers install the resulting package on each architecture.

### Desktop tests

Use a disposable login without an existing FeedLizard installation or library.
Run the native test after installing the package. The Flatpak test installs
the supplied bundle into the disposable account.

```sh
xvfb-run -a dbus-run-session -- scripts/test-deb-desktop.sh
xvfb-run -a dbus-run-session -- scripts/test-flatpak-desktop.sh ./FeedLizard-VERSION-ARCH.flatpak
```

Both tests open OPML, forward Atom to the running window, exercise launcher
actions, read and star an article, then quit and reopen to verify persistence.
They also import a synthetic library from 1.0.0 into a separate test database
and launch the packaged reader twice. Both launches must preserve folders,
feeds, stars, reading positions and search results. The test checks database
integrity and confirms that one usable pre-upgrade backup remains.

## Updateable repository

The repository is an ordinary signed Flatpak/OSTree archive, not a proprietary
update service. `FeedLizard.flatpakref`, generated with
`scripts/make-flatpakref.sh`, contains the repository URL, `release` branch,
runtime repository, and base64 production public key. Users then install with:

```sh
flatpak install --user FeedLizard.flatpakref
flatpak update io.github.fagioli.FeedLizard-COSMIC
```

A local disposable-key repository is used for architecture and update tests.
Production publication remains disabled until a long-lived signing key is
explicitly authorized.

GitHub Pages can serve the static repository over HTTPS, but its documented
deployed-site size limit makes it appropriate only while the repository remains
small. Publication must enforce a conservative size gate and retain GitHub
Release bundles as the durable fallback. The repository URL is metadata-only,
so a later move to a custom domain or object/static hosting does not require an
application change. Do not couple update behavior to GitHub Pages.

## Production signing model

Use a dedicated offline-generated OpenPGP signing key solely for FeedLizard's
Flatpak repository. The public key is embedded in the `.flatpakref` and offered
with repository installation. The private key must never enter source, release
assets, logs, pull requests, or developer databases. CI should import it only
inside a protected release environment from an encrypted Actions secret, use
least-privilege release permissions, and destroy its temporary keyring when the
job ends.

Keep two encrypted offline backups of the private key in separate controlled
locations plus a recorded revocation certificate and key fingerprint. Losing
the key prevents trustworthy updates for existing repository users; compromise
requires publishing a signed transition where possible, rotating the public
key, and clearly instructing users to re-add the repository. Rotation should be
planned before expiry, with an overlap release signed according to Flatpak's
supported trust-transition procedure.

Required protected-environment secrets are conceptually:

- `FLATPAK_GPG_PRIVATE_KEY`: armored private signing key;
- `FLATPAK_GPG_KEY_ID`: exact signing fingerprint;
- `FLATPAK_GPG_PUBLIC_KEY`: armored public key for `FeedLizard.flatpakref`.

No production key is generated by repository tooling.

## Repository retention and rollback

**Before opening a new build for the first time**, quit FeedLizard and copy
your entire library folder to a safe location. Use the same package format
when you upgrade. Each format has its own library.

| Installation | Library folder |
| --- | --- |
| Flatpak 1.1 (including betas and release candidates) | `~/.var/app/io.github.fagioli.FeedLizard-COSMIC/data/feedlizard/` |
| Flatpak 1.0.0 | `~/.var/app/io.github.feedlizard.FeedLizard/data/feedlizard/` |
| Native package or source build | `~/.local/share/feedlizard/` or `$XDG_DATA_HOME/feedlizard/` if set |

If you set `FEEDLIZARD_DB_PATH`, back up that file and any accompanying
`-wal` and `-shm` files instead.

**FeedLizard 1.1.0, its release candidates and 1.1 Betas 2 through 4 use schema 11.** No database migration
is needed between these builds. This version of the schema records up to 500 recent
articles and the last reading session in the local library. Before changing
an existing database, FeedLizard uses the SQLite backup API and checks
the integrity and version of the copy. The sibling file is named
`<library>.pre-v<old version>-<unique suffix>.sqlite3`. Failure to create
or verify the copy stops the upgrade. The copy is unencrypted and remains
until you remove it. Clearing History does not erase prior backups.

To go back, quit FeedLizard, set aside the newer database and its WAL and
SHM files, and copy the verified backup for the older version into place
under the original database name. Launch the corresponding older build.

Schema 10 keeps formatted feed
descriptions separate from list previews. The first refresh after upgrading
requests a new copy of feeds with previously flattened descriptions.
Only entries still in those feeds can be repaired from the feed itself.

Schema 9 added favorite, notification
and archived feed flags, reading-state timestamps, offline retry state and
portable backup settings. Keep the entire pre-upgrade library if you may
return to Beta 1 or earlier.

**FeedLizard 1.1 Beta 1 upgrades the library to schema 8.** It adds a
sequence number for saved positions so Continue Reading can sort by recent
activity. It also adds a device-local Read Later queue with offline text
and a date index for Today. Schema 8 stores smart folder rules locally.
Upgrades preserve existing positions, but older versions did not record
their order. Those entries appear after new reading activity.

FeedLizard 1.0.0 and its release candidates use schema 5. Version 1.0 Beta 4 uses schema 4.
These versions cannot open schema 8. To downgrade, quit FeedLizard, set the
upgraded library aside, and restore the original backup before starting the
older version. That backup only includes changes made before the upgrade.
OPML and Nostr backups omit articles, reading history, stars, Read Later
and smart folders.

Flatpak/OSTree provides normal deployment rollback (`flatpak update --commit=…`
when the commit is still present). FeedLizard does not add a rollback system and
does not promise indefinite retention. Repository maintenance should preserve
the current release and a deliberately chosen rollback window for both
architectures, verify clients can update from the oldest retained deployment,
then run `flatpak build-update-repo --prune` only as a reviewed release operation.
Monitor repository size before each publication; never delete objects blindly.

## Architecture truthfulness

CI uses native GitHub-hosted x86-64 and aarch64 runners for build and test jobs.
Fedora aarch64 is the current native graphical runtime-validation environment.
Successful CI is build/test validation, not a claim of real x86-64 desktop or
multi-distribution runtime testing.
