// SPDX-License-Identifier: MPL-2.0
"use strict";

// Only serialized HTTP(S) addresses can leave Firefox. Keep encoded query
// strings intact. A fragment can contain page state that a feed never needs.
function webAddress(input) {
  if (typeof input !== "string" || !/^https?:\/\//i.test(input) ||
      input.length > 8192 || /[\s\\\u0000-\u001f\u007f]/u.test(input)) return null;
  try {
    const url = new URL(input);
    if (!url.hostname || url.username || url.password) return null;
    url.hash = "";
    return url.href.length <= 8192 ? url.href : null;
  } catch {
    return null;
  }
}

function subscription(input) {
  const address = webAddress(input);
  return address ? "feedlizard://subscribe?url=" + encodeURIComponent(address) : null;
}

const formats = {
  "application/rss+xml": "RSS", "application/atom+xml": "Atom",
  "application/feed+json": "JSON Feed", "application/rdf+xml": "RSS"
};

// Firefox serializes this function. Pass the supported types explicitly.
// Many sites advertise hundreds of translated pages before their RSS feed.
function inspectPage(types) {
  const links = [];
  const seen = new Set();
  for (const link of document.querySelectorAll('link[rel~="alternate" i][type][href]')) {
    const type = link.getAttribute("type").split(";")[0].trim().toLowerCase();
    if (!types.includes(type)) continue;
    const raw = link.getAttribute("href").trim();
    if (!raw || raw.length > 8192) continue;
    let address;
    try {
      address = new URL(raw, document.baseURI);
    } catch {
      continue;
    }
    if (!["http:", "https:"].includes(address.protocol) || address.username || address.password) continue;
    address.hash = "";
    const href = address.href;
    if (href.length > 8192 || seen.has(href)) continue;
    if (links.length === 100) {
      return { links, root: document.documentElement.localName, type: document.contentType, truncated: true };
    }
    seen.add(href);
    links.push({ href, type, title: (link.getAttribute("title") || "").slice(0, 140) });
  }
  return { links, root: document.documentElement.localName, type: document.contentType };
}

function findFeeds(page, location) {
  function kind(value) {
    const type = value?.split(";")[0].trim().toLowerCase();
    return Object.hasOwn(formats, type) ? formats[type] : null;
  }
  const feeds = new Map();
  function add(raw, format, title) {
    const href = webAddress(raw);
    if (!format || !href || feeds.has(href)) return;
    const url = new URL(href);
    // Keep the destination visible independently of publisher-provided text.
    const name = title?.replace(/[\u202a-\u202e\u2066-\u2069]/gu, "").replace(/\s+/gu, " ").trim() || url.hostname;
    feeds.set(href, { href, format, name, path: url.host + (url.pathname === "/" ? "" : url.pathname) });
  }
  const root = new Map([["rss", "RSS"], ["RDF", "RSS"], ["feed", "Atom"]]);
  add(location, kind(page?.type) || root.get(page?.root));
  for (const link of page?.links || []) add(link.href, kind(link.type), link.title);
  const rows = [...feeds.values()];
  // Query-only variants can have the same public labels. Give each a stable
  // number without displaying or indexing private subscription parameters.
  const groups = new Map();
  for (const row of rows) {
    const key = JSON.stringify([row.name, row.format, row.path]);
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(row);
  }
  for (const group of groups.values()) {
    if (group.length > 1) group.forEach((row, i) => { row.name += " · " + (i + 1); });
  }
  return rows;
}
