# FeedLizard for the COSMIC panel

See your unread count in the panel. Open the popup to jump to Unread, open a
folder, or refresh your feeds. If the reader is closed, use the popup to
launch it. Counts come from the running reader over the
[session bus](DESKTOP_INTEGRATION.md). The applet needs no access to the
library database.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="screenshots/feedlizard-panel-dark.png">
  <img src="screenshots/feedlizard-panel-light.png" width="376" alt="FeedLizard on a COSMIC panel with 27 unread articles, five folders and a refresh control">
</picture>

The badge shows up to 99 unread articles, then `99+`. The popup shows
the total and up to five folders with the most unread articles. Articles
outside those folders still count toward the total. Refresh requests go to
the reader, which handles network access and reports any feed errors.

With matching 1.1 Beta 2 or later builds of the reader and applet, **Read Later**
opens your queue and a spinner shows refresh activity. To include up to
three unread titles, enable panel previews in the reader’s library preferences.
Previews are off by default. Any desktop client that can query the integration
service can see those titles while previews are on. Desktop alerts are
configured separately and work without the applet.

When the reader is minimized, **Open FeedLizard**, **Unread** and folder
clicks ask COSMIC to bring it back. **Refresh** leaves it in the background.
This requires the RC2 reader, applet and applet desktop entry or later. If you
upgraded while the applet was running, sign out and back in or remove and
re-add the applet in COSMIC Settings.

**1.0 Beta 3 and later** include the applet in the Debian package. Opening a
folder directly requires a Beta 3 or newer reader. With a separately installed
applet, Beta 2 supports counts, opening Unread and refreshing feeds.

## Native Debian package

`scripts/build-deb.sh` builds one `feedlizard` package with the reader and
host applet. [Install it with APT](DISTRIBUTION.md#native-debian-format-package).
APT replaces the separate `feedlizard-applet` package from the two-package
preview during the upgrade. If you installed a local copy instead,
[uninstall it](#remove-it) first so it won’t shadow the bundled applet.

Installation leaves your panel layout unchanged. Skip the separate installers
below and [add the applet in COSMIC Settings](#add-it-to-the-panel).

## Flatpak reader

The applet runs on the host. Use [the 1.1.0 applet source](https://github.com/fagioli/FeedLizard-COSMIC/tree/v1.1.0) with the 1.1.0 Flatpak. For the older 1.0.0 Flatpak, use
[the 1.0.0 applet source](https://github.com/fagioli/FeedLizard-COSMIC/tree/v1.0.0).
Builds from this branch look for the [new application ID](DISTRIBUTION.md#application-identity-and-channel).
The panel entry keeps its original name, so only install one applet version.
Choose **one** of the two methods below to
install only the applet alongside your Flatpak. Run the commands from the
repository root using the reader’s
[Rust and system build dependencies](DISTRIBUTION.md#native-debian-format-package).

### Install for your account

```sh
scripts/install-applet.sh
```

This installs the applet in `~/.local/bin` and its desktop entry and icon in
`~/.local/share`. The panel gets the absolute executable path, so you can
leave your shell's search path alone.

For a custom prefix, run `PREFIX=/absolute/path scripts/install-applet.sh`.
COSMIC needs to see that prefix's `share` directory in its XDG data paths.
Package maintainers can use `DESTDIR` to stage the files and
`FEEDLIZARD_APPLET_BINARY` to supply an already built executable.

### Build an applet-only Debian package

On a Debian-based host, build for the local architecture. Use a directory
that contains just one version of the applet package.

```sh
scripts/build-applet-deb.sh dist
sudo apt install ./dist/feedlizard-applet_*_"$(dpkg --print-architecture)".deb
```

## Add it to the panel

1. Open **COSMIC Settings → Desktop → Panel → Configure panel applets**.
2. Choose **Add applet**, search for **FeedLizard**, and place it in the
   desired section. Reopen Settings if it was open during installation.
3. Start FeedLizard and check the count against the reader's Unread view.

With the popup focused, use **Tab** and **Shift+Tab** to move through
the controls, **Enter** to activate one and **Escape** to close the popup.
The badge disappears when you catch up. Open the menu to distinguish
an empty inbox from a closed reader.

The [COSMIC applet entry](https://github.com/pop-os/cosmic-applet-template/blob/main/resources/app.desktop)
keeps the applet out of the application launcher. The
[panel supplies its orientation](https://github.com/pop-os/cosmic-panel/blob/master/cosmic-panel-bin/src/space/applets.rs)
when it starts the applet, so the same installation works on horizontal
and vertical panels.

## Remove it

Remove FeedLizard from the panel in COSMIC Settings. **For the combined
`feedlizard` package, stop here.** The reader and applet share that package.

For a separate installation, use the command that matches your method.

- **Local install** — Run `scripts/install-applet.sh --uninstall` from the
  checkout with the same `PREFIX` if you customized it.
- **Applet-only package** — Run `sudo apt remove feedlizard-applet`.

Both commands leave the reader and your library in place.

## COSMIC Flatpak distribution

The reader and applet use the [Made for COSMIC identifiers](https://github.com/pop-os/libcosmic#made-for-cosmic-flatpak-ids)
in their separate AppStream files. The desktop IDs stay the same.
The installed applet still runs on the host, including with a Flatpak reader.

[Issue 9](https://github.com/fagioli/FeedLizard-COSMIC/issues/9) also tracks
a potential standalone applet for the [COSMIC Flatpak repository](https://github.com/pop-os/cosmic-flatpak).
Before distributing one, test an applet-only build with the COSMIC base app,
Wayland and session bus access limited to the required names. A running reader
exposes `io.github.fagioli.FeedLizard-COSMIC.Integration`. Starting a closed
reader currently depends on host commands that a sandbox cannot assume are
installed. Verify a desktop activation path for both native and Flatpak
readers without granting unrestricted host commands or home access.

Check panel discovery, cold launch, unread counts, folder opening, refresh
and removal in a clean COSMIC session. Test replacement of a host install
separately to avoid duplicate panel entries.

## Developer checks

The two integration tests below start private D-Bus sessions with
`dbus-run-session`. They exercise reader replacement, stale clicks,
temporary service name conflicts and recovery after a failed library read.

```sh
cargo test --locked -p feedlizard-applet -- --ignored --exact bus::tests::reader_lifecycle
cargo test --locked -p feedlizard-integration -- --ignored --exact tests::service_recovers
```
