// SPDX-License-Identifier: MPL-2.0
"use strict";

const summary = document.querySelector("#summary");
const statusText = document.querySelector("#status");
const count = document.querySelector("#count");
const list = document.querySelector("#feeds");
const filter = document.querySelector("#filter");
const manual = document.querySelector("#manual");
const empty = document.querySelector("#empty");
const help = document.querySelector("#help");
const tips = document.querySelector("#tips");
const sourceId = new URLSearchParams(window.location.search).get("source");
const keyboard = sourceId !== null;
document.documentElement.classList.toggle("keyboard", keyboard);
let feedbackId = 0;
let opening = false;
let copied;
let resetTimer;
let hint;

function resetFeedback() {
  feedbackId++;
  clearTimeout(resetTimer);
  copied?.classList.remove("copied");
  manual.hidden = true;
  manual.value = "";
  statusText.textContent = hint;
}

function copyByHand(address) {
  statusText.textContent = "Press Ctrl+C and paste into Add a Feed.";
  manual.hidden = false;
  manual.value = address;
  manual.focus();
  manual.select();
}

function choice({ href, name, format, path }, tabId) {
  const row = document.querySelector("#choice").content.cloneNode(true);
  const open = row.querySelector(".feed");
  open.addEventListener("click", async () => {
    if (opening) return;
    opening = true;
    resetFeedback();
    const attempt = feedbackId;
    try {
      // Updating this tab avoids leaving an empty tab after the OS prompt.
      await browser.tabs.update(tabId, { url: subscription(href) });
      window.close();
    } catch {
      if (attempt === feedbackId) copyByHand(href);
    } finally {
      opening = false;
    }
  });
  open.title = "Open in FeedLizard";
  open.setAttribute("aria-label", "Open " + name + " in FeedLizard, " + format + ", " + path);
  row.querySelector(".format").textContent = format;
  row.querySelector("strong").textContent = name;
  row.querySelector(".path").textContent = path;
  const copy = row.querySelector(".copy");
  copy.setAttribute("aria-label", "Copy address for " + name + ", " + path);
  copy.addEventListener("click", async () => {
    resetFeedback();
    const attempt = feedbackId;
    try {
      await navigator.clipboard.writeText(href);
      if (attempt !== feedbackId) return;
      copied = copy;
      copy.classList.add("copied");
      statusText.textContent = "Address copied.";
      resetTimer = setTimeout(resetFeedback, 2400);
    } catch {
      if (attempt === feedbackId) copyByHand(href);
    }
  });
  return row;
}

help.addEventListener("click", () => {
  tips.hidden = !tips.hidden;
  help.setAttribute("aria-expanded", String(!tips.hidden));
});

function setupList(feeds, tabId) {
  const rows = feeds.map(feed => {
    const fragment = choice(feed, tabId);
    const element = fragment.firstElementChild;
    list.append(fragment);
    const text = [feed.name, feed.format, feed.path].join(" ").toLowerCase();
    return { element, text };
  });

  function applyFilter() {
    resetFeedback();
    const words = filter.value.trim().toLowerCase().split(/\s+/);
    let shown = 0;
    for (const { element, text } of rows) {
      element.hidden = !words.every(word => text.includes(word));
      if (!element.hidden) shown++;
    }
    empty.hidden = shown !== 0;
    count.textContent = shown === rows.length
      ? shown + (shown === 1 ? " feed" : " feeds")
      : shown + " of " + rows.length;
    list.scrollTop = 0;
  }

  if (rows.length >= 6 || (keyboard && rows.length > 1)) {
    document.querySelector("#search").hidden = false;
    document.querySelector("#keys").hidden = false;
    filter.addEventListener("input", applyFilter);
    document.querySelector("#reset").addEventListener("click", () => {
      filter.value = "";
      applyFilter();
      filter.focus();
    });
    filter.focus();
  } else if (keyboard) {
    rows[0].element.querySelector(".feed").focus();
  }
  applyFilter();
}

// Tab also reaches the copy controls. The arrows move between feeds.
document.addEventListener("keydown", event => {
  if (event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  if (keyboard && event.key === "Escape") {
    event.preventDefault();
    window.close();
    return;
  }
  const inFilter = event.target === filter;
  if (!inFilter && !event.target.closest?.(".choice")) return;
  if (!["ArrowUp", "ArrowDown"].includes(event.key) && !(inFilter && event.key === "Enter")) return;
  const visible = Array.from(list.querySelectorAll(".choice:not([hidden])"));
  if (!visible.length) return;
  event.preventDefault();
  if (inFilter && event.key === "Enter") {
    if (visible.length === 1) visible[0].querySelector(".feed").click();
    else visible[0].querySelector(".feed").focus();
    return;
  }
  const index = visible.indexOf(event.target.closest(".choice"));
  const next = index + (event.key === "ArrowDown" ? 1 : -1);
  if (next < 0 && !filter.parentElement.hidden) filter.focus();
  else visible[Math.max(0, Math.min(next, visible.length - 1))].querySelector(".feed").focus();
});

async function showFeeds() {
  const tab = keyboard
    ? await browser.tabs.get(Number(sourceId))
    : (await browser.tabs.query({ active: true, currentWindow: true }))[0];
  const location = webAddress(tab?.url);
  if (!location) {
    summary.textContent = "Open a website to find feeds";
    statusText.textContent = "FeedLizard works on HTTP and HTTPS pages.";
    return;
  }
  const url = new URL(location);
  document.querySelector("#source").textContent = url.hostname;
  let page;
  try {
    const [result] = await browser.scripting.executeScript({
      target: { tabId: tab.id }, func: inspectPage, args: [Object.keys(formats)]
    });
    page = result.result;
  } catch {
    // Firefox restricts scripts on some sites and in its XML and JSON viewers.
  }
  const feeds = findFeeds(page, location);
  help.hidden = false;
  if (feeds.length) {
    summary.hidden = true;
    count.hidden = false;
    hint = keyboard ? "Enter to review · Esc to close" : "Review in FeedLizard before subscribing.";
    if (page?.truncated) hint = "Showing the first 100 advertised feeds.";
    setupList(feeds, tab.id);
  } else {
    summary.textContent = page ? "No feeds advertised" : "Try the page address";
    list.append(choice({ href: location, name: "Find feeds in FeedLizard", format: "Website", path: url.host + url.pathname }, tab.id));
    if (keyboard) list.querySelector(".feed").focus();
    hint = "FeedLizard can check this address for feeds.";
    resetFeedback();
  }
}
showFeeds().catch(() => {
  summary.textContent = "Couldn’t inspect this page";
  summary.hidden = false;
  statusText.textContent = "Try opening the website in a new tab.";
});
