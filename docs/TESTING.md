# A five-minute test for FeedLizard 1.1 RC1

Can you get from a fresh install to reading a story, close the app and pick
up where you stopped? A short report helps us see which Linux desktops and
machines people actually use.

[Back up your library](DISTRIBUTION.md#repository-retention-and-rollback) before testing. The RC1 Flatpak shares its library with earlier 1.1 betas and keeps it separate from 1.0. The Debian package upgrades the existing library. You need the pre-upgrade backup to return to 1.0 or Beta 1.

1. Download **one** package from [FeedLizard 1.1 RC1](https://github.com/fagioli/FeedLizard-COSMIC/releases/tag/v1.1.0-rc.1.2).
   Pick the Flatpak for most desktops or the Debian package for Debian 13
   and Ubuntu 26.04. The Debian package includes the COSMIC applet.
2. Press **Ctrl+D**, open **Linux & Open Source** and choose a public feed.
   Add it, refresh and open a story long enough to fill several pages.
3. Save the story with **L**. Press **F11** for Book View, turn a page with
   **→** and note the first few words. Press **Esc**, then quit the reader.
4. Reopen it, choose **Read Later** and open the same story. Check that it
   resumes near the same words. Try reading the saved feed text offline.
5. On COSMIC with the matching applet installed, minimize FeedLizard and
   open **Unread** from the panel. Press **Ctrl+D** without clicking in the
   reader first. On older virtual machines, [check the compositor version](DISTRIBUTION.md#cosmic-in-a-virtual-machine)
   before minimizing.

## Check COSMIC on a real desktop

- Add the applet while the reader is closed. Open FeedLizard from the panel. Check that the icon stays visible and that an unread count appears when new articles arrive. Try the button with your screen reader if you use one.
- On the published RC1, set the display scale before opening Book View. If the controls disappear, press **F11** twice.
- When testing a build with the scaling fix, keep Book View open and switch from 100% to 125%, then 150% and back to 100%. Check that both toolbars stay visible and the original passage returns. Repeat with **Find** open, then turn a page and restart the reader to check your place.
- At fractional scale, start a swipe at the edge of the paper, just inside the page.

## Try the page turn in RC1

- In **Pages**, drag the right edge toward the center and back before releasing. The page number and your place should stay the same. Repeat the drag and release near the center to advance.
- In **Book View**, turn forward and quickly turn back with the arrow keys. Check that the text and page number agree. Try it with a single page and a two-page spread.
- In **Preferences → Reading → Page Turn Animation**, compare **Lightweight**, **Realistic**, and **Instant**. If your desktop reports reduced motion, all three should switch pages immediately.
- If you see a delay, tell us whether it occurs at the start, during the turn, or when the page settles. Include the animation setting, display scale, window size, and how you turned the page.

## Extra checks on physical hardware

Please tell us which machine you used, especially if it’s a System76 computer. Try any of these that fit your setup.

- **Touchscreen** — Turn and cancel a page with one finger. Try scrolling the article body in Scroll mode. Make sure one gesture never advances two pages.
- **Display scaling** — Move the window between screens at different scales or try 125% and 150%. Check text, page numbers, and your place after resizing.
- **Battery** — Read for ten minutes unplugged, then leave the article open without touching it. Mention sustained CPU activity, heat or fan noise, your power profile and whether feeds were refreshing.
- **Large libraries** — Search for a common word and a rare title. Open a result, go back and scroll beyond the first batch. Watch for duplicates, missing results or freezes.
- **Optional Nostr backup** — Use a disposable profile and test subscriptions. Back up, preview the restore and cancel. Verify nothing changed before merging in a second test profile. Never post keys or private subscription data.

## Try the other reading controls

- In Pages or Book View, press **G** and drag the slider. The triangle should stay where you started. Press **Esc** to return without changing your saved place.
- Press **G**, type a different page number and press **Enter**. Resize the window, then press **Ctrl+Z** within ten seconds. Look for the same passage even if the page number changed.
- Press **G** and **End**. The finish check should appear only after you press **Enter**. If another story is available, check that it stays unread until you open it.

## Other things to try

- In a long article, use **Ctrl+F** to find a phrase. Try **Enter** and **Shift+Enter** to move between matches, then **Esc** to keep reading there.
- Mark a feed as a favorite in **Manage Feed**. Open **Morning Edition** with **Ctrl+7** and check its stories from today.
- With the [temporary Firefox extension](../firefox/README.md#temporary-installation), open a feed you already follow. Cancel the review and check that the same article and page are still open.

## Tell us what happened

[Share a test result on GitHub](https://github.com/fagioli/FeedLizard-COSMIC/issues/new?title=FeedLizard+1.1+RC1+on+Linux&body=Distribution+and+version+%E2%80%94+%0ADesktop+and+display+server+%E2%80%94+%0AProcessor+and+package+%E2%80%94+%0AWhat+I+tried+%E2%80%94+%0AWhat+worked+%E2%80%94+%0AWhat+I+would+change+%E2%80%94+%0A%0APlease+omit+private+URLs%2C+screenshots+of+personal+feeds+and+keys.) or
[report a reproducible bug](https://github.com/fagioli/FeedLizard-COSMIC/issues/new?template=bug.yml).
A successful test is helpful too. Include the distribution, desktop, processor
and package you tried. If you only had time for one step, tell us which one.

GitHub issues are public. Leave out private feed addresses, library files,
private keys and identifying screenshots. Use the [security reporting instructions](../SECURITY.md)
for sensitive reports.
