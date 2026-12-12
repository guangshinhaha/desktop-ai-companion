// The assistant's panel, on its own (#254): which items it lists and what it says. The page-level behaviour (status,
// mood, the entrance markers, switching views) is in sidebar.test.cjs, which runs the real main.html.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { createPanel, listed } = require("../panel.js");
const { progress } = require("../today.js");

const NOW = new Date(2026, 11, 3, 10, 0);
const at = (...a) => new Date(...a).getTime() / 1000;
const row = (id, title, more = {}) => ({ id, title, state: "open", due_at: null, ...more });

test("listed: an unknown-outcome item is left for Today to file, as Today does", () => {
  const rows = [row(1, "a", { due_at: at(2026, 11, 3, 8, 0) }), row(2, "ran", { kind: "unfinished", due_at: at(2026, 11, 3, 8, 0) }), row(3, "check", { kind: "needs_check", due_at: at(2026, 11, 3, 8, 0) })];
  assert.deepEqual(listed(rows, NOW).map((r) => r.id), [1]);
});

test("listed: overdue and due today, soonest first, open items only", () => {
  const rows = [
    row(1, "later", { due_at: at(2026, 11, 3, 17, 0) }),
    row(2, "late", { due_at: at(2026, 11, 1, 9, 0) }),
    row(3, "tomorrow", { due_at: at(2026, 11, 4, 9, 0) }),
    row(4, "undated"),
    row(5, "finished", { state: "done", due_at: at(2026, 11, 3, 9, 0) }),
    row(6, "earlier today", { due_at: at(2026, 11, 3, 8, 0) }),
  ];
  assert.deepEqual(listed(rows, NOW), [
    { id: 2, title: "late", due: "overdue" },
    { id: 6, title: "earlier today", due: "overdue" },
    { id: 1, title: "later", due: "today" },
  ]);
});

test("progress: counts items due today that are open or done; overdue from earlier days is not counted", () => {
  const rows = [
    row(1, "a", { due_at: at(2026, 11, 3, 17, 0) }),
    row(2, "b", { state: "done", due_at: at(2026, 11, 3, 9, 0) }),
    row(3, "c", { state: "dismissed", due_at: at(2026, 11, 3, 9, 0) }),
    row(4, "d", { due_at: at(2026, 11, 1, 9, 0) }),
    row(5, "e", { state: "done", due_at: at(2026, 11, 1, 9, 0) }),
    row(6, "f"),
    row(7, "g", { due_at: at(2026, 11, 4, 9, 0) }),
  ];
  assert.deepEqual(progress(rows, NOW), { done: 1, total: 2 });
  assert.deepEqual(progress([], NOW), { done: 0, total: 0 });
});

// A stand-in for the page: just the nodes the panel looks up.
class Node {
  constructor(tag) { this.tag = tag; this.attrs = {}; this.children = []; this.on = {}; this._text = ""; }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  getAttribute(k) { return k in this.attrs ? this.attrs[k] : null; }
  removeAttribute(k) { delete this.attrs[k]; }
  addEventListener(t, f) { this.on[t] = f; }
  replaceChildren(...k) { this.children = k; }
  set textContent(t) { this._text = t; this.children = []; }
  get textContent() { return this._text + this.children.map((c) => c.textContent).join(""); }
}
function page() {
  const n = { avatar: new Node("span"), status: new Node("p"), bar: new Node("progress"), count: new Node("p"), list: new Node("ul"), send: new Node("button") };
  const by = { "[data-panel] .avatar": n.avatar, "[data-panel-status]": n.status, "[data-panel-progress]": n.bar, "[data-panel-count]": n.count, "[data-panel-list]": n.list, "[data-send]": n.send };
  const doc = { querySelector: (s) => by[s], createElement: (t) => new Node(t) };
  n.avatar.attrs["data-mood"] = "idle";
  return { n, panel: createPanel(doc, () => NOW) };
}

test("the status follows the chat and Send is off only while working", () => {
  const { n, panel } = page();
  panel.state("working");
  assert.deepEqual([n.status.textContent, n.avatar.attrs["data-mood"], "disabled" in n.send.attrs], ["Working", "think", true]);
  panel.state("ready");
  assert.deepEqual([n.status.textContent, n.avatar.attrs["data-mood"], "disabled" in n.send.attrs], ["Ready", "idle", false]);
  panel.state("error");
  assert.deepEqual([n.status.textContent, n.avatar.attrs["data-mood"]], ["Ready", "error"]);
});

test("a happy Memo stays happy when the turn that caught the task reports Ready", () => {
  const { n, panel } = page();
  panel.state("working");
  panel.state("ready");
  panel.caught();
  assert.equal(n.avatar.attrs["data-mood"], "happy");
  panel.state("ready");
  assert.equal(n.avatar.attrs["data-mood"], "happy");
  n.avatar.on.animationend();
  assert.equal(n.avatar.attrs["data-mood"], "idle");
  n.avatar.on.animationend();
  assert.equal(n.avatar.attrs["data-mood"], "idle");
});

test("only rows seen for the first time after a catch are new, and an unchanged list is not redrawn", () => {
  const { n, panel } = page();
  const rows = [row(1, "a", { due_at: at(2026, 11, 3, 17, 0) })];
  panel.rows(rows, progress(rows, NOW));
  assert.deepEqual(n.list.children.map((li) => "data-new" in li.attrs), [false], "first paint marks nothing");
  const before = n.list.children;
  panel.rows(rows, progress(rows, NOW));
  assert.equal(n.list.children, before, "the same list is left alone");
  rows.push(row(2, "b", { due_at: at(2026, 11, 3, 18, 0) }));
  panel.rows(rows, progress(rows, NOW));
  assert.deepEqual(n.list.children.map((li) => "data-new" in li.attrs), [false, false], "a new row is not marked unless the assistant caught it");
  panel.caught();
  rows.push(row(3, "c", { due_at: at(2026, 11, 3, 19, 0) }));
  panel.rows(rows, progress(rows, NOW));
  assert.deepEqual(n.list.children.map((li) => "data-new" in li.attrs), [false, false, true]);
  panel.rows(rows, progress(rows, NOW));
  assert.deepEqual(n.list.children.map((li) => "data-new" in li.attrs), [false, false, true], "a second draw keeps the animation going");
});

test("the list shows five rows at most, as text, with the count in words", () => {
  const { n, panel } = page();
  const rows = Array.from({ length: 8 }, (_, i) => row(i + 1, `<b>item ${i}</b>`, { due_at: at(2026, 11, 3, 12 + i, 0) }));
  panel.rows(rows, progress(rows, NOW));
  assert.equal(n.list.children.length, 5);
  assert.equal(n.list.children[0].textContent, "<b>item 0</b>", "text, never markup");
  assert.equal(n.count.textContent, "0 of 8 done");
  assert.deepEqual([n.bar.attrs.value, n.bar.attrs.max], ["0", "8"]);
  panel.rows([], { done: 0, total: 0 });
  assert.equal(n.count.textContent, "Nothing due today");
  assert.equal(n.bar.attrs.max, "1");
  assert.equal(n.list.children.length, 0);
});

test("the 20 px orb is beside Working, runs only while working, and is put back after the status text is set (#269)", () => {
  const n = { avatar: new Node("span"), status: new Node("p"), bar: new Node("progress"), count: new Node("p"), list: new Node("ul"), send: new Node("button") };
  n.status.append = (...k) => { n.status.children.push(...k); };
  const by = { "[data-panel] .avatar": n.avatar, "[data-panel-status]": n.status, "[data-panel-progress]": n.bar, "[data-panel-count]": n.count, "[data-panel-list]": n.list, "[data-send]": n.send };
  const doc = { querySelector: (s) => by[s], createElement: (t) => new Node(t) };
  n.avatar.attrs["data-mood"] = "idle";
  const orb = { el: new Node("canvas"), on: false, start() { this.on = true; }, stop() { this.on = false; } };
  const made = [];
  const panel = createPanel(doc, () => NOW, (state, size, label) => { made.push([state, size, label]); return orb; });
  assert.deepEqual(made, [["working", 20, "Working"]]);
  assert.equal(orb.on, false, "nothing runs until a reply is pending");
  panel.state("working");
  assert.deepEqual([n.status.textContent, n.status.children, orb.on], ["Working", [orb.el], true]);
  panel.state("working");
  assert.deepEqual([n.status.children, orb.on], [[orb.el], true], "the same canvas is put back, not a second one");
  panel.state("ready");
  assert.deepEqual([n.status.textContent, n.status.children, orb.on], ["Ready", [], false]);
});

test("a panel whose orb cannot be made, started or stopped still shows the status", () => {
  const { n, panel: plain } = page();
  plain.state("working");
  assert.equal(n.status.textContent, "Working");
  const bad = { el: new Node("canvas"), start() { throw new Error("x"); }, stop() { throw new Error("y"); } };
  for (const make of [() => { throw new Error("none"); }, () => bad]) {
    const m = page();
    const doc = { querySelector: (s) => ({ "[data-panel] .avatar": m.n.avatar, "[data-panel-status]": m.n.status, "[data-panel-progress]": m.n.bar, "[data-panel-count]": m.n.count, "[data-panel-list]": m.n.list, "[data-send]": m.n.send })[s], createElement: (t) => new Node(t) };
    m.n.status.append = (...k) => { m.n.status.children.push(...k); };
    const p = createPanel(doc, () => NOW, make);
    p.state("working");
    p.state("ready");
    assert.equal(m.n.status.textContent, "Ready");
  }
});
