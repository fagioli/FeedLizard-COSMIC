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

## Install FeedLizard

[Download FeedLizard 1.1.0 stable](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.1.0)

**Before upgrading**, quit FeedLizard and [back up your library](docs/DISTRIBUTION.md#repository-retention-and-rollback).
The Debian package upgrades your existing native library. If you use the 1.0 Flatpak,
[copy your library](docs/DISTRIBUTION.md#moving-a-library-from-the-10-flatpak) before
opening 1.1 for the first time. The 1.1 Flatpak shares its library with the 1.1
betas and release candidates. Keep your original backup to return to 1.0 or 1.1 Beta 1.

Choose one package for your computer. For most desktops, start with the Flatpak.

| Processor | Flatpak | Debian 13 or Ubuntu 26.04 |
| --- | --- | --- |
| Intel or AMD, 64-bit | `x86_64.flatpak` | `amd64.deb` |
| ARM, 64-bit | `aarch64.flatpak` | `arm64.deb` |

The [installation guide](docs/DISTRIBUTION.md) covers verification and setup.
If you run COSMIC in a virtual machine, [check for a compositor update](docs/DISTRIBUTION.md#cosmic-in-a-virtual-machine)
before minimizing windows. Older builds can restart the desktop on systems
using software rendering.

[Try the five-minute Linux test](docs/TESTING.md) and tell us how it went,
even if everything worked. The 1.0 and 1.1 Flatpaks have [different application IDs](docs/DISTRIBUTION.md#application-identity-and-channel).

Please [report bugs](https://github.com/fagioli/FeedLizard-COSMIC/issues) with
your distribution, desktop, package and steps to reproduce the problem.
We especially welcome reports from System76 owners, touchscreen users and people reading on battery.

## Read a story like a book

Press **F11** in a long article. Drag a page with your mouse or finger,
or use the arrow keys to turn it. Pull back to cancel a turn. Choose
**Lightweight**, **Realistic** or **Instant** in **Preferences → Reading**.

<picture>
  <source media="(prefers-reduced-motion: reduce)" srcset="docs/screenshots/feedlizard-page-turn.png">
  <img src="docs/screenshots/feedlizard-book-view.gif" alt="A page curls back to reveal the next passage in FeedLizard’s sepia Book View" width="720">
</picture>

[Pages beside the library](docs/screenshots/feedlizard-pages.png) · [Two-page spread on COSMIC](docs/screenshots/feedlizard-spread.png) · [Still image of the page turn](docs/screenshots/feedlizard-page-turn.png)

[Library](docs/screenshots/feedlizard-library.png) · [Light appearance](docs/screenshots/feedlizard-light.png) · [First launch](docs/screenshots/feedlizard-welcome.png)

## COSMIC panel applet

The [optional FeedLizard applet](docs/APPLET.md) shows the unread count on
your panel or dock. Open the menu to jump to Unread, choose a folder or
refresh feeds. When the reader closes, the badge clears and the menu offers
to launch it again.

Since **1.0 Beta 3**, the **.deb** has included both the reader and the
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

### COSMIC and large libraries

Book View adjusts to live display scaling changes on COSMIC, keeping the page controls visible.

The panel applet now handles accessibility requests without crashing when COSMIC inspects its button.

Searches that match thousands of articles now fetch extra details only for
the requested page. The reader and panel applet carry separate Made for COSMIC
identifiers. Package tests check upgrades and rollback backups from 1.0.0.

### Turn a page

In **Pages** and **Book View**, drag either outer page edge with a finger
or mouse. Pull back before letting go to stay on the same page. Under
**Preferences → Reading → Page Turn Animation**, choose **Lightweight**
(the default), **Realistic** for a deeper curl, or **Instant**. When the
desktop reports reduced motion, turns are instant and your choice is saved.

### Preview a page or jump to a passage

In **Pages** or **Book View**, click the page number or press **G** to skim
a long article. Drag the slider, use the arrow keys, or type a page number.
For example, press **G**, type **12**, then press **Enter** to read page 12.
Use **Backspace** to correct a number. **Home** and **End** preview the first
and last pages. The heading shows the current section when available.

A small triangle under the slider marks where you started. Press **Enter**
to read from the preview or **Esc** to return to your original passage.
Skimming leaves your saved position alone until you confirm a jump.
After jumping to a page or section, click **Undo** or press **Ctrl+Z**
within ten seconds to go back, before turning another page.

A **Finished reading** check marks the end of the article. If another story
is available, choose it or press **J** when you’re ready to open it.

### Reading tools and library upgrades

Version 1.1.0, its release candidates and 1.1 Betas 2–4 use **schema 11**. Before upgrading an older
library, FeedLizard saves a verified, unencrypted SQLite copy beside it.
Keep that file private and make a separate backup before upgrading. FeedLizard 1.0
and 1.1 Beta 1 cannot open the upgraded database. Beta 1 used schema 8.

- **Connect Firefox…** on the welcome screen or under **Preferences →
  Browser integration** offers an optional feed picker. Press **Alt+Shift+L**
  in Firefox to find feeds, or right-click a link and choose **Open in
  FeedLizard**. Review the address before adding it. Use the [temporary Firefox test ZIP](firefox/README.md#temporary-installation)
  until a Mozilla-signed download is available.
- Click an article photo to enlarge it. Choose **Save Image…** (**Save…** in
  a narrow window) or press **Ctrl+S** and choose a new filename. The viewer
  saves the original file from the local cache, even offline. If the original
  has expired, it saves the full displayed image as a PNG. Zooming and
  panning never crop the saved file. Scroll to zoom, drag or use the arrows
  to pan, press **Ctrl+0** to fit and **Esc** to return to the article.
- **History** (Ctrl+8) lists the last 500 distinct stories you opened on
  this device. Clear History also forgets the last session. It preserves
  read status, reading positions, bookmarks and stars. A normal launch
  restores your last section or article. Opening an external link or using
  an explicit launch action takes priority.
- Press **?** or **F1** for keyboard shortcuts. Preferences includes high
  contrast light and dark appearances. Library search loads further
  results as you scroll.

For older stories saved as a single long line, the reader adds spacing
between groups of sentences, even offline. Refresh the feed and reopen
the story to recover the publisher’s paragraph breaks and links. If it
has dropped out of the feed, try **Full article**.

- Choose **Up next** at the end of a story, or press **J** to open the
  next article in the current list. Press **K** to go back one story.
  In Pages and Book View the last page has a separate next-story button.
  The arrows only turn pages. Previewing a headline leaves it unread.
- Press **Ctrl+F** while reading to find a word or phrase in the open article.
  The gold highlight marks the current result. Use **Enter** or **F3** to
  move forward and hold Shift to go back. Clear the field to return to
  where you started, or press **Esc** to stay at the match. Find works
  offline in Scroll, Pages and Book View. On narrow windows, look under **…**.
- Press **C** in Scroll, Pages or Book View to see the article's headings.
  Select a section or use the arrow keys and Enter. Esc closes Contents
  without moving your place. On narrow windows, find Contents under **…**.
  The control appears on articles with section headings.
- Simple data tables keep labels and values together. Pages turns between
  rows. Complex tables, including merged cells, keep the linear reading order.
- Right-click a subscription, open **Manage Feed**, then choose **Favorite**.
  **Morning Edition** (Ctrl+7) brings together today’s stories from those
  feeds. The newest story leads, followed by groups from the same publication
  and other headlines. The reading estimate covers the stories loaded so far.
  Press **V** to switch to a list without changing the rest of the library.
- Press **F10** while reading for Focus Mode. After four seconds the Book
  View toolbar hides. Move the pointer to the top or press Tab to reveal it.
  Press F10 to keep the toolbar visible or Esc to exit Book View.
- Choose **Undo** in the notification after marking stories read or
  removing a bookmark. An undone bookmark gets its offline text back.
  When unsubscribing, **Keep Saved Stories** retains stars and Read Later
  items. **Delete All** permanently removes all articles in that feed.
- Open **Preferences → Feed health, offline reading and alerts** to review
  recent failures and retry a feed. You can enable desktop alerts for favorite
  feeds or comma-separated headline keywords. Individual feeds have their
  own switch in Manage Feed. Choose an automatic refresh interval in
  Preferences. Alerts report a count and keep titles off the lock screen.
- The panel can open Read Later, indicate refresh activity and show the
  three latest unread titles when you explicitly enable previews.
  [Read how the panel shares data](docs/DESKTOP_INTEGRATION.md).

### Also in 1.1

- **Magazine view** (V) arranges articles in cards that adapt to the window.
  Choose the layout button beside search to switch views. The compact list
  is the default and FeedLizard remembers your choice. Use the arrow keys to
  move between cards, Enter to read, and Esc to return to the grid.
- **Smart folders** (Ctrl+Shift+F) keep a set of filters in the sidebar.
  For example, open Unread, choose the sliders beside the search box, enter
  `Linux`, choose **Last 7 days**, and name it *Linux digest*. Choose **Save & Apply**.
  Leave the name blank to apply filters temporarily. Use the sliders again
  to edit or delete a saved folder. The × beside the summary clears the view
  without deleting it.
- **Today** (Ctrl+5) shows stories from the current local calendar day, newest
  first. It uses the publication date, then the update or arrival time if needed.
- **Read Later** (Ctrl+6) keeps stories in the order you saved them, newest
  first. Press **L**, select the bookmark, or use the article’s context menu.
  Reading a saved story leaves it in the list. Stars work independently.
- **Continue Reading** (Ctrl+4) shows unfinished stories with progress bars.
  New reading activity moves a story to the top on your next visit. Select
  **Resume full article** to fetch a publisher’s page and return to your place.
- In **Preferences** (Ctrl+,), choose serif or sans serif, adjust line spacing
  and margins, or switch the page to sepia. You can also open these options
  from **… → Aa** while reading.
- In **Book View** (F11), select **Contents** on articles with headings
  to jump to a section. Esc closes Contents first. Wide windows also show
  the estimated reading time left in longer stories.

Filters match all selected conditions. You can limit results to one feed or
folder and combine Unread, Starred and Read Later. Dates follow your local
calendar and include today. Keywords use the same word prefixes as search.
Typing in the search bar still searches the whole library. Clear the search
to return to your filter. Smart folders organize matching articles on this
device without moving subscriptions or keeping articles past normal cleanup.

### Reading offline

For a feed that only includes a summary, choose **Full article** to fetch the
publisher’s page. You can switch back to **Feed text**. Offline, you can
search and read the text saved from feeds. Full articles and uncached images
may need a connection.

In 1.1, saving to **Read Later** keeps the feed entry and
attempts to fetch the publisher’s page for offline reading. **Full text offline**
means the extracted article is on this device. **Saved from feed** means only
the feed entry is available. Choose **Full article** when online to try again.
FeedLizard retries missing text downloads while it
is open, including when the desktop reports that connectivity returned.
Failed downloads back off up to a day. You can turn retries off and enable
caching for up to eight images per new download in Library preferences.
Images share the normal disk cache and may expire. Both features can
contact publishers. Removing a bookmark discards its offline copy.

### Keyboard shortcuts

Use these outside text fields. With an article open, J and K open the
neighboring article directly.

| Keys | Action |
| --- | --- |
| V | Switch between list and magazine views (1.1) |
| C | Open or close article contents (1.1) |
| J / K | Move to the next or previous article, including in Book View (1.1) |
| Enter | Open the selection |
| S / M | Toggle the selected article’s star or read status |
| F | Switch between feed text and the full article |
| O / Ctrl+Shift+C | Open the original in your browser or copy its link |
| F11 | Toggle Book View |
| ← / → | Turn pages in Pages or Book View |
| G | Preview pages or type a page number, then Enter to jump or Esc to cancel (1.1) |
| Ctrl+Z | Undo a recent jump in Pages or Book View (1.1) |
| Ctrl+Plus / Ctrl+Minus / Ctrl+0 | Enlarge, reduce or reset article text |
| / | Search all articles |
| Ctrl+F | Search the library, or find text in the open article (1.1) |
| Enter / Shift+Enter or F3 / Shift+F3 | Next or previous match in the article (1.1) |
| Ctrl+Shift+F | Filter articles or edit a smart folder (1.1) |
| R or Ctrl+R | Refresh feeds |
| Ctrl+1 / Ctrl+2 / Ctrl+3 | Open Unread, Library or Starred |
| Ctrl+4 | Open Continue Reading (1.1) |
| Ctrl+5 / Ctrl+6 | Open Today or Read Later (1.1) |
| Ctrl+7 / Ctrl+8 | Open Morning Edition or History (1.1) |
| ? / F1 | Open keyboard shortcuts (1.1) |
| Ctrl+S | Save the photo in the image viewer (1.1) |
| L | Save to or remove from Read Later (1.1) |
| Ctrl+N / Ctrl+D | Add a feed or open Discover Feeds |
| Ctrl+O | Import OPML |
| Ctrl+, | Open Preferences |
| Esc | Close a dialog, exit Book View, clear search or go back |

## Move the whole library

Choose **Preferences → Back Up Library** and
pick a new filename. The unencrypted file contains subscriptions, folders,
smart folders, article text, Read Later copies, stars, positions, read history
and preferences. Treat it as private. Keep your Nostr key separately.
Image caches and secret-store contents are excluded.

You can also use the command line. Run the first command on the source
machine and the second on the new machine before launching the reader.

```sh
feedlizard --backup-library "$HOME/FeedLizard.feedlizard"
feedlizard --restore-backup "$HOME/FeedLizard.feedlizard"
```

Only restore backups you created and trust. Restore checks the schema,
database integrity and preference names. It requires a fresh library and
preserves any existing preference files. Keep the original backup until you
have checked the restored library.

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

Both methods cover subscriptions, folders and custom names. Each Nostr
backup is manual and excludes article activity.

You can also choose **Sync Reading Now** in
Nostr Backup. Use the same key on each Linux device. Sync on one, then
the other, then the first again to exchange changes both ways. Each run
merges matching stories and shares up to 160 recently changed article IDs,
read states, stars and relative positions in encrypted form. Article text,
local page numbers and Read Later bookmarks stay local. This is a bounded
manual exchange. Use a full library backup for migration.
Relays can see metadata such as the public key and timing, and may discard
backups. See the [snapshot protocol](docs/NOSTR_BACKUP_PROTOCOL.md) for details.

## Source code and development

[Browse the 1.1.0 source](https://github.com/fagioli/FeedLizard-COSMIC/tree/v1.1.0)
or [follow the commit history](https://github.com/fagioli/FeedLizard-COSMIC/commits/main/).

| Release | Source code | Build and package tests |
| --- | --- | --- |
| [1.1.0 stable](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.1.0) | [Tagged source](https://github.com/fagioli/FeedLizard-COSMIC/tree/v1.1.0) | [Release builds](https://github.com/fagioli/FeedLizard-COSMIC/actions/workflows/release.yml?query=branch%3Av1.1.0) |
| [1.1 RC1 (build 2)](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.1.0-rc.1.2) | [`698dda4`](https://github.com/fagioli/FeedLizard-COSMIC/tree/v1.1.0-rc.1.2) | [RC1 workflow](https://github.com/fagioli/FeedLizard-COSMIC/actions/runs/52010304493) |
| [1.1 Beta 4](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.1.0-beta.4) | [`3cd07d3`](https://github.com/fagioli/FeedLizard-COSMIC/tree/v1.1.0-beta.4) | [Beta 4 workflow](https://github.com/fagioli/FeedLizard-COSMIC/actions/runs/51221186623) |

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
