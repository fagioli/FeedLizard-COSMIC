// SPDX-License-Identifier: MPL-2.0
"use strict";

browser.runtime.onInstalled.addListener(() => {
  browser.menus.create({
    id: "feedlizard-open",
    title: "Open in FeedLizard",
    contexts: ["link"],
    targetUrlPatterns: ["https://*/*", "http://*/*"]
  });
});

browser.menus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId !== "feedlizard-open" || !tab?.id) return;
  const url = subscription(info.linkUrl);
  if (!url) return;
  // Let Firefox ask for permission to open the registered desktop handler.
  // An external protocol leaves the current web page in place.
  await browser.tabs.update(tab.id, { url });
});

// Firefox can keep keyboard focus in browser chrome when a shortcut opens
// the toolbar panel (Mozilla bug 1918031). Use a focused picker for keys.
// The window address contains only the source tab ID, never the page URL.
let opening = false;
browser.commands.onCommand.addListener(async (command, tab) => {
  if (command !== "find-feeds" || opening) return;
  opening = true;
  try {
    const source = tab ?? (await browser.tabs.query({ active: true, currentWindow: true }))[0];
    const picker = browser.runtime.getURL("popup.html?source=");
    if (!source?.id || source.url?.startsWith(picker)) return;
    await browser.windows.create({
      type: "popup", url: picker + source.id,
      width: 444, height: 470, incognito: Boolean(source.incognito)
    });
  } catch {
    // Some configurations restrict creating windows. Keep the toolbar path.
    await browser.action.openPopup();
  } finally {
    opening = false;
  }
});
