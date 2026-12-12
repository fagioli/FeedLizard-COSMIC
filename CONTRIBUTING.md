# Contributing to FeedLizard

See the [code of conduct](CODE_OF_CONDUCT.md). For a bug report, include the
commit or version, distribution, desktop, Wayland or X11 session, architecture,
how you installed the app and steps to reproduce the issue. Describe what you
expected and what happened. For a layout issue, include the window size and
display scale. Redact personal information from screenshots.

For changes to identity, storage, privacy or major product behavior, open an
issue to discuss the design first. Small fixes, documentation, tests and
translations can go straight to a pull request. Follow the
[security policy](SECURITY.md) for confidential reports.

## Build and run

Start with the [Linux build instructions](README.md#build-from-source). Install
`rustfmt` and `clippy` for development. To run a debug build, use
`cargo run --locked -p feedlizard-app`.

If icon controls are missing on your desktop, you can stage the COSMIC icons
from the pinned libcosmic checkout. From the repository root, after building,
run the following in a shell with Python 3 installed.

```sh
scripts/install-cosmic-assets.sh "$PWD/target/share/icons" "$PWD/target/share/doc/feedlizard"
XDG_DATA_DIRS="${XDG_DATA_DIRS:-/usr/local/share:/usr/share}:$PWD/target/share" \
  cargo run --locked -p feedlizard-app
```

The app forwards launches to a running instance on the session bus.
To try a disposable library, first close any running FeedLizard window
and set `FEEDLIZARD_DB_PATH` to a new database path. This only redirects
the database. The preferences, cache and desktop keyring are separate.

### Launcher and panel icon

The reader and panel applet share a [scalable icon](data/io.github.feedlizard.FeedLizard.svg).
Both programs also embed a transparent 512 × 512 PNG.
After changing the SVG, regenerate the PNG with ImageMagick and librsvg.

```sh
icon=data/io.github.feedlizard.FeedLizard
magick -background none -density 384 "RSVG:$icon.svg" -strip \
  -define png:exclude-chunks=date,time -depth 8 "PNG32:$icon.png"
```

Check both formats at 24, 48 and 96 pixels on light and dark backgrounds in
[Orbit’s icon preview](https://orbit.system76.com/develop/icon/#preview-your-own-icon).

## Focused checks

For parser or storage work, add a small synthetic example to
[the compatibility fixtures](fixtures/compatibility/). This example uses
the development CLI to import and search a local feed without fetching it.

```sh
work=$(mktemp -d)
cargo run --locked -p feedlizard-dev-cli -- import-feed-fixture \
  "$work/library.sqlite3" fixtures/compatibility/atom.xml https://example.net/feed.xml
cargo run --locked -p feedlizard-dev-cli -- search "$work/library.sqlite3" Second
```

For UI changes, check wide and tiled windows, system/light/dark appearance,
keyboard focus and accessible labels. Try the workflow with an empty library
and again with subscriptions. For reader changes, include long articles,
an image, inline links, the largest text setting and resizing in Pages.

For window or launcher changes, run `scripts/test-wayland-quit.sh` after a
debug build on COSMIC. It opens and closes the reader repeatedly on an
isolated session bus with a temporary library. It requires `dbus-run-session`,
`gdbus` and GNU coreutils.

Before submitting a change, run the workspace checks from the repository root.

```sh
cargo fmt --check
cargo test --locked --workspace
cargo clippy --locked --workspace --all-targets -- -D warnings
```

Describe the checks you ran and any environments that still need verification.
Update [the desktop interface](docs/DESKTOP_INTEGRATION.md) or
[the backup protocol](docs/NOSTR_BACKUP_PROTOCOL.md) alongside changes to
their contracts.

## Where the code lives

| Crate | Responsibility |
| --- | --- |
| [feedlizard-app](crates/feedlizard-app/) | COSMIC interface, launcher, settings and workers |
| [feedlizard-core](crates/feedlizard-core/) | Feed parsing, identifiers, discovery, OPML and retention rules |
| [feedlizard-storage](crates/feedlizard-storage/) | SQLite transactions, migrations, FTS5 search and article state |
| [feedlizard-network](crates/feedlizard-network/) | HTTP transport, validators, request limits and discovery |
| [feedlizard-refresh](crates/feedlizard-refresh/) | Concurrent refresh, ingestion and per-feed outcomes |
| [feedlizard-reader](crates/feedlizard-reader/) | Article extraction, text and image blocks, links and pagination |
| [feedlizard-image](crates/feedlizard-image/) | Image downloads, bounded cache and decoding |
| [feedlizard-integration](crates/feedlizard-integration/) | Desktop unread counts and actions |
| [feedlizard-nostr-backup](crates/feedlizard-nostr-backup/) | Encrypted snapshots, relay history and secret storage |
| [feedlizard-dev-cli](crates/feedlizard-dev-cli/) | Command-line tools for fixtures, storage and refresh |

## Licensing and attribution

Contributions use [MPL 2.0](LICENSE). The project does not require a contributor
license agreement. Adding `Signed-off-by: Name <email>` to a commit certifies
the Developer Certificate of Origin 1.1.

Keep translations in source control and submit them for review. Preserve
[third-party notices](THIRD_PARTY_NOTICES.md). Use your own branding for
unofficial builds and leave the project’s Lightning address unset unless
authorized. See [FeedLizard branding](TRADEMARKS.md).
