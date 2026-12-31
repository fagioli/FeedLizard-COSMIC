# Temporary Wayland shutdown fix

This directory contains the MIT-licensed [Iced winit runtime](https://github.com/pop-os/iced/tree/911a6de5231e41549506906a24b64a4b4520494b/winit)
from the Iced submodule of libcosmic `b713738bb8d950d951d95b7b4b56da9839bffd73`.
The package manifest expands the upstream workspace settings and uses the
same locked libcosmic source for its sibling crates. See [LICENSE](LICENSE).

The Wayland keyboard dependency uses the same xkbcommon 0.8 line as
smithay-client-toolkit. This removes the older memmap2 0.8 dependency.
Recheck the lockfile and keyboard input when replacing this runtime.

The patch addresses [libcosmic issue 1490](https://github.com/pop-os/libcosmic/issues/1490)
and a separate panic when an exit arrives during window creation.

- `src/platform_specific/wayland/event_loop/mod.rs` owns the SCTK thread.
  Shutdown wakes a blocked dispatch and joins the thread before winit
  disconnects the display. Unexpected startup and dispatch failures notify
  the main event loop.
- `src/platform_specific/wayland/mod.rs` keeps the worker and its sender
  together and releases the display handle last.
- `src/lib.rs` checks for exit on each poll. A nested window callback can
  finish the instance before its caller resumes. Event loop creation returns
  an error if the display is unavailable so the reader can exit cleanly.

When updating libcosmic, check these fixes against the new Iced revision.
Once upstream covers these cases, remove this directory, the Cargo patch and
workspace exclusion, and the Flatpak workflow path filter. Refresh the lockfile
and Flatpak sources, rebuild, then repeat `scripts/test-wayland-quit.sh` on
COSMIC. Also test quitting by keyboard and closing the main window.

## Accessibility in the development build

The locked runtime creates a window node when a screen reader starts.
The local patch keeps its ID stable, routes window events to the adapter,
and sends widget updates on redraw while accessibility is enabled. The
document operation supplements the native tree for lazy story rows and
scrolling article paragraphs. It skips editable text. The photo viewer
uses the `photo-viewer` container and `photo-control:` IDs to replace hidden
article text with the five labeled viewer controls while viewing an image. Test this code with
AT-SPI enabled and disabled after any update to libcosmic.

The current button implementation ignores the action target on an
accessibility click. We omit this action and support focus with keyboard
activation to avoid invoking the wrong button. Recheck targeted click
delivery before removing this guard. Some controls, dialogs and paginated
text still need upstream accessibility support.
