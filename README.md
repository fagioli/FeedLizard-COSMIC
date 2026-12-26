# FeedLizard

<img src="data/io.github.feedlizard.FeedLizard.svg" width="96" height="96" align="right" alt="">

FeedLizard is a native Linux reader for RSS, Atom and JSON Feed, built with
Rust and [libcosmic](https://github.com/pop-os/libcosmic). Follow sites in one
inbox, search saved articles offline and switch from scrolling to a two-page
spread when you want to settle into a long read. FeedLizard
remembers where you left off in each story, including separate positions for
the feed excerpt and the full article.

Your library lives on your computer. There’s no account to create, no advertising
and no telemetry.

[Download 1.0.0 stable](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.0.0) · [Try 1.1 RC1 (build 2)](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.1.0-rc.1.2) · [Report a bug](https://github.com/fagioli/FeedLizard-COSMIC/issues/new?template=bug.yml)

## Read a story like a book in 1.1

Press **F11** in a long article. Drag the edge of a page with your mouse or
finger, then pull it back to cancel. Prefer the keyboard? Use **←** and **→**.
Choose **Lightweight**, **Realistic** or **Instant** in **Preferences → Reading**.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/screenshots/feedlizard-page-turn.png">
  <img src="docs/screenshots/feedlizard-book-view.gif" alt="A page curls back to reveal the next passage in FeedLizard’s sepia Book View" width="720">
</picture>

[Pages beside the library](docs/screenshots/feedlizard-pages.png) · [Two-page spread on COSMIC](docs/screenshots/feedlizard-spread.png) · [Still image of the page turn](docs/screenshots/feedlizard-page-turn.png)

### Help test 1.1 RC1

[Back up your library](https://github.com/fagioli/FeedLizard-COSMIC/blob/v1.1.0-rc.1.2/docs/DISTRIBUTION.md#repository-retention-and-rollback)
before trying RC1. The Debian package upgrades your native library.
The 1.1 Flatpak uses a [different library folder from 1.0](https://github.com/fagioli/FeedLizard-COSMIC/blob/v1.1.0-rc.1.2/docs/DISTRIBUTION.md#moving-a-library-from-the-10-flatpak).

[Try the five-minute reading test](https://github.com/fagioli/FeedLizard-COSMIC/blob/v1.1.0-rc.1.2/docs/TESTING.md)
and tell us whether your place survives a restart. We especially welcome
reports from System76 owners, touchscreen users and people reading on battery.

**Changing display scale on COSMIC?** Leave Book View with **F11** first,
adjust the scale, then press **F11** again. On our Pop!_OS test VM, changing
scale while fullscreen could clip a page until we reopened Book View.

## Source code and development

The `main` branch tracks stable 1.0. Browse the [1.1 development branch](https://github.com/fagioli/FeedLizard-COSMIC/tree/codex/reading-experience)
or [follow the commit history](https://github.com/fagioli/FeedLizard-COSMIC/commits/codex/reading-experience/).

| Release | Source code | Build and package tests |
| --- | --- | --- |
| [1.1 RC1 (build 2)](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.1.0-rc.1.2) | [`698dda4`](https://github.com/fagioli/FeedLizard-COSMIC/tree/v1.1.0-rc.1.2) | [RC1 workflow](https://github.com/fagioli/FeedLizard-COSMIC/actions/runs/52010304493) |
| [1.1 Beta 4](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.1.0-beta.4) | [`3cd07d3`](https://github.com/fagioli/FeedLizard-COSMIC/tree/v1.1.0-beta.4) | [Beta 4 workflow](https://github.com/fagioli/FeedLizard-COSMIC/actions/runs/51221186623) |

## Install FeedLizard 1.0

**Upgrading or building from source?** Quit FeedLizard and
[back up your library folder](docs/DISTRIBUTION.md#repository-retention-and-rollback)
before the first launch. Version 1.0 shares its database format with the 1.0 release candidates (schema 5).
Version 1.0 Beta 4 and earlier need the original backup to reopen your library.

[Download FeedLizard 1.0 from GitHub Releases](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.0.0).
Choose one package for your computer. For most desktops, start with the Flatpak.

| Processor | Flatpak | Debian 13 or Ubuntu 26.04 |
| --- | --- | --- |
| Intel or AMD, 64-bit | `x86_64.flatpak` | `amd64.deb` |
| ARM, 64-bit | `aarch64.flatpak` | `arm64.deb` |

The [installation guide](docs/DISTRIBUTION.md) covers verification and setup.
If you run COSMIC in a virtual machine, [check for a compositor update](docs/DISTRIBUTION.md#cosmic-in-a-virtual-machine)
before minimizing windows. Older builds can restart the desktop on systems
using software rendering.

Please [report bugs](https://github.com/fagioli/FeedLizard-COSMIC/issues) with
your distribution, desktop, package and steps to reproduce the problem.

![FeedLizard showing subscriptions, the article list and the reader side by side](docs/screenshots/feedlizard-library.png)

[Light appearance](docs/screenshots/feedlizard-light.png) · [First launch](docs/screenshots/feedlizard-welcome.png)

## COSMIC panel applet

The [optional FeedLizard applet](docs/APPLET.md) shows the unread count on
your panel or dock. Open the menu to jump to Unread, choose a folder or
refresh feeds. When the reader closes, the badge clears and the menu offers
to launch it again.

Starting with **1.0 Beta 3**, the **.deb** includes both the reader and the
applet. If you use the Flatpak reader, [install the applet separately on the host](docs/APPLET.md#flatpak-reader).
You choose whether to add it to your panel in COSMIC Settings.

## Make it yours

- **Discover Feeds** has the same 324 feeds as FeedLizard for iOS. Each of the
  21 topics has an icon and a feed count. Search the whole directory or open
  a topic to narrow your search. Press **Esc** to go back to the topics.
  You can pick feeds across topics and add them together. Browsing works offline.
- **Add a Feed** accepts a feed URL or a website address. If a site offers
  several feeds, you can choose which one to follow.
- **Import OPML** brings over subscriptions and folders from another reader.
  Refresh to fetch the articles. You can export a copy from **Preferences**.
- **Manage Feed** lets you rename a subscription or move it into a folder.
  Right-click the feed in the sidebar to get there.

Refresh manually or choose a 15, 30, 60 or 120 minute interval in
**Preferences**. Automatic refresh runs while the app is open. In **Unread**
and **Library**, a button lets you bring in new stories when you’re ready.

## Read at your own pace

Keep your feeds, headlines and article side by side on a wide screen. Tile the
window to use a single pane. Switch between **Scroll** and **Pages**, or open
**Book View** for full-screen reading. The number of pages shown depends on
the space available. Change the text size from 80% to 160% and choose the system,
light or dark appearance in **Preferences**.

For a feed that only includes a summary, choose **Full article** to fetch the
publisher’s page. You can switch back to **Feed text**. Offline, you can
search and read the text saved from feeds. Full articles and uncached images
may need a connection.

### Keyboard shortcuts

Use these outside text fields. With an article open, J and K open the
neighboring article directly.

| Keys | Action |
| --- | --- |
| J / K | Move to the next or previous article |
| Enter | Open the selection |
| S / M | Toggle the selected article’s star or read status |
| F | Switch between feed text and the full article |
| O / Ctrl+Shift+C | Open the original in your browser or copy its link |
| F11 | Toggle Book View |
| ← / → | Turn pages in Pages or Book View |
| Ctrl+Plus / Ctrl+Minus / Ctrl+0 | Enlarge, reduce or reset article text |
| Ctrl+F or / | Search all articles |
| R or Ctrl+R | Refresh feeds |
| Ctrl+1 / Ctrl+2 / Ctrl+3 | Open Unread, Library or Starred |
| Ctrl+N / Ctrl+D | Add a feed or open Discover Feeds |
| Ctrl+O | Import OPML |
| Ctrl+, | Open Preferences |
| Esc | Close a dialog, exit Book View, clear search or go back |

## Keep a copy of your subscriptions

An OPML export is a portable, readable file. Keep it private if any of your
feed URLs contain access tokens.

For an encrypted copy, open **Preferences → Nostr Backup**. Generate a dedicated
key or use an existing Nostr private key. **Save the private key somewhere safe
before you continue.** FeedLizard can’t recover it. Select **Back Up Now** to
send an encrypted snapshot to five relays. FeedLizard reports how many confirmed
receipt. To restore, choose a snapshot, review the proposed changes and confirm
the merge. Restore adds missing feeds and keeps your existing subscriptions
unchanged. A single valid copy is enough.

Both methods cover subscriptions, folders and custom names. Reading history,
stars and saved articles stay on your device. Each Nostr backup is manual.
Relays can see metadata such as the public key and timing, and may discard
backups. See the [snapshot protocol](docs/NOSTR_BACKUP_PROTOCOL.md) for details.

## Build from source

Use Rust 1.93 or newer on a Linux desktop running Wayland or X11.
On Fedora, install the build dependencies with

```sh
sudo dnf install git rust cargo gcc pkgconf-pkg-config libxkbcommon-devel wayland-devel
```

From the repository root, build and launch FeedLizard with

```sh
cargo run --locked --release -p feedlizard-app
```

File pickers use the desktop portal. Optional Nostr backup needs a working
Secret Service or Secret portal. For fallback icons on other desktops and
development commands, see [Contributing](CONTRIBUTING.md). Package builders
can follow the [distribution guide](docs/DISTRIBUTION.md).

## Your data and desktop

The SQLite library contains subscriptions, article text, read status and
stars. FeedLizard can fetch site icons, thumbnails and article pages for
missing previews while you browse, even with manual feed refresh. Publishers
and image hosts can see those requests.

Native builds use the following locations unless you override the corresponding
XDG directories.

| Data | Default location |
| --- | --- |
| Library | `~/.local/share/feedlizard/library.sqlite3` |
| Preferences | `~/.config/feedlizard/` |
| Image cache | `~/.cache/feedlizard/images/` |

Use `feedlizard --unread`, `feedlizard --starred` or `feedlizard --add-feed`
to open a particular view. The app also accepts local feed and OPML files.
A [session D-Bus interface](docs/DESKTOP_INTEGRATION.md) lets desktop tools
display unread counts and open the reader.

## Project

See [Contributing](CONTRIBUTING.md) to report bugs or propose changes. Please
[report security issues privately](SECURITY.md).

FeedLizard’s source is licensed under [MPL 2.0](LICENSE). See
[branding](TRADEMARKS.md) and [third-party notices](THIRD_PARTY_NOTICES.md)
for the artwork and dependencies.
