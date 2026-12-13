// A fake page for the UI tests: the real html is parsed into a small fake DOM, its own scripts run in order in a
// node:vm context with a fake Tauri and a fixed clock. Shared by sidebar.test.cjs and quick.test.cjs (#255).
// Made-up data only. The file has no tests of its own.
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const ui = (f) => path.join(__dirname, "..", f);
const text = (f) => fs.readFileSync(ui(f), "utf8");

// ---- a small fake DOM ----------------------------------------------------------------------------------------

const VOID = new Set(["meta", "link", "input", "br", "img", "hr"]);
const camel = (k) => k.replace(/-([a-z])/g, (_, c) => c.toUpperCase());

class Node {
  constructor(tag, doc) {
    this.tag = tag; this.doc = doc; this.children = []; this.parent = null; this.attrs = {}; this._text = ""; this.on = {};
    this.value = ""; this.checked = false; this.scrollTop = 0; this.scrollHeight = 0;
  }
  setAttribute(k, v) { this.attrs[k] = String(v); if (k === "value") this.value = String(v); }
  getAttribute(k) { return k in this.attrs ? this.attrs[k] : null; }
  addEventListener(type, f) { (this.on[type] = this.on[type] || []).push(f); }
  fire(type, event = {}) { return (this.on[type] || []).map((f) => f(event)); }
  click() { return this.fire("click"); }
  removeAttribute(k) { delete this.attrs[k]; }
  replaceChildren(...k) { this.children = k; for (const c of k) c.parent = this; }
  append(...k) { this.children.push(...k); for (const c of k) c.parent = this; }
  focus() { this.doc.active = this; }
  select() { this.allSelected = true; }
  scrollIntoView() { this.doc.scrolled.push(this); }
  get hidden() { return "hidden" in this.attrs; }
  set hidden(v) { if (v) this.attrs.hidden = ""; else delete this.attrs.hidden; }
  get dataset() { return Object.fromEntries(Object.entries(this.attrs).filter(([k]) => k.startsWith("data-")).map(([k, v]) => [camel(k.slice(5)), v])); }
  set textContent(t) { this._text = String(t); this.children = []; }
  get textContent() { return this._text + this.children.map((c) => c.textContent).join(""); }
  querySelectorAll(sel) { return query(this, sel); }
  querySelector(sel) { return query(this, sel)[0] || null; }
}
const all = (n) => [n, ...n.children.flatMap(all)];

/** A selector of descendant steps: tag, #id, .class and [attr] or [attr="value"] in any mix. */
function matcher(compound) {
  const parts = [...compound.matchAll(/([a-zA-Z][a-zA-Z0-9]*)|#([\w-]+)|\.([\w-]+)|\[([\w-]+)(?:="([^"]*)")?\]/g)];
  return (n) => parts.every(([, tag, id, cls, attr, val]) => {
    if (tag) return n.tag === tag;
    if (id) return n.attrs.id === id;
    if (cls) return (n.attrs.class || "").split(/\s+/).includes(cls);
    return val === undefined ? attr in n.attrs : n.attrs[attr] === val;
  });
}
function query(root, selector) {
  const steps = selector.trim().split(/\s+/).map(matcher);
  const hit = (n, i) => {
    if (!steps[i](n)) return false;
    if (i === 0) return true;
    for (let p = n.parent; p; p = p.parent) if (hit(p, i - 1)) return true;
    return false;
  };
  return all(root).filter((n) => n !== root && hit(n, steps.length - 1));
}

class Doc {
  constructor(html) {
    this.active = null; this.scrolled = []; this.on = {};
    this.root = new Node("#root", this);
    const stack = [this.root];
    const token = /<!--[\s\S]*?-->|<!doctype[^>]*>|<\/([a-zA-Z0-9]+)\s*>|<([a-zA-Z][a-zA-Z0-9]*)((?:"[^"]*"|'[^']*'|[^>"'])*?)(\/?)>|([^<]+)/gi;
    for (const m of html.matchAll(token)) {
      const [, close, open, rawAttrs, , words] = m;
      if (close) {
        for (let i = stack.length - 1; i > 0; i--) if (stack[i].tag === close.toLowerCase()) { stack.length = i; break; }
      } else if (open) {
        const n = new Node(open.toLowerCase(), this);
        for (const a of rawAttrs.matchAll(/([^\s=]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g)) n.setAttribute(a[1], a[2] ?? a[3] ?? a[4] ?? "");
        const top = stack[stack.length - 1];
        n.parent = top; top.children.push(n);
        if (!VOID.has(n.tag)) stack.push(n);
      } else if (words !== undefined && words.trim()) {
        const t = new Node("#text", this);
        t._text = words.trim(); t.parent = stack[stack.length - 1]; stack[stack.length - 1].children.push(t);
      }
    }
    this.body = this.root.querySelector("body");
  }
  // canvas.js (the popup's Escape) and quick.js listen on the document. Recorded, so a test can press a key.
  addEventListener(type, f) { (this.on[type] = this.on[type] || []).push(f); }
  fire(type, event = {}) { return (this.on[type] || []).map((f) => f(event)); }
  createElement(tag) { return new Node(tag, this); }
  getElementById(id) { return all(this.root).find((n) => n.attrs.id === id) || null; }
  querySelector(sel) { return this.root.querySelector(sel); }
  querySelectorAll(sel) { return this.root.querySelectorAll(sel); }
}

// ---- a page: the real html, its own scripts, a fake Tauri ---------------------------------------------------------

const settle = async () => { for (let i = 0; i < 12; i++) await new Promise((r) => setImmediate(r)); };

/**
 * Opens `file` with `invoke(cmd, args)` as Tauri's command seam. `now` is a Date; `hash` the address. Every call is
 * recorded in `calls`; `listeners[type]` is the window's own (DOMContentLoaded); `events[name]` is the last handler a
 * script registered with `event.listen`. `sandbox` is the page's global, for a test that needs to reach into it.
 */
async function load(file, { invoke, now, hash = "", ready = null, listenFails = false }) {
  const doc = new Doc(text(file));
  const calls = [];
  const listeners = {};
  class FixedDate extends Date {
    constructor(...a) { if (a.length) super(...a); else super(now.getTime()); }
    static now() { return now.getTime(); }
  }
  const sandbox = { Date: FixedDate, console };
  sandbox.window = sandbox;
  sandbox.document = doc;
  sandbox.location = { hash };
  sandbox.addEventListener = (type, f) => { listeners[type] = f; };
  class Channel {}
  const events = {};
  const targets = {}; // the `target` option each `event.listen` was given
  const recorded = async (cmd, args) => { calls.push([cmd, args]); return invoke(cmd, args); };
  sandbox.__TAURI__ = { core: { invoke: recorded, Channel }, event: { listen: (name, f, opts) => { events[name] = f; targets[name] = opts && opts.target; return listenFails ? Promise.reject(new Error("event.listen not allowed")) : Promise.resolve(() => {}); } } };
  vm.createContext(sandbox);
  const scripts = doc.querySelectorAll("script").map((s) => s.attrs.src);
  for (const src of scripts) vm.runInContext(text(src), sandbox, { filename: src });
  // `ready(doc)` runs before the page starts loading, so a test can act while a slow call is still pending.
  const loading = listeners.DOMContentLoaded ? listeners.DOMContentLoaded() : null;
  if (ready) await ready(doc);
  await loading;
  await settle();
  return {
    doc, calls, scripts, events, targets, listeners, sandbox,
    $: (id) => doc.getElementById(id),
    count: (cmd) => calls.filter((c) => c[0] === cmd).length,
    emit: async (name, payload) => { await events[name]({ payload }); await settle(); },
  };
}

module.exports = { Node, Doc, all, query, settle, load, text, ui };
