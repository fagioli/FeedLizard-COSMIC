// SPDX-License-Identifier: MPL-2.0
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const source = name => fs.readFileSync(path.join(__dirname, "../extension", name), "utf8");
const context = vm.createContext({ URL });
vm.runInContext(source("feeds.js"), context);

test("the extension has no persistent site access or background content scripts", () => {
  const manifest = JSON.parse(source("manifest.json"));
  assert.deepEqual(manifest.permissions.sort(), ["activeTab", "menus", "scripting"]);
  assert.equal(manifest.content_scripts, undefined);
  assert.equal(manifest.host_permissions, undefined);
  assert.equal(manifest.browser_specific_settings.gecko.id, "feedlizard@fagioli.github.io");
});

test("only web URLs leave the browser, preserving signed parameters exactly once", () => {
  const nested = "https://example.org/feed%20news?a=x+y&token=%2F%3Dz";
  const external = new URL(context.subscription(nested + "#private"));
  assert.equal(external.protocol, "feedlizard:");
  assert.equal(external.host, "subscribe");
  assert.deepEqual([...external.searchParams], [["url", nested]]);
  for (const input of [null, "file:///secret", "ftp://test", "about:config", "javascript:1",
    "data:,x", "feedlizard://subscribe", "https://user:password@site.org", "https://site.org/\n",
    "https://example.org/" + "a".repeat(8192)]) assert.equal(context.subscription(input), null);
});

test("the popup filters alternates, deduplicates, and keeps publisher order", () => {
  function link(rel, type, path, title = "Daily") {
    const attrs = { rel, type, href: path, title };
    return { getAttribute: key => attrs[key] };
  }
  context.document = {
    documentElement: { localName: "html" }, contentType: "text/html",
    baseURI: "https://news.example/local/",
    querySelectorAll(selector) {
      assert.equal(selector, 'link[rel~="alternate" i][type][href]');
      return [
        ...Array(125).fill(link("alternate", "text/html", "/translated")),
        ...Array(125).fill(link("alternate", "application/rss+xml", "/rss")),
        link("alternate","application/rss+xml; charset=UTF-8","/rss#top"),
        link("ALTERNATE","application/rss+xml","/rss"),
        link("alternate other","APPLICATION/ATOM+XML","/atom","Stories"),
        link("alternate","application/feed+json","feed.json","Reviews"),
        link("alternate","text/html","/archive"),
        link("alternate","application/rss+xml","file:///secret"),
        link("alternate","application/rss+xml","https://broken:port"),
        link("alternate","application/rss+xml","https://user@news.example/secret")
      ];
    }
  };
  const found = context.findFeeds(vm.runInContext("inspectPage(Object.keys(formats))", context), "https://news.example/");
  assert.deepEqual(Array.from(found, row => [row.path, row.format]), [
    ["news.example/rss","RSS"],["news.example/atom","Atom"],["news.example/local/feed.json","JSON Feed"]
  ]);
  assert.equal(context.findFeeds({ root: "feed" }, "https://example.org/feed")[0].format,"Atom");
  assert.equal(context.findFeeds({ type: "application/feed+json" }, "https://example.org/feed")[0].format,"JSON Feed");
  assert.equal(context.findFeeds(null, "https://example.org/").length,0);
});

test("right-click sends only the chosen link to the desktop handler", async () => {
  let clicked;
  const calls = [];
  context.browser = {
    runtime: { onInstalled: { addListener() {} } },
    commands: { onCommand: { addListener() {} } },
    menus: { onClicked: { addListener(fn) { clicked = fn; } } },
    tabs: { update(...args) { calls.push(args); } }
  };
  vm.runInContext(source("background.js"), context);
  const open = linkUrl => clicked({menuItemId: "feedlizard-open", linkUrl}, {id: 42});
  await open("data:,bad");
  await open("https://news.example/feed");
  assert.equal(calls.length, 1);
  assert.equal(calls[0][0], 42);
  assert.equal(calls[0][1].url, "feedlizard://subscribe?url=https%3A%2F%2Fnews.example%2Ffeed");
});

test("identical-looking feeds get stable labels without showing private query strings", () => {
  const links = ["news", "tech"].map(topic => ({
    href: "https://example.org/feed?topic=" + topic + "&token=private",
    type: "application/rss+xml", title: "The   Digest"
  }));
  const feeds = context.findFeeds({ links }, "https://example.org/");
  assert.deepEqual(Array.from(feeds, f => f.name), ["The Digest · 1", "The Digest · 2"]);
  assert.ok(feeds.every(f => f.path === "example.org/feed"));
  assert.equal(feeds[1].href, links[1].href);
});

test("the browser collector bounds large directories at 100 unique web feeds", () => {
  context.document = {
    documentElement: { localName: "html" }, contentType: "text/html", baseURI: "https://news.example/",
    querySelectorAll: () => Array.from({length: 180}, (_, i) => ({
      getAttribute: key => ({ type: "application/rss+xml", href: "/feed-" + i })[key]
    }))
  };
  const found = vm.runInContext("inspectPage(Object.keys(formats))", context);
  assert.equal(found.truncated, true);
  assert.equal(found.links.length, 100);
  assert.equal(found.links[99].href, "https://news.example/feed-99");
});

test("the keyboard shortcut opens one picker with only a tab ID in the same privacy context", async () => {
  let command;
  const opened = [];
  const browser = {
    runtime: { onInstalled: { addListener() {} }, getURL: path => "moz-extension://test/" + path },
    menus: { onClicked: { addListener() {} } },
    commands: { onCommand: { addListener(fn) { command = fn; } } },
    windows: { async create(options) { opened.push(options); } }
  };
  vm.runInNewContext(source("background.js"), { browser });
  const tab = { id: 13, url: "https://press.example/?token=secret", incognito: true };
  await Promise.all([command("find-feeds", tab), command("find-feeds", tab)]);
  assert.equal(opened.length, 1);
  assert.equal(opened[0].url, "moz-extension://test/popup.html?source=13");
  assert.equal(opened[0].incognito, true);
  await command("find-feeds", { id: 14, url: opened[0].url });
  assert.equal(opened.length, 1);
});
