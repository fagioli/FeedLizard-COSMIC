// SPDX-License-Identifier: MPL-2.0
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const { JSDOM } = require("jsdom");

const source = name => readFileSync(path.join(__dirname, "../extension", name), "utf8");
const settle = () => new Promise(resolve => setImmediate(resolve));
const base = "https://press.example/index.html?edition=local#here";
const feed = '<link rel="AlTeRnAtE" type="application/rss+xml" title="Latest" href="/news?a=x%2By&amp;b=2#skip">';

async function popup(t, { markup = feed, url = base, restricted = false, denied = false, keyboard = false } = {}) {
  const dom = new JSDOM(source("popup.html"), {
    runScripts: "outside-only",
    url: "https://extension.invalid/popup.html" + (keyboard ? "?source=34" : "")
  });
  const { window } = dom;
  const page = new JSDOM(markup, { url: base });
  const calls = { opened: [], copied: [], inspections: 0 };
  const close = window.close.bind(window);
  t.after(() => { close(); page.window.close(); });
  window.close = () => { calls.closed = true; };
  window.navigator.clipboard = {
    async writeText(address) {
      if (denied) throw new Error("Clipboard unavailable");
      calls.copied.push(address);
    }
  };
  window.browser = {
    tabs: {
      async query() { return [{ id: keyboard ? 97 : 34, url }]; },
      async get(id) { return { id, url }; },
      async update(tabId, args) {
        if (denied) throw new Error("Unable to open");
        calls.opened.push([tabId, args.url]);
      }
    },
    scripting: {
      async executeScript({ func, args }) {
        calls.inspections++;
        if (restricted) throw new Error("Scripts blocked");
        // The collector must work without the extension's globals.
        const inspect = vm.runInNewContext("(" + func.toString() + ")", { document: page.window.document, URL });
        return [{ result: inspect(...args) }];
      }
    }
  };
  for (const script of ["feeds.js", "popup.js"]) {
    vm.runInContext(source(script), dom.getInternalVMContext(), { filename: script });
  }
  await settle();
  const $ = selector => window.document.querySelector(selector);
  const type = value => {
    $("#filter").value = value;
    $("#filter").dispatchEvent(new window.Event("input"));
  };
  const key = key => window.document.activeElement.dispatchEvent(
    new window.KeyboardEvent("keydown", { key, bubbles: true, cancelable: true })
  );
  return { $, calls, type, key, doc: window.document };
}

test("short lists leave the search field hidden and copy preserves the chosen address", async t => {
  const { $, calls } = await popup(t);
  assert.equal($("#count").textContent, "1 feed");
  assert.equal($("#search").hidden, true);
  assert.equal($(".path").textContent, "press.example/news");
  $(".copy").click();
  await settle();
  assert.deepEqual(calls.copied, ["https://press.example/news?a=x%2By&b=2"]);
  assert.equal($(".copy").classList.contains("copied"), true);
  assert.deepEqual(calls.opened, []);
});

test("filtering and arrow keys skip hidden choices and never search private parameters", async t => {
  const links = Array.from({ length: 8 }, (_, i) =>
    '<link rel="alternate" type="application/atom+xml" title="Desk ' + i + '" href="/town/' + i + '?token=private">'
  );
  const { $, calls, type, key, doc } = await popup(t, { markup: links.join("") + feed });
  assert.equal($("#search").hidden, false);
  assert.equal(doc.activeElement, $("#filter"));
  type("private");
  assert.equal($("#empty").hidden, false);
  key("Enter");
  assert.deepEqual(calls.opened, []);
  $("#reset").click();
  assert.equal($("#count").textContent, "9 feeds");
  type("ToWn atom");
  assert.equal($("#count").textContent, "8 of 9");
  key("Enter");
  assert.equal(doc.activeElement, $(".feed"));
  key("ArrowDown");
  assert.equal(doc.activeElement.querySelector("strong").textContent, "Desk 1");
  key("ArrowUp");
  key("ArrowUp");
  assert.equal(doc.activeElement, $("#filter"));
  type("AtOm desk 6");
  key("Enter");
  await settle();
  assert.equal(calls.opened.length, 1);
  assert.equal(calls.opened[0][0], 34);
  assert.equal(new URL(calls.opened[0][1]).searchParams.get("url"), "https://press.example/town/6?token=private");
  assert.equal(calls.closed, true);
});

test("restricted websites fall back to the page and Firefox internal pages stay local", async t => {
  const { $, calls } = await popup(t, { restricted: true });
  assert.equal($(".format").textContent, "Website");
  $("#help").click();
  assert.equal($("#tips").hidden, false);
  $(".feed").click();
  await settle();
  assert.equal(new URL(calls.opened[0][1]).searchParams.get("url"), base.split("#")[0]);
  const blocked = await popup(t, { url: "about:config" });
  assert.equal(blocked.calls.inspections, 0);
  assert.equal(blocked.$(".feed"), null);
});

test("failed handoff or clipboard requests leave the exact address selected for manual copy", async t => {
  const { $, calls, doc } = await popup(t, { denied: true });
  for (const selector of [".feed", ".copy"]) {
    $(selector).click();
    await settle();
    const field = $("#manual");
    assert.equal(calls.closed, undefined);
    assert.equal(field.hidden, false);
    assert.equal(doc.activeElement, field);
    assert.equal(field.value.slice(field.selectionStart, field.selectionEnd), "https://press.example/news?a=x%2By&b=2");
  }
});

test("publisher titles are text and cannot replace the destination label", async t => {
  const markup = feed.replace("Latest", "&lt;img src=x&gt;&#x202e; story");
  const { $ } = await popup(t, { markup });
  assert.equal($(".feed strong").textContent, "<img src=x> story");
  assert.equal($(".feed img"), null);
  assert.equal($(".path").textContent, "press.example/news");
});

test("keyboard picker searches short lists immediately and sends one request to the source tab", async t => {
  const markup = feed + feed.replace("Latest", "Local").replace("/news", "/town");
  const { $, doc, calls, type, key } = await popup(t, { markup, keyboard: true });
  assert.equal(doc.activeElement, $("#filter"));
  type("Local");
  key("Enter");
  key("Enter");
  await settle();
  assert.equal(calls.opened.length, 1);
  assert.equal(calls.opened[0][0], 34);
  assert.equal(new URL(calls.opened[0][1]).searchParams.get("url"), "https://press.example/town?a=x%2By&b=2");
});

test("a lone choice has focus and Escape dismisses the keyboard picker without opening it", async t => {
  for (const markup of [feed, ""]) {
    const { $, calls, key, doc } = await popup(t, { keyboard: true, markup });
    assert.equal(doc.activeElement, $(".feed"));
    key("Escape");
    assert.equal(calls.closed, true);
    assert.deepEqual(calls.opened, []);
  }
});

test("late copy failures cannot steal focus after the filter changes", async t => {
  const markup = feed + feed.replace("Latest", "Local").replace("/news", "/town");
  const { $, doc, type } = await popup(t, { keyboard: true, markup, denied: true });
  $(".copy").click();
  type("Local");
  await settle();
  assert.equal($("#manual").hidden, true);
  assert.equal(doc.activeElement, $("#filter"));
});
