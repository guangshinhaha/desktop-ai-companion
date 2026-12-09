// Today and the task list (#163), against a small fake DOM and a fake backend. Made-up rows only.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const T = require("../today.js");

const NOW = new Date(2026, 11, 3, 10, 0); // a Thursday
const at = (...a) => new Date(...a).getTime() / 1000;

let next = 0;
const row = (title, more = {}) => ({
  id: ++next, kind: "todo", title, why: "You added this", owner: "me", work: null, state: "open",
  due_at: null, snooze_until: null, close_reason: null, closed_why: null, woke: false, ...more,
});
const ONE_EACH = () => [
  row("a made-up proposal", { kind: "follow_up", state: "proposed" }),
  row("due later today", { due_at: at(2026, 11, 3, 17, 0) }),
  row("overdue claim", { due_at: at(2026, 11, 1, 9, 0) }),
  row("unfinished made-up run", { kind: "unfinished", due_at: at(2026, 11, 5, 9, 0) }),
];

class Node {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this._text = ""; this.on = {}; }
  setAttribute(k, v) { this.attrs[k] = v; }
  addEventListener(type, f) { this.on[type] = f; }
  click() { return this.on.click && this.on.click(); }
  replaceChildren(...k) { this.children = k; }
  set textContent(t) { this._text = t; this.children = []; }
  get textContent() { return this._text + this.children.map((c) => c.textContent).join(""); }
}
const all = (n) => [n, ...n.children.flatMap(all)];
const tick = () => new Promise((r) => setImmediate(r));

async function setup(rows, { act, list } = {}) {
  const box = new Node("section");
  const calls = { expand: 0, list: 0, act: [] };
  const api = {
    expand: () => { calls.expand++; },
    list: async () => { calls.list++; return list ? list(calls.list) : rows; },
    act: async (id, action, until) => { calls.act.push([id, action, until]); return act ? act(id, action) : { state: { done: "done", snooze: "snoozed", dismiss: "dismissed", accept: "open", undo: "open" }[action] }; },
  };
  const today = T.createToday({ createElement: (t) => new Node(t) }, api, { root: box, now: () => NOW });
  await tick();
  const nodes = () => all(box);
  const headings = () => nodes().filter((n) => n.tag === "h2").map((n) => n.textContent);
  const item = (title) => nodes().find((n) => n.tag === "li" && n.textContent.includes(title));
  const buttons = (title) => all(item(title)).filter((n) => n.tag === "button").map((n) => n.textContent);
  const press = async (title, label) => { const b = all(item(title)).find((n) => n.tag === "button" && n.textContent === label); assert.ok(b, `${label} on ${title}`); b.click(); await tick(); };
  const view = async (label) => { nodes().find((n) => n.tag === "button" && n.textContent === label).click(); await tick(); };
  return { today, box, calls, headings, item, buttons, press, view };
}

test("today is in the fixed order: unknown outcomes, overdue, due today, proposals", () => {
  const g = T.groups(ONE_EACH(), NOW);
  assert.deepEqual(g.map((x) => [x.title, x.rows.map((r) => r.title)]), [
    ["Unknown outcomes", ["unfinished made-up run"]], ["Overdue", ["overdue claim"]],
    ["Due today", ["due later today"]], ["Proposals", ["a made-up proposal"]],
  ]);
});

test("rows sort by due time then id; snoozed, closed and later items are not in today", () => {
  const rows = [
    row("b", { due_at: at(2026, 11, 3, 18, 0) }), row("c", { due_at: at(2026, 11, 3, 11, 0) }), row("d", { due_at: at(2026, 11, 3, 11, 0) }),
    row("later", { due_at: at(2026, 11, 4, 0, 0) }), row("undated"), row("snoozed", { state: "snoozed", due_at: at(2026, 11, 1, 9, 0) }),
    row("done", { state: "done", due_at: at(2026, 11, 1, 9, 0) }), row("check", { kind: "needs_check" }),
  ];
  assert.deepEqual(T.groups(rows, NOW).map((x) => x.rows.map((r) => r.title)), [["check"], ["c", "d", "b"]]);
});

test("a snoozed item with no due date comes back to today when its snooze passes", () => {
  const g = T.groups([row("woken", { woke: true, snooze_until: at(2026, 11, 3, 9, 0) })], NOW);
  assert.deepEqual(g.map((x) => [x.title, x.rows.length]), [["Due today", 1]]);
});

test("opening draws today at once, expanded, with the groups as headings", async () => {
  const t = await setup(ONE_EACH());
  assert.equal(t.calls.expand, 1);
  assert.deepEqual(t.headings(), ["Unknown outcomes", "Overdue", "Due today", "Proposals"]);
});

test("an empty today says how to add the first item", async () => {
  const t = await setup([]);
  assert.ok(t.box.textContent.includes('Nothing due today. Type "remind me Friday to …" to add one.'), t.box.textContent);
});

test("a list that cannot be read says so and never claims there is nothing due", async () => {
  const t = await setup([], { list: () => { throw new Error("boom"); } });
  assert.match(t.box.textContent, /Could not read your list/);
  assert.ok(!t.box.textContent.includes("Nothing due"));
  assert.ok(!t.box.textContent.includes("boom"));
});

test("the task list separates yours, the assistant's and closed, and a closed item says why", async () => {
  const rows = [
    row("mine"), row("sleeping", { state: "snoozed", snooze_until: at(2026, 11, 4, 9, 0) }),
    row("assistant item", { kind: "task_due", owner: "assistant", work: "waiting_approval" }),
    row("finished", { state: "done", closed_why: "The made-up run finished" }),
    row("timed out", { state: "expired", closed_why: "This expired" }),
  ];
  const s = T.sections(rows);
  assert.deepEqual(s.map((x) => [x.title, x.rows.map((r) => r.title)]), [
    ["Yours", ["mine", "sleeping"]], ["The assistant's", ["assistant item"]], ["Closed", ["timed out", "finished"]],
  ]);
  const t = await setup(rows);
  await t.view("Tasks");
  assert.deepEqual(t.headings(), ["Yours", "The assistant's", "Closed"]);
  assert.ok(t.item("finished").textContent.includes("The made-up run finished"));
  assert.ok(t.item("assistant item").textContent.includes("Waiting for your approval"));
  assert.deepEqual(t.buttons("finished"), ["Undo"]);
  assert.deepEqual(t.buttons("timed out"), [], "the store cannot undo an expiry");
  assert.deepEqual(t.buttons("sleeping"), ["Done", "Dismiss", "Undo snooze"]);
});

test("the assistant's section is there even when empty", async () => {
  const t = await setup([row("mine")]);
  await t.view("Tasks");
  assert.deepEqual(t.headings(), ["Yours", "The assistant's"]);
});

for (const [label, action, until, said] of [
  ["Done", "done", null, "Done"], ["Snooze", "snooze", at(2026, 11, 4, 9, 0), "Snoozed until Fri 4 Dec, 9:00 am"], ["Dismiss", "dismiss", null, "Dismissed"],
]) {
  test(`${label} is one step, and the row stays with an Undo`, async () => {
    const rows = [row("overdue claim", { due_at: at(2026, 11, 1, 9, 0) })];
    const t = await setup(rows);
    assert.deepEqual(t.buttons("overdue claim"), ["Done", "Snooze", "Dismiss"]);
    await t.press("overdue claim", label);
    assert.deepEqual(t.calls.act, [[rows[0].id, action, until]]);
    assert.ok(t.item("overdue claim").textContent.includes(said), t.item("overdue claim").textContent);
    assert.deepEqual(t.buttons("overdue claim"), ["Undo"]);
    await t.press("overdue claim", "Undo");
    assert.deepEqual(t.calls.act[1], [rows[0].id, "undo", null]);
    assert.equal(t.calls.list, 2, "the list is read again after an undo");
    assert.deepEqual(t.buttons("overdue claim"), ["Done", "Snooze", "Dismiss"]);
  });
}

test("a proposal offers Accept and Dismiss; accepting reads the list again", async () => {
  const rows = [row("a made-up proposal", { state: "proposed" })];
  const t = await setup(rows);
  assert.deepEqual(t.buttons("a made-up proposal"), ["Accept", "Dismiss"]);
  await t.press("a made-up proposal", "Accept");
  assert.deepEqual(t.calls.act, [[rows[0].id, "accept", null]]);
  assert.equal(t.calls.list, 2);
});

test("a refused action says so plainly and reads the list again; a double press acts once", async () => {
  const rows = [row("overdue claim", { due_at: at(2026, 11, 1, 9, 0) })];
  const t = await setup(rows, { act: () => { throw new Error("boom"); } });
  const done = all(t.item("overdue claim")).find((n) => n.textContent === "Done" && n.tag === "button");
  done.click();
  done.click();
  await tick();
  assert.equal(t.calls.act.length, 1);
  assert.match(t.box.textContent, /Could not do that/);
  assert.equal(t.calls.list, 2);
});

test("the page's calls use the names the Rust commands take", async () => {
  const seen = [];
  const api = T.todayApi(async (...a) => { seen.push(a); });
  await api.expand();
  await api.list();
  await api.act(7, "snooze", 100);
  assert.deepEqual(seen, [["expand_canvas"], ["items_list"], ["item_act", { id: 7, action: "snooze", until: 100 }]]);
});

test("the page has the today section above the log, and the scripts in order", () => {
  const html = fs.readFileSync(path.join(__dirname, "..", "index.html"), "utf8");
  assert.match(html, /<section id="today" aria-label="Today"><\/section>\s*<div id="log"/);
  assert.deepEqual([...html.matchAll(/<script src="([^"]+)"/g)].map((m) => m[1]), ["dates.js", "router.js", "today.js", "chat.js", "canvas.js"]);
});

test("the list uses no browser storage and no innerHTML (text goes in as text)", () => {
  const src = fs.readFileSync(path.join(__dirname, "..", "today.js"), "utf8");
  for (const bad of ["localStorage", "sessionStorage", "indexedDB", "document.cookie", "innerHTML", "fetch(", "XMLHttpRequest", "WebSocket", "setInterval", "setTimeout"]) {
    assert.ok(!src.includes(bad), bad);
  }
});
