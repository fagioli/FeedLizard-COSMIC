# FeedLizard for Firefox

The optional extension works with Firefox 140 or later on Linux and
FeedLizard 1.1 Beta 2 or later. Older desktop releases lack the
`feedlizard://` handler. You can always copy a feed address and paste it into
**Add a Feed**.

## Connect Firefox

Choose **Connect Firefox…** on the welcome screen. **Maybe Later** skips it
and keeps all reader features available. To connect later, open
**Preferences → Browser integration → Connect Firefox…**.

**Install Extension** checks GitHub for the unlisted, signed download only
when clicked. Until the first signed build is available, use the temporary
installation below. When available, open the download in Firefox and approve
its prompt. If another browser opens, use **Copy Download Link** and paste it
in Firefox. If the file downloads, open `about:addons` in Firefox and choose
the gear menu → **Install Add-on From File…**. To disable or remove the
extension, use `about:addons`.

- Click the toolbar icon or press **Alt+Shift+L** to see advertised RSS, Atom
  and JSON feeds. Choose a feed or use its copy button. If the site advertises
  none, send the website address to FeedLizard to look for a feed.
- The shortcut opens a separate picker. Start typing to filter multiple feeds
  by title, address or format. A single choice gets focus automatically.
  Press **Esc** to close the picker. The toolbar shows a filter for six or
  more feeds. Use **↑** and **↓** to move through results.
  With one match, **Enter** opens it for review. With several, **Enter**
  focuses the first match. The picker lists up to 100 distinct advertised feeds.
- A check mark confirms a copy. If Firefox blocks clipboard access, press
  **Ctrl+C** to copy the selected address. **Help** explains how to use
  **Add a Feed** when the browser cannot launch the desktop app.
- Right-click a website or feed link and choose **Open in FeedLizard**.
- Allow Firefox to open FeedLizard when prompted. Check the destination in
  **Review subscription**. **Cancel** dismisses it without a request to the
  publisher. **Add Feed** starts the lookup.

## Privacy

The extension inspects feed links on the active page when invoked. It has no
persistent site access, telemetry or remote API. The selected HTTP(S) address
is passed to the local desktop handler. Firefox's browsing activity disclosure
covers this handoff. Query strings can include private subscription tokens and
may be visible in local process arguments. Only open or copy addresses you
trust. URL fragments are removed. The filter skips query strings. FeedLizard contacts the publisher when you
approve the subscription. Firefox checks GitHub for extension updates.

## Temporary installation

The extension is separate from RC1. Install [FeedLizard 1.1 RC1](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.1.0-rc.1.2)
and download Beta 4’s [temporary Firefox ZIP](https://github.com/fagioli/FeedLizard-COSMIC/releases/download/v1.1.0-beta.4/FeedLizard-Firefox-0.1.2-temporary.zip).
Leave the ZIP compressed.
Check the desktop registration and dismiss the test prompt with **Cancel**.

```sh
xdg-mime query default x-scheme-handler/feedlizard
gio open 'feedlizard://subscribe?url=https%3A%2F%2Fexample.org%2Ffeed'
```

In Firefox open `about:debugging#/runtime/this-firefox`, click **Load Temporary
Add-on…** and select `extension/manifest.json` or the built ZIP. Firefox removes
temporary installations on restart. See [Mozilla's testing guide](https://extensionworkshop.com/documentation/develop/temporary-installation-in-firefox/).

## Build and release

Run these commands from this directory with Node.js 24.15 or later in the 24.x LTS line and npm.

```sh
npm ci --ignore-scripts
npm test
python3 -m unittest discover -s tests
npm run lint
npm run build
```

The unsigned ZIP is in `../dist/firefox/`. The Android minimum-version lint
warning concerns an Android-only compatibility check. This extension targets
desktop Firefox. The ZIP contains the readable source with no build-time
transformations.

For permanent distribution, bump the three-part version in
`extension/manifest.json` for each new build. Use
[Mozilla's unlisted signing process](https://extensionworkshop.com/documentation/publish/self-distribution/).
Configure `WEB_EXT_API_KEY` and `WEB_EXT_API_SECRET` as secrets in the
`firefox-signing` GitHub environment. Run **Firefox extension** manually on
`main` with signing selected. Normal builds only create the temporary ZIP.
The manual job submits the add-on to Mozilla and produces a `firefox-signed`
artifact. It does not publish a release.

To stage locally with the same secrets in the environment and a fresh
`../dist/mozilla/` directory, run the following.

```sh
npm run sign:unlisted
python3 stage.py ../dist/mozilla/*.xpi
```

The staging script checks the manifest, source files and signature file
presence, then writes a versioned XPI and `updates.json` with a SHA-256 hash
to `../dist/firefox-release/`. Firefox verifies the actual signature. Test
the signed XPI in a fresh profile before publishing.

Host both files as assets on the dedicated `firefox` release in
`fagioli/FeedLizard-COSMIC`. Keep it separate from the desktop release and
mark it as a prerelease so it cannot become the latest desktop download.
For updates, upload the new versioned XPI first, then replace `updates.json`.
Keep older XPIs available for clients with cached update information.
Test the setup link, download and in-place extension update after publication.
