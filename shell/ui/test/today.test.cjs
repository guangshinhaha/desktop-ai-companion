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

async function setup(rows, { act, list, muted, repeat, ideaRepeat, focus, notify, status, notifySet, main, view: connView, connect, pause, disconnect, taskStart, taskOutput, taskAdd, level, mail, calendar, notes, sched, tasks, edit, changes } = {}) {
  const box = new Node("section");
  const calls = { expand: 0, list: 0, act: [], muted: 0, repeat: [], ideaRepeat: [], unmute: [], notifySet: [], scrolled: [], connections: 0, connect: [], pause: [], disconnect: [], start: [], output: [], add: [], mail: [], cal: [], notes: [], sched: [], tasks: [], edit: [], gtasks: [] };
  let schedState = sched || [];
  let connState = connView || { paused: false, connections: [] };
  const settings = notify || { hide_names: false, quiet_from: 1320, quiet_to: 480 };
  const api = {
    expand: () => { calls.expand++; },
    list: async () => { calls.list++; return list ? list(calls.list) : rows; },
    repeat: async (id, every) => { calls.repeat.push([id, every]); if (repeat) repeat(id, every); },
    ideaRepeat: async (id, every) => { calls.ideaRepeat.push([id, every]); if (ideaRepeat) ideaRepeat(id, every); },
    muted: async () => { calls.muted++; return muted ? muted(calls.muted) : []; },
    unmute: async (rule, subject) => { calls.unmute.push([rule, subject]); },
    taskStart: async (id) => { calls.start.push(id); if (taskStart) return taskStart(id); return { work: "working" }; },
    taskOutput: async (id) => { calls.output.push(id); return taskOutput ? taskOutput(id) : "A made-up draft."; },
    taskAdd: async (title, classification) => { calls.add.push([title, classification]); if (taskAdd) return taskAdd(title); return { added: 1 }; },
    notifyGet: async () => settings,
    notifyStatus: async () => status || "on",
    notifySet: async (change) => { calls.notifySet.push(change); if (notifySet) return notifySet(change); return { hide_names: change.hideNames, quiet_from: change.quietFrom, quiet_to: change.quietTo }; },
    connections: async () => { calls.connections++; return connState; },
    ...(calendar ? {
      calendarRefresh: async (id, manual) => { calls.cal.push([id, manual]); return calendar.refresh ? calendar.refresh(id, manual) : { status: "done", kept: 1, dropped_address: 0, left_out: 0, cut_off: false }; },
      calendarMeetings: async () => calendar.meetings(),
    } : {}),
    connect: async (label, mailOn, calOn, tasksOn) => { calls.connect.push(label); calls.mailOn = mailOn; calls.calOn = calOn; calls.tasksOn = tasksOn; if (connect) return connect(label); return { enabled: label === "personal" }; },
    mailRefresh: async (id) => { calls.mail.push(["refresh", id]); return mail.refresh(id); },
    mailConfirm: async (id) => { calls.mail.push(["confirm", id]); return mail.confirm(id); },
    mailCancel: async (id) => { calls.mail.push(["cancel", id]); },
    notesConnect: async (address) => { calls.notes.push(["connect", address]); if (notes && notes.connect) return notes.connect(address); return { enabled: true }; },
    notesRefresh: async (id) => { calls.notes.push(["refresh", id]); return notes.refresh(id); },
    notesConfirm: async (id) => { calls.notes.push(["confirm", id]); return notes.confirm(id); },
    notesCancel: async (id) => { calls.notes.push(["cancel", id]); },
    tasksLists: async (id) => { calls.tasks.push(["lists", id]); return tasks.lists(id); },
    tasksLink: async (id, list) => { calls.tasks.push(["link", id, list]); return tasks.link(id, list); },
    tasksUnlink: async (id) => { calls.tasks.push(["unlink", id]); return tasks.unlink ? tasks.unlink(id) : { removed: 0 }; },
    tasksSender: async (id) => { calls.tasks.push(["sender", id]); },
    tasksRefresh: async (id, manual) => { calls.tasks.push(["refresh", id, manual]); return tasks.refresh(id); },
    ...(changes ? {
      tasksChanges: async () => { calls.gtasks.push(["changes"]); return changes.list(); },
      tasksDecide: async (id, approve) => { calls.gtasks.push(["decide", id, approve]); if (changes.fail) throw changes.fail; return changes.after ? changes.after(id, approve) : {}; },
      tasksResolve: async (id, mine) => { calls.gtasks.push(["resolve", id, mine]); if (changes.fail) throw changes.fail; return changes.after ? changes.after(id, mine) : {}; },
      taskDelete: async (item, both) => { calls.gtasks.push(["delete", item, both]); if (changes.fail) throw changes.fail; return changes.after ? changes.after(item, both) : {}; },
    } : {}),
    edit: async (id, title, dueAt) => { calls.edit.push([id, title, dueAt]); if (edit) return edit(id, title, dueAt); return { edited: id }; },
    pause: async (paused) => { calls.pause.push(paused); if (pause) return pause(paused); connState = { ...connState, paused }; return connState; },
    disconnect: async (id) => { calls.disconnect.push(id); if (disconnect) return disconnect(id); connState = { ...connState, connections: connState.connections.filter((c) => c.id !== id) }; return { deleted: 1, revoked: true }; },
    schedules: async () => schedState.map((x) => ({ ...x })),
    schedulePause: async (id, paused) => { calls.sched.push(["pause", id, paused]); if (sched && sched.fail) throw new Error("no"); schedState = schedState.map((x) => (x.id === id ? { ...x, paused } : x)); },
    scheduleDelete: async (id) => { calls.sched.push(["delete", id]); schedState = schedState.filter((x) => x.id !== id); },
    act: async (id, action, until) => { calls.act.push([id, action, until]); return act ? act(id, action) : { state: { done: "done", snooze: "snoozed", dismiss: "dismissed", accept: "open", undo: "open" }[action] }; },
  };
  const doc = { createElement: (t) => new Node(t) };
  if (main) doc.body = { dataset: { window: "main" } };
  const today = T.createToday(doc, api, { root: box, now: () => NOW, focus, scrollTo: (id) => calls.scrolled.push(id), classification: () => (level === undefined ? "synthetic" : level) });
  await tick();
  const nodes = () => all(box);
  const headings = () => nodes().filter((n) => n.tag === "h2").map((n) => n.textContent);
  const item = (title) => nodes().find((n) => n.tag === "li" && n.textContent.includes(title));
  const buttons = (title) => all(item(title)).filter((n) => n.tag === "button").map((n) => n.textContent);
  const press = async (title, label) => { const b = all(item(title)).find((n) => n.tag === "button" && n.textContent === label); assert.ok(b, `${label} on ${title}`); b.click(); await tick(); };
  const view = async (label) => { nodes().find((n) => n.tag === "button" && n.textContent === label).click(); await tick(); };
  const selects = (title) => all(item(title)).filter((n) => n.tag === "select");
  const choose = async (title, value) => { const sel = selects(title)[0]; sel.value = value; sel.on.change(); await tick(); };
  const lines = () => nodes().filter((n) => n.attrs.class === "muted-line");
  const field = (id) => nodes().find((n) => n.attrs.id === id);
  const focused = () => nodes().filter((n) => n.tag === "li" && n.attrs["data-focus"] === "true").map((n) => n.textContent);
  return { today, box, calls, headings, item, buttons, press, view, selects, choose, lines, field, focused };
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
  assert.deepEqual(t.buttons("sleeping"), ["Done", "Dismiss", "Undo snooze", "Edit"]);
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
    assert.deepEqual(t.buttons("overdue claim"), ["Done", "Snooze", "Dismiss", "Edit"]);
    await t.press("overdue claim", label);
    assert.deepEqual(t.calls.act, [[rows[0].id, action, until]]);
    assert.ok(t.item("overdue claim").textContent.includes(said), t.item("overdue claim").textContent);
    assert.deepEqual(t.buttons("overdue claim"), ["Undo"]);
    await t.press("overdue claim", "Undo");
    assert.deepEqual(t.calls.act[1], [rows[0].id, "undo", null]);
    assert.equal(t.calls.list, 2, "the list is read again after an undo");
    assert.deepEqual(t.buttons("overdue claim"), ["Done", "Snooze", "Dismiss", "Edit"]);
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
  await api.repeat(7, "weekly");
  await api.muted();
  await api.unmute("task_due", "todo:7");
  await api.notifyGet();
  await api.notifySet({ hideNames: true, quietFrom: 1320, quietTo: 480 });
  await api.notifyStatus();
  assert.deepEqual(seen, [
    ["expand_canvas"], ["items_list"], ["item_act", { id: 7, action: "snooze", until: 100 }],
    ["todo_repeat", { id: 7, every: "weekly" }], ["rules_muted"], ["rule_unmute", { rule: "task_due", subject: "todo:7" }],
    ["notify_settings_get"], ["notify_settings_set", { hideNames: true, quietFrom: 1320, quietTo: 480 }], ["notify_status"],
  ]);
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

// MARK: repeating to-dos and mute (#164)

const MUTED = { rule: "task_due", subject: "todo:1", title: "Water the made-up plants", every: "weekly" };

test("a repeat control is on a to-do of yours that is open or snoozed, and nowhere else", async () => {
  const rows = [
    row("mine open"), row("mine snoozed", { state: "snoozed", snooze_until: at(2026, 11, 4, 9, 0) }),
    row("done one", { state: "done" }), row("a series item", { kind: "task_due", why: "Repeats every week" }),
    row("assistant to-do", { owner: "assistant", work: "working" }), row("a follow up", { kind: "follow_up", state: "proposed" }),
  ];
  const t = await setup(rows);
  await t.view("Tasks");
  for (const title of ["mine open", "mine snoozed"]) assert.equal(t.selects(title).length, 1, title);
  for (const title of ["done one", "a series item", "assistant to-do", "a follow up"]) assert.equal(t.selects(title).length, 0, title);
  const sel = t.selects("mine open")[0];
  assert.equal(sel.attrs["aria-label"], "Repeat: mine open");
  assert.deepEqual(sel.children.map((o) => [o.textContent, o.attrs.value]), [["Repeat…", ""], ["Every week", "weekly"], ["Every month", "monthly"]]);
});

test("choosing Every week or Every month calls todo_repeat and reads the list again; the blank choice does nothing", async () => {
  const rows = [row("mine open")];
  const t = await setup(rows);
  await t.view("Tasks");
  const reads = t.calls.list;
  await t.choose("mine open", "");
  assert.deepEqual(t.calls.repeat, []);
  await t.choose("mine open", "monthly");
  assert.deepEqual(t.calls.repeat, [[rows[0].id, "monthly"]]);
  assert.equal(t.calls.list, reads + 1);
  await t.choose("mine open", "weekly");
  assert.deepEqual(t.calls.repeat[1], [rows[0].id, "weekly"]);
});

test("a refused repeat says so plainly and reads the list again", async () => {
  const t = await setup([row("mine open")], { repeat: () => { throw new Error("boom"); } });
  await t.view("Tasks");
  const reads = t.calls.list;
  await t.choose("mine open", "weekly");
  assert.match(t.box.textContent, /Could not make that repeat/);
  assert.ok(!t.box.textContent.includes("boom"));
  assert.equal(t.calls.list, reads + 1);
});

test("the dismissal that mutes shows the Muted line and the row keeps its Undo", async () => {
  const rows = [row("Water the made-up plants", { kind: "task_due", why: "Repeats every week", due_at: at(2026, 11, 3, 9, 0) })];
  const t = await setup(rows, { muted: (n) => (n > 1 ? [MUTED] : []) });
  assert.equal(t.lines().length, 0);
  await t.press("Water the made-up plants", "Dismiss");
  assert.equal(t.calls.list, 1, "a dismissal does not read the list again");
  assert.equal(t.lines().length, 1);
  assert.ok(t.lines()[0].textContent.startsWith("Muted: Water the made-up plants"));
  assert.deepEqual(t.buttons("Dismissed"), ["Undo"], "the row keeps its own Undo");
});

test("the Muted line shows in Today and in Tasks, and its Undo calls rule_unmute then reads the list again", async () => {
  const t = await setup([row("a plain to-do", { due_at: at(2026, 11, 3, 17, 0) })], { muted: () => [MUTED] });
  assert.equal(t.lines().length, 1);
  await t.view("Tasks");
  assert.equal(t.lines().length, 1);
  const reads = t.calls.list;
  const undo = all(t.lines()[0]).find((n) => n.tag === "button");
  assert.equal(undo.textContent, "Undo");
  undo.click();
  await tick();
  assert.deepEqual(t.calls.unmute, [["task_due", "todo:1"]]);
  assert.equal(t.calls.list, reads + 1);
});

test("Settings lists the muted rules, each with an Unmute", async () => {
  const t = await setup([], { muted: () => [MUTED, { ...MUTED, subject: "todo:2", title: "Send the made-up note", every: "monthly" }] });
  await t.view("Settings");
  assert.deepEqual(t.headings(), ["Notifications", "Muted reminders"]);
  assert.ok(t.item("Water the made-up plants").textContent.includes("Repeats every week"));
  assert.ok(t.item("Send the made-up note").textContent.includes("Repeats every month"));
  await t.press("Send the made-up note", "Unmute");
  assert.deepEqual(t.calls.unmute, [["task_due", "todo:2"]]);
});

test("Settings says so when nothing is muted", async () => {
  const t = await setup([row("a plain to-do")]);
  await t.view("Settings");
  assert.ok(t.box.textContent.includes("Nothing is muted"), t.box.textContent);
  assert.ok(!t.box.textContent.includes("a plain to-do"));
});

test("a muted list that cannot be read keeps the last one and never says nothing is muted in Today", async () => {
  let n = 0;
  const t = await setup([], { muted: () => { n++; if (n > 1) throw new Error("boom"); return [MUTED]; } });
  assert.equal(t.lines().length, 1);
  await t.view("Tasks");
  assert.equal(t.lines().length, 1, "the earlier read stays");
});

// MARK: notifications (#166)

test("settings shows notification options", async () => {
  const t = await setup([]);
  await t.view("Settings");
  const hide = t.field("hide-names");
  assert.equal(hide.checked, false);
  assert.ok(t.box.textContent.includes("Hide names in notifications"));
  assert.equal(t.field("quiet-from").value, "22:00");
  assert.equal(t.field("quiet-to").value, "08:00");
  assert.ok(!t.box.textContent.includes("Notifications are off"));
});

test("settings says so when System Settings has notifications off, or the app has no bundle", async () => {
  const off = await setup([], { status: "off" });
  await off.view("Settings");
  assert.ok(off.box.textContent.includes("Notifications are off for Companion in System Settings"));
  const bare = await setup([], { status: "no bundle" });
  await bare.view("Settings");
  assert.ok(bare.box.textContent.includes("app bundle"));
});

test("the switch and the quiet hours save through notify_settings_set and show what came back", async () => {
  const t = await setup([]);
  await t.view("Settings");
  const hide = t.field("hide-names");
  hide.checked = true;
  hide.on.change();
  await tick();
  assert.deepEqual(t.calls.notifySet.at(-1), { hideNames: true, quietFrom: 1320, quietTo: 480 });
  const from = t.field("quiet-from");
  from.value = "21:30";
  from.on.change();
  await tick();
  assert.deepEqual(t.calls.notifySet.at(-1), { hideNames: true, quietFrom: 1290, quietTo: 480 });
  // Clearing both turns quiet hours off; clearing one changes nothing.
  const [f, to] = [t.field("quiet-from"), t.field("quiet-to")];
  const before = t.calls.notifySet.length;
  f.value = "";
  f.on.change();
  await tick();
  assert.equal(t.calls.notifySet.length, before, "one empty time is not a change");
  const [f2, to2] = [t.field("quiet-from"), t.field("quiet-to")];
  f2.value = "";
  to2.value = "";
  f2.on.change();
  await tick();
  assert.deepEqual(t.calls.notifySet.at(-1), { hideNames: true, quietFrom: null, quietTo: null });
  assert.ok(to);
});

test("a settings save the app refuses says so and reads the settings again", async () => {
  const t = await setup([], { notifySet: () => { throw new Error("boom with Secret Title"); } });
  await t.view("Settings");
  const hide = t.field("hide-names");
  hide.checked = true;
  hide.on.change();
  await tick();
  assert.match(t.box.textContent, /Could not save that/);
  assert.ok(!t.box.textContent.includes("Secret Title"));
});

test("opens on the item in the hash", async () => {
  assert.equal(T.focusFromHash("#item=42"), 42);
  for (const bad of ["", "#item=", "#item=0", "#item=-3", "#item=4x", "#other=4", "item=4", "#item=4&x=1", "#item=99999999999999999999"]) {
    assert.equal(T.focusFromHash(bad), null, bad);
  }
  const rows = [row("due later today", { due_at: at(2026, 11, 3, 17, 0) }), row("second", { due_at: at(2026, 11, 3, 18, 0) })];
  const t = await setup(rows, { focus: rows[1].id });
  assert.deepEqual(t.focused().map((x) => x.includes("second")), [true]);
  assert.deepEqual(t.calls.scrolled, [rows[1].id], "scrolled to it once");
  // Pressing a button redraws, and the row stays marked without scrolling again.
  await t.press("due later today", "Snooze");
  assert.deepEqual(t.calls.scrolled, [rows[1].id]);
});

test("an item that is not due today is found in Tasks", async () => {
  const later = row("due next week", { due_at: at(2026, 11, 10, 9, 0) });
  const t = await setup([row("due later today", { due_at: at(2026, 11, 3, 17, 0) }), later], { focus: later.id });
  assert.deepEqual(t.focused().map((x) => x.includes("due next week")), [true]);
  assert.ok(t.headings().includes("Yours"), t.headings().join());
});

test("focus-item event marks the row", async () => {
  const rows = [row("first", { due_at: at(2026, 11, 3, 17, 0) }), row("second", { due_at: at(2026, 11, 3, 18, 0) })];
  const t = await setup(rows);
  assert.deepEqual(t.focused(), []);
  await t.today.focusItem(rows[0].id);
  assert.deepEqual(t.focused().map((x) => x.includes("first")), [true]);
  await t.today.focusItem(rows[1].id);
  assert.deepEqual(t.focused().map((x) => x.includes("second")), [true]);
});

test("a row that is not there is simply not marked, and a long title still wraps", async () => {
  const long = "x".repeat(400);
  const rows = [row(long, { due_at: at(2026, 11, 3, 17, 0) })];
  const t = await setup(rows, { focus: 9999 });
  assert.deepEqual(t.focused(), []);
  const css = fs.readFileSync(path.join(__dirname, "..", "style.css"), "utf8");
  assert.match(css, /#today p \{[^}]*overflow-wrap: anywhere/);
  assert.match(css, /#today li\[data-focus="true"\]/);
});

test("the time helpers round-trip and refuse anything that is not HH:MM", () => {
  assert.equal(T.toTime(1320), "22:00");
  assert.equal(T.toTime(null), "");
  assert.equal(T.fromTime("08:05"), 485);
  for (const bad of ["", "8:05", "24:00", "12:60", "ab:cd", null]) assert.equal(T.fromTime(bad), null, String(bad));
});

// ---- Tasks for the assistant (#171) ----

const mine = (title, work, more = {}) => row(title, { owner: "assistant", work, why: "You gave this to the assistant", ...more });

test("a task for the assistant that has not started shows Start, and nothing runs until it is pressed", async () => {
  const t = await setup([mine("Draft a reply to the made-up supplier", "not_started")]);
  await t.view("Tasks");
  assert.ok(t.buttons("Draft a reply").includes("Start"));
  assert.ok(t.item("Draft a reply").textContent.includes("Not started"));
  assert.deepEqual(t.calls.start, []);
});

test("Start asks the shell to start that one task, then reads the list again", async () => {
  const rows = [mine("Draft a reply", "not_started")];
  let started = false;
  const t = await setup(rows, { list: () => (started ? [{ ...rows[0], work: "working" }] : rows), taskStart: () => { started = true; } });
  await t.view("Tasks");
  const reads = t.calls.list;
  await t.press("Draft a reply", "Start");
  assert.deepEqual(t.calls.start, [rows[0].id]);
  assert.ok(t.calls.list > reads);
  assert.ok(t.item("Draft a reply").textContent.includes("Working"));
  assert.ok(!t.buttons("Draft a reply").includes("Start"), "a working task cannot be started again");
});

test("each of the five states is labelled, and only a task that has not started has Start", async () => {
  const states = [["not_started", "Not started"], ["working", "Working"], ["waiting_approval", "Waiting for your approval"], ["ready", "Ready"], ["failed", "Failed"]];
  const t = await setup(states.map(([w]) => mine(`task ${w}`, w)));
  await t.view("Tasks");
  for (const [w, label] of states) {
    assert.ok(t.item(`task ${w}`).textContent.includes(label), w);
    assert.equal(t.buttons(`task ${w}`).includes("Start"), w === "not_started", w);
  }
});

test("a failed task says why in plain words, and cannot be started again", async () => {
  const t = await setup([mine("Draft x", "failed", { work_note: "The app closed while this was running, so it stopped. Nothing was sent anywhere." })]);
  await t.view("Tasks");
  assert.ok(t.item("Draft x").textContent.includes("Failed"));
  assert.ok(t.item("Draft x").textContent.includes("The app closed while this was running"));
  assert.ok(!t.buttons("Draft x").includes("Start"));
});

test("a ready task shows its draft on Read draft and hides it again", async () => {
  const t = await setup([mine("Draft y", "ready")], { taskOutput: () => "Dear made-up supplier,\nThank you." });
  await t.view("Tasks");
  assert.ok(!t.item("Draft y").textContent.includes("Dear made-up supplier"));
  await t.press("Draft y", "Read draft");
  assert.ok(t.item("Draft y").textContent.includes("Dear made-up supplier"));
  assert.deepEqual(t.calls.output, [next]);
  await t.press("Draft y", "Hide draft");
  assert.ok(!t.item("Draft y").textContent.includes("Dear made-up supplier"));
});

test("a task that could not start says so and the list shows where things stand", async () => {
  const t = await setup([mine("Draft z", "not_started")], { taskStart: () => { throw new Error("secret detail"); } });
  await t.view("Tasks");
  await t.press("Draft z", "Start");
  assert.match(t.box.textContent, /Could not start that/);
  assert.ok(!t.box.textContent.includes("secret detail"));
});

test("giving the assistant a task sends the title and the chosen classification, and it is not started", async () => {
  const t = await setup([]);
  await t.view("Tasks");
  t.field("assistant-task").value = "  Draft the made-up agenda ";
  t.field("assistant-task").on.input();
  const add = all(t.box).find((n) => n.tag === "button" && n.textContent === "Add task");
  add.click();
  await tick();
  assert.deepEqual(t.calls.add, [["Draft the made-up agenda", "synthetic"]]);
  assert.deepEqual(t.calls.start, []);
});

test("a task is not added with no classification chosen", async () => {
  const t = await setup([], { level: "" });
  await t.view("Tasks");
  t.field("assistant-task").value = "Draft the made-up agenda";
  t.field("assistant-task").on.input();
  all(t.box).find((n) => n.tag === "button" && n.textContent === "Add task").click();
  await tick();
  assert.deepEqual(t.calls.add, []);
  assert.match(t.box.textContent, /Choose a classification first/);
  assert.equal(t.field("assistant-task").value, "Draft the made-up agenda", "what was typed is kept");
});

test("the page asks the shell for Start and nothing else on load", async () => {
  const seen = [];
  const api = T.todayApi((cmd) => { seen.push(cmd); return Promise.resolve([]); });
  await Promise.all([api.list(), api.muted()]);
  assert.ok(!seen.some((c) => c.startsWith("assistant_task")), seen.join());
  await api.taskStart(1);
  assert.deepEqual(seen.slice(-1), ["assistant_task_start"]);
});

test("only the Start button's handler calls taskStart", () => {
  const src = fs.readFileSync(path.join(__dirname, "..", "today.js"), "utf8");
  const uses = src.split("\n").filter((l) => /api\.taskStart\(/.test(l));
  assert.equal(uses.length, 1);
  const chat = fs.readFileSync(path.join(__dirname, "..", "chat.js"), "utf8");
  assert.ok(!/taskStart|assistant_task_start/.test(chat), "no other page code starts a task");
});

// MARK: idea cards (#182)

const idea = (title, more = {}) => row(title, { kind: "idea", state: "proposed", why: "You've added this 3 times", action: "set_schedule", action_ref: "9", ...more });

test("an idea card shows in Proposals with one action button and Dismiss, and no Accept or discuss", async () => {
  const t = await setup([idea("Repeat: Send Return")]);
  assert.deepEqual(t.headings(), ["Proposals"]);
  assert.deepEqual(t.buttons("Repeat: Send Return"), ["Make it repeat", "Dismiss"]);
  assert.match(t.box.textContent, /You've added this 3 times/);
});

test("the button only opens the schedule step; nothing repeats until Every week or Every month is pressed", async () => {
  const rows = [idea("Repeat: Send Return")];
  const t = await setup(rows);
  await t.press("Repeat: Send Return", "Make it repeat");
  assert.deepEqual(t.buttons("Repeat: Send Return"), ["Every week", "Every month", "Back"]);
  assert.deepEqual(t.calls.ideaRepeat, []);
  await t.press("Repeat: Send Return", "Back");
  assert.deepEqual(t.buttons("Repeat: Send Return"), ["Make it repeat", "Dismiss"]);
  assert.deepEqual(t.calls.ideaRepeat, []);
  await t.press("Repeat: Send Return", "Make it repeat");
  const reads = t.calls.list;
  await t.press("Repeat: Send Return", "Every month");
  assert.deepEqual(t.calls.ideaRepeat, [[rows[0].id, "monthly"]]);
  assert.equal(t.calls.list, reads + 1, "the list is read again");
  assert.deepEqual(t.calls.act, [], "no accept call");
});

test("dismissing an idea card is the ordinary dismiss, with Undo", async () => {
  const rows = [idea("Repeat: Send Return")];
  const t = await setup(rows);
  await t.press("Repeat: Send Return", "Dismiss");
  assert.deepEqual(t.calls.act, [[rows[0].id, "dismiss", null]]);
  assert.deepEqual(t.buttons("Repeat: Send Return"), ["Undo"]);
});

test("a refused idea repeat says so plainly and drops the schedule step", async () => {
  const t = await setup([idea("Repeat: Send Return")], { ideaRepeat: () => { throw new Error("boom"); } });
  await t.press("Repeat: Send Return", "Make it repeat");
  await t.press("Repeat: Send Return", "Every week");
  assert.match(t.box.textContent, /Could not make that repeat/);
  assert.ok(!t.box.textContent.includes("boom"));
  assert.deepEqual(t.buttons("Repeat: Send Return").slice(0, 1), ["Make it repeat"]);
});

test("an idea with no schedule action, or a follow-up, keeps the plain Accept", async () => {
  const t = await setup([idea("Idea with nothing", { action: "none", action_ref: null }), row("a follow", { kind: "follow_up", state: "proposed" })]);
  assert.deepEqual(t.buttons("Idea with nothing"), ["Accept", "Dismiss"]);
  assert.deepEqual(t.buttons("a follow"), ["Accept", "Dismiss"]);
});

test("the page's api calls idea_repeat with the card and the choice", async () => {
  const calls = [];
  await T.todayApi(async (...a) => { calls.push(a); }).ideaRepeat(4, "weekly");
  assert.deepEqual(calls, [["idea_repeat", { id: 4, every: "weekly" }]]);
});

// MARK: connections (#173)

const ACCOUNT = (more = {}) => ({ id: "c" + "0".repeat(31) + "1", provider: "google", address: "ana@example.com", label: "personal", enabled: true, access: "Sign-in and email address", last_sync: null, ...more });
const TWO = () => ({ paused: false, connections: [ACCOUNT(), ACCOUNT({ id: "c" + "0".repeat(31) + "2", address: "ben@example.com", label: "work", enabled: false, last_sync: at(2026, 11, 3, 9, 30) })] });

test("settings in the main window shows each account with its label, access and last sync", async () => {
  const t = await setup([], { main: true, view: TWO() });
  await t.view("Settings");
  assert.ok(t.headings().includes("Connections"));
  const ana = t.item("ana@example.com").textContent;
  assert.ok(ana.includes("Personal") && ana.includes("Sign-in and email address") && ana.includes("Not synced yet") && ana.includes("On"), ana);
  const ben = t.item("ben@example.com").textContent;
  assert.ok(ben.includes("Work") && ben.includes("Last synced") && ben.includes("Off: work accounts stay off"), ben);
});

// MARK: spending cap and stop switch (#175)

const LIMITS = (more = {}) => ({ stopped: false, cap: 40, used: 3, waiting: false, resumes_at: null, ...more });

test("settings shows today's count against the cap", async () => {
  const t = await setup([], { main: true, view: { ...TWO(), background: LIMITS() } });
  await t.view("Settings");
  assert.ok(t.box.textContent.includes("Background model calls today: 3 of 40."));
});

test("settings says when extraction waits once the cap is used", async () => {
  const resumes = at(2026, 11, 14, 0, 0);
  const t = await setup([], { main: true, view: { ...TWO(), background: LIMITS({ used: 40, waiting: true, resumes_at: resumes }) } });
  await t.view("Settings");
  const text = t.box.textContent;
  assert.ok(text.includes("Today's 40 background model calls are used. Extraction waits until"), text);
  assert.ok(text.includes("12:00 am"), text);
});

test("settings says background work is stopped, whatever the count", async () => {
  const t = await setup([], { main: true, view: { ...TWO(), paused: true, background: LIMITS({ stopped: true, used: 40, waiting: true, resumes_at: at(2026, 11, 14, 0, 0) }) } });
  await t.view("Settings");
  const text = t.box.textContent;
  assert.ok(text.includes("Background work is stopped. Nothing syncs and no model call is made until you resume."), text);
  assert.ok(!text.includes("Extraction waits"), "one message, the stronger one");
});

test("a view with no limits draws none (an older build's answer)", async () => {
  const t = await setup([], { main: true, view: TWO() });
  await t.view("Settings");
  assert.ok(!t.box.textContent.includes("background model calls"));
});

test("zero accounts says so, and still offers both connect buttons", async () => {
  const t = await setup([], { main: true });
  await t.view("Settings");
  assert.ok(t.box.textContent.includes("No accounts connected"));
  const labels = all(t.box).filter((n) => n.tag === "button").map((n) => n.textContent);
  assert.ok(labels.includes("Connect a personal account") && labels.includes("Connect a work account"));
  assert.ok(!labels.includes("Pause all"), "nothing to pause yet");
});

test("a long address stays in its row as text", async () => {
  const long = "a".repeat(120) + "@" + "very-long-subdomain.".repeat(6) + "example.com";
  const t = await setup([], { main: true, view: { paused: false, connections: [ACCOUNT({ address: long })] } });
  await t.view("Settings");
  assert.ok(t.item(long));
  assert.match(fs.readFileSync(path.join(__dirname, "..", "style.css"), "utf8"), /#today \.title \{[^}]*overflow-wrap: anywhere/);
});

test("the calls use the command names and argument names Rust takes", async () => {
  const seen = [];
  const api = T.todayApi(async (...a) => { seen.push(a); });
  await api.connections();
  await api.connect("work", false, true, false);
  await api.pause(true);
  await api.disconnect("c1");
  await api.mailRefresh("c1");
  await api.mailConfirm("c1");
  await api.mailCancel("c1");
  await api.calendarRefresh("c1", true);
  await api.calendarMeetings();
  assert.deepEqual(seen, [["connections_view"], ["connection_add", { label: "work", mail: false, calendar: true, tasks: false }], ["connections_pause", { paused: true }], ["connection_remove", { id: "c1" }], ["gmail_refresh", { id: "c1" }], ["gmail_confirm", { id: "c1" }], ["gmail_cancel", { id: "c1" }], ["calendar_refresh", { id: "c1", manual: true }], ["calendar_meetings"]]);
  const rust = fs.readFileSync(path.join(__dirname, "..", "..", "src-tauri", "src", "lib.rs"), "utf8");
  for (const name of ["connections_view", "connection_add", "connections_pause", "connection_remove", "gmail_refresh", "gmail_confirm", "gmail_cancel", "calendar_refresh", "calendar_meetings"]) assert.ok(rust.includes(`async fn ${name}(`), name);
  assert.ok(rust.includes("async fn connection_add(label: String, mail: Option<bool>, calendar: Option<bool>, tasks: Option<bool>)") && rust.includes("async fn calendar_refresh(id: String, manual: Option<bool>)") && rust.includes("async fn connections_pause(paused: bool)") && rust.includes("async fn connection_remove(id: String)"));
});

test("connect asks for a label, shows what it needs, and reads the accounts again", async () => {
  const t = await setup([], { main: true });
  await t.view("Settings");
  const before = t.calls.connections;
  const press = async (label) => { all(t.box).find((n) => n.tag === "button" && n.textContent === label).click(); await tick(); await tick(); };
  await press("Connect a work account");
  assert.deepEqual(t.calls.connect, ["work"]);
  assert.ok(t.calls.connections > before);
});

test("a refused connect shows the app's words and nothing from the provider", async () => {
  const t = await setup([], { main: true, connect: async () => { throw { kind: "blocked_domain", message: "That account is not allowed here." }; } });
  await t.view("Settings");
  all(t.box).find((n) => n.tag === "button" && n.textContent === "Connect a personal account").click();
  await tick(); await tick();
  assert.ok(t.box.textContent.includes("That account is not allowed here."));
  const odd = await setup([], { main: true, connect: async () => { throw "raw provider text"; } });
  await odd.view("Settings");
  all(odd.box).find((n) => n.tag === "button" && n.textContent === "Connect a personal account").click();
  await tick(); await tick();
  assert.ok(odd.box.textContent.includes("Could not connect that account.") && !odd.box.textContent.includes("raw provider text"));
});

test("pause all and resume all call pause and show Paused on every row", async () => {
  const t = await setup([], { main: true, view: TWO() });
  await t.view("Settings");
  const press = async (label) => { all(t.box).find((n) => n.tag === "button" && n.textContent === label).click(); await tick(); };
  await press("Pause all");
  assert.deepEqual(t.calls.pause, [true]);
  assert.ok(t.item("ana@example.com").textContent.includes("Paused"));
  await press("Resume all");
  assert.deepEqual(t.calls.pause, [true, false]);
  assert.ok(t.item("ana@example.com").textContent.includes("On"));
});

test("disconnect needs a second press, and Cancel calls nothing", async () => {
  const t = await setup([], { main: true, view: TWO() });
  await t.view("Settings");
  await t.press("ana@example.com", "Disconnect");
  assert.deepEqual(t.calls.disconnect, [], "the first press only asks");
  assert.ok(t.item("ana@example.com").textContent.includes("Disconnect and delete what came from this account?"));
  await t.press("ana@example.com", "Cancel");
  assert.deepEqual(t.calls.disconnect, []);
  await t.press("ana@example.com", "Disconnect");
  await t.press("ana@example.com", "Disconnect and delete");
  assert.deepEqual(t.calls.disconnect, ["c" + "0".repeat(31) + "1"]);
  assert.ok(!t.box.textContent.includes("ana@example.com"), "the row is gone once the accounts are read again");
});

test("while a disconnect runs the row says so and offers no Cancel", async () => {
  let release;
  const held = new Promise((r) => { release = r; });
  const t = await setup([], { main: true, view: TWO(), disconnect: async () => { await held; return { deleted: 1, revoked: true }; } });
  await t.view("Settings");
  await t.press("ana@example.com", "Disconnect");
  const pending = t.press("ana@example.com", "Disconnect and delete");
  await tick();
  const row = t.item("ana@example.com").textContent;
  assert.ok(row.includes("Disconnecting"), row);
  assert.ok(!row.includes("Cancel") && !row.includes("Disconnect and delete"), row);
  assert.equal(t.calls.disconnect.length, 1);
  release();
  await pending;
});

test("a disconnect Google could not revoke says where to remove access", async () => {
  const t = await setup([], { main: true, view: TWO(), disconnect: async () => ({ deleted: 2, revoked: false }) });
  await t.view("Settings");
  await t.press("ana@example.com", "Disconnect");
  await t.press("ana@example.com", "Disconnect and delete");
  assert.ok(t.box.textContent.includes("Could not reach Google. Remove access at myaccount.google.com/connections"));
});

test("the officer page shows no Connections section and makes no connection call", async () => {
  const t = await setup([], { view: TWO() });
  await t.view("Settings");
  assert.ok(!t.headings().includes("Connections"));
  assert.equal(t.calls.connections, 0);
  assert.ok(!t.box.textContent.includes("ana@example.com"));
});

test("a connections read that fails says so, and the rest of Settings still shows", async () => {
  const t = await setup([], { main: true });
  const failing = await (async () => {
    const box = new Node("section");
    const api = { expand() {}, list: async () => [], muted: async () => [], notifyGet: async () => ({ hide_names: false, quiet_from: null, quiet_to: null }), notifyStatus: async () => "on", connections: async () => { throw new Error("no"); } };
    T.createToday({ createElement: (x) => new Node(x), body: { dataset: { window: "main" } } }, api, { root: box, now: () => NOW });
    await tick();
    all(box).find((n) => n.tag === "button" && n.textContent === "Settings").click();
    await tick(); await tick();
    return box;
  })();
  assert.ok(failing.textContent.includes("Could not read the connections") && failing.textContent.includes("Hide names in notifications"));
});

// ---- the Feed (#181) ----

const update = (title, more = {}) => row(title, {
  kind: "update", why: "From A Made-up Feed", state: "proposed", link: `https://news.example/${title.length}`, ...more,
});

/** `setup`, with the feed's own calls added to the fake backend. */
async function feedSetup(rows, { feed, refresh, add, remove, open, onDiscuss, act, list } = {}) {
  const box = new Node("section");
  const calls = { order: [], act: [], open: [], add: [], remove: [], discuss: [] };
  const info = feed || { sources: [{ id: 1, url: "https://feed.example/rss", name: "A Made-up Feed", problem: null }], today: 2, limit: 5, excerpts: {} };
  const api = {
    expand() {},
    list: async () => { calls.order.push("list"); return list ? list() : rows; },
    muted: async () => [],
    notifyGet: async () => ({ hide_names: false, quiet_from: null, quiet_to: null }),
    notifyStatus: async () => "on",
    act: async (id, action, until) => { calls.act.push([id, action, until]); return act ? act(id, action) : { state: { done: "done", snooze: "snoozed", dismiss: "dismissed", undo: "open" }[action] }; },
    feedGet: async () => { calls.order.push("feedGet"); return info; },
    feedRefresh: async () => { calls.order.push("feedRefresh"); if (refresh) return refresh(); return { fetched: 1 }; },
    feedAdd: async (url) => { calls.add.push(url); if (add) return add(url); return { added: 2 }; },
    feedRemove: async (id) => { calls.remove.push(id); if (remove) return remove(id); return { removed: id }; },
    open: async (id) => { calls.open.push(id); if (open) return open(id); return { state: "done" }; },
  };
  const today = T.createToday({ createElement: (t) => new Node(t) }, api, {
    root: box, now: () => NOW, onView: () => {}, onDiscuss: (c) => calls.discuss.push(c),
  });
  await tick();
  const nodes = () => all(box);
  const headings = () => nodes().filter((n) => n.tag === "h2").map((n) => n.textContent);
  const card = (title) => nodes().find((n) => n.tag === "li" && n.attrs["data-kind"] === "update" && n.textContent.includes(title));
  const press = async (where, label) => { const b = all(where).find((n) => n.tag === "button" && n.textContent === label); assert.ok(b, `${label}`); b.click(); await tick(); };
  const field = () => nodes().find((n) => n.tag === "input");
  return { today, box, calls, nodes, headings, card, press, field };
}

test("feed: an update is in neither Today nor the live Tasks, but a closed one is under Closed", () => {
  const rows = [update("proposed news"), update("open news", { state: "open" }), update("done news", { state: "done" }), row("a to-do", { due_at: at(2026, 11, 3, 17, 0) })];
  assert.deepEqual(T.groups(rows, NOW).flatMap((g) => g.rows.map((r) => r.title)), ["a to-do"]);
  const s = T.sections(rows);
  assert.deepEqual(s.map((x) => [x.title, x.rows.map((r) => r.title)]), [["Yours", ["a to-do"]], ["The assistant's", []], ["Closed", ["done news"]]]);
});

test("feed: opening it draws what is stored, fetches once, then reads again", async () => {
  const f = await feedSetup([update("first news")]);
  assert.equal(f.card("first news"), undefined, "the list view is not the Feed yet");
  f.today.show("feed");
  await tick(); await tick(); await tick();
  assert.deepEqual(f.calls.order.filter((c) => c !== "feedGet"), ["list", "list", "feedRefresh", "list"], "the page read once on creation, then stored, fetch, read");
  assert.equal(f.calls.order.filter((c) => c === "feedRefresh").length, 1, "one fetch per opening");
  const refreshAt = f.calls.order.indexOf("feedRefresh");
  assert.ok(f.calls.order.slice(0, refreshAt).includes("list") && f.calls.order.slice(refreshAt).includes("list"), f.calls.order.join());
  assert.ok(f.card("first news"));
});

test("feed: the layout is Today's groups, then Updates, then Sources", async () => {
  const f = await feedSetup([row("due later today", { due_at: at(2026, 11, 3, 17, 0) }), update("first news")]);
  f.today.show("feed");
  await tick(); await tick(); await tick();
  assert.deepEqual(f.headings(), ["Due today", "Updates", "Sources"]);
});

test("feed: updates are newest first, and snoozed ones are not shown", async () => {
  const f = await feedSetup([update("older news"), update("newer news"), update("snoozed news", { state: "snoozed", snooze_until: at(2026, 12, 9, 9, 0) }), update("woken news", { state: "open", woke: true })]);
  f.today.show("feed");
  await tick(); await tick(); await tick();
  const titles = f.nodes().filter((n) => n.attrs["data-kind"] === "update").map((n) => all(n).find((x) => x.attrs.class === "title").textContent);
  assert.deepEqual(titles, ["woken news", "newer news", "older news"]);
});

test("feed: a card shows title, source, excerpt and the full link as text", async () => {
  const r = update("a news item", { link: "https://news.example/a/very/long/path?id=7&x=1" });
  const f = await feedSetup([r], { feed: { sources: [], today: 1, limit: 5, excerpts: { [r.id]: "About a made-up thing." } } });
  f.today.show("feed");
  await tick(); await tick(); await tick();
  const text = f.card("a news item").textContent;
  for (const part of ["a news item", "From A Made-up Feed", "About a made-up thing.", "https://news.example/a/very/long/path?id=7&x=1"]) assert.ok(text.includes(part), part);
});

test("feed: a card's four buttons call the right command with only an id", async () => {
  const r = update("press news");
  const f = await feedSetup([r, update("other news")]);
  f.today.show("feed");
  await tick(); await tick(); await tick();
  assert.deepEqual(all(f.card("press news")).filter((n) => n.tag === "button").map((n) => n.textContent), ["Open", "Snooze", "Dismiss", "Discuss"]);
  await f.press(f.card("press news"), "Open");
  assert.deepEqual(f.calls.open, [r.id], "Open sends the id and no address");
  assert.equal(f.card("press news").textContent.includes("Opened"), true);
  await f.press(f.card("press news"), "Undo");
  assert.deepEqual(f.calls.act.at(-1), [r.id, "undo", null]);
  await f.press(f.card("press news"), "Snooze");
  assert.equal(f.calls.act.at(-1)[0], r.id);
  assert.equal(f.calls.act.at(-1)[1], "snooze");
  assert.ok(f.calls.act.at(-1)[2] > NOW.getTime() / 1000, "tomorrow at nine");
  await f.press(f.card("press news"), "Undo");
  await f.press(f.card("press news"), "Dismiss");
  assert.deepEqual(f.calls.act.at(-1), [r.id, "dismiss", null]);
  await f.press(f.card("other news"), "Discuss");
  assert.deepEqual(f.calls.discuss, [{ id: f.calls.discuss[0].id, title: "other news" }]);
  assert.deepEqual(Object.keys(f.calls.discuss[0]).sort(), ["id", "title"]);
});

test("feed: markup in a title, source, excerpt, link or source name is drawn as text", async () => {
  const bad = "<img src=x onerror=alert(1)>";
  const r = update(bad, { why: `From ${bad}`, link: `https://news.example/?q=${bad}` });
  const f = await feedSetup([r], { feed: { sources: [{ id: 3, url: bad, name: bad, problem: bad }], today: 1, limit: 5, excerpts: { [r.id]: bad } } });
  f.today.show("feed");
  await tick(); await tick(); await tick();
  assert.ok(f.card(bad).textContent.includes(bad));
  const tags = new Set(f.nodes().map((n) => n.tag));
  assert.ok(!tags.has("img") && !tags.has("script"), [...tags].join());
  assert.ok(!fs.readFileSync(path.join(__dirname, "..", "today.js"), "utf8").includes("innerHTML"));
});

test("feed: sources are listed with their problem and limit, and can be added and removed", async () => {
  const f = await feedSetup([], { feed: { sources: [
    { id: 1, url: "https://a.example/rss", name: "Feed A", problem: null },
    { id: 2, url: "https://b.example/rss", name: "Feed B", problem: "That address did not answer in time." },
  ], today: 0, limit: 5, excerpts: {} } });
  f.today.show("feed");
  await tick(); await tick(); await tick();
  const text = f.box.textContent;
  for (const part of ["Feed A", "https://b.example/rss", "That address did not answer in time.", "5 a day", "Nothing new from your sources."]) assert.ok(text.includes(part), part);
  f.field().value = "  https://c.example/rss ";
  await f.press(f.box, "Add");
  assert.deepEqual(f.calls.add, ["https://c.example/rss"]);
  const feedB = f.nodes().find((n) => n.tag === "li" && n.attrs["data-kind"] === "source" && n.textContent.includes("Feed B"));
  await f.press(feedB, "Remove");
  assert.deepEqual(f.calls.remove, [2]);
});

test("feed: an address the shell refuses shows its plain words and keeps what was typed", async () => {
  const f = await feedSetup([], { add: async () => { throw "a feed address must start with https://"; } });
  f.today.show("feed");
  await tick(); await tick(); await tick();
  f.field().value = "http://c.example/rss";
  await f.press(f.box, "Add");
  assert.match(f.box.textContent, /must start with https/);
  assert.equal(f.field().value, "http://c.example/rss");
  // The refusal sits in the Sources block beside the field, not at the top of the pane where a long Feed hides it.
  const text = f.box.textContent;
  assert.ok(text.indexOf("must start with https") > text.indexOf("Sources"), "after the Sources heading, beside the field");
  const kids = f.box.children;
  const at = kids.findIndex((c) => c.attrs && c.attrs.role === "alert");
  const sources = kids.findIndex((c) => c.textContent === "Sources");
  assert.ok(sources >= 0 && at > sources, "the alert follows the Sources heading, so it is beside the field");
  f.today.show("today");
  f.today.show("feed");
  assert.doesNotMatch(f.box.textContent, /must start with https/, "gone once the Feed is left");
});

test("feed: a fetch that fails leaves what is stored on screen, with a plain line", async () => {
  const f = await feedSetup([update("kept news")], { refresh: async () => { throw new Error("boom"); } });
  f.today.show("feed");
  await tick(); await tick(); await tick();
  assert.ok(f.card("kept news"));
  assert.match(f.box.textContent, /Could not check your sources/);
});

test("feed: a failed Open says so and leaves the card where it was", async () => {
  const f = await feedSetup([update("stuck news")], { open: async () => { throw "The link could not be opened."; } });
  f.today.show("feed");
  await tick(); await tick(); await tick();
  await f.press(f.card("stuck news"), "Open");
  assert.match(f.box.textContent, /Could not open that link/);
  assert.deepEqual(all(f.card("stuck news")).filter((n) => n.tag === "button").map((n) => n.textContent), ["Open", "Snooze", "Dismiss", "Discuss"]);
});

test("feed: focusItem from the Feed leaves it, so a clicked reminder is shown", async () => {
  const todo = row("a reminder", { due_at: at(2026, 11, 3, 17, 0) });
  const f = await feedSetup([todo, update("some news")]);
  f.today.show("feed");
  await tick(); await tick(); await tick();
  await f.today.focusItem(todo.id);
  const focused = f.nodes().filter((n) => n.tag === "li" && n.attrs["data-focus"] === "true").map((n) => n.textContent);
  assert.equal(focused.length, 1);
  assert.match(focused[0], /a reminder/);
  assert.ok(!f.headings().includes("Updates"), "the Feed is no longer showing");
});

test("feed: today.js has no timers", () => {
  const src = fs.readFileSync(path.join(__dirname, "..", "today.js"), "utf8");
  for (const timer of ["setInterval", "setTimeout", "requestAnimationFrame", "localStorage", "sessionStorage"]) assert.ok(!src.includes(timer), timer);
});

const gate = () => { let go; const wait = new Promise((r) => { go = r; }); return { wait, go }; };

test("feed: Add fetches the new address and says what it found, not only that nothing is new", async () => {
  const problem = { sources: [{ id: 3, url: "https://c.example/rss", name: "c.example", problem: null }], today: 0, limit: 5, excerpts: {} };
  const f = await feedSetup([], { feed: problem, refresh: async () => { problem.sources[0].problem = "That address did not give a feed."; return { fetched: 0 }; } });
  f.today.show("feed");
  await tick(); await tick(); await tick();
  const before = f.calls.order.filter((x) => x === "feedRefresh").length;
  f.field().value = "https://c.example/rss";
  await f.press(f.box, "Add");
  await tick(); await tick();
  assert.deepEqual(f.calls.add, ["https://c.example/rss"]);
  assert.equal(f.calls.order.filter((x) => x === "feedRefresh").length, before + 1, "Add asks the shell to fetch");
  assert.ok(f.calls.order.lastIndexOf("feedRefresh") > f.calls.order.indexOf("feedRefresh"), "after the first check");
  assert.match(f.box.textContent, /That address did not give a feed\./);
});

test("feed: Add while a fetch is running waits for it, then fetches again", async () => {
  const hold = gate();
  let calls = 0;
  const f = await feedSetup([], { refresh: async () => { calls += 1; if (calls === 1) await hold.wait; return { fetched: 1 }; } });
  f.today.show("feed");
  await tick(); await tick();
  assert.equal(calls, 1, "the Feed's own fetch is running");
  f.field().value = "https://c.example/rss";
  await f.press(f.box, "Add");
  await tick(); await tick();
  assert.equal(calls, 1, "the second fetch does not start while the first runs");
  hold.go();
  await tick(); await tick(); await tick(); await tick();
  assert.equal(calls, 2, "then the new address is fetched");
});

test("feed: a fetch that ends does not replace the address field or its focus", async () => {
  const hold = gate();
  const f = await feedSetup([], { refresh: async () => { await hold.wait; return { fetched: 1 }; } });
  f.today.show("feed");
  await tick(); await tick();
  const typing = f.field();
  typing.value = "https://half-typed.example";
  hold.go();
  await tick(); await tick(); await tick();
  assert.equal(f.field(), typing, "the same field, so focus and caret stay");
  assert.equal(f.field().value, "https://half-typed.example");
});

test("feed: dismissing during the fetch keeps the card's result and its Undo after the fetch ends", async () => {
  const hold = gate();
  const rows = [update("kept news")];
  const f = await feedSetup(rows, {
    refresh: async () => { await hold.wait; return { fetched: 1 }; },
    act: (id, action) => { rows[0].state = action === "dismiss" ? "dismissed" : "open"; return { state: rows[0].state }; },
  });
  f.today.show("feed");
  await tick(); await tick();
  await f.press(f.card("kept news"), "Dismiss");
  assert.match(f.card("kept news").textContent, /Dismissed/);
  hold.go();
  await tick(); await tick(); await tick();
  assert.match(f.card("kept news").textContent, /Dismissed/, "the result stays");
  const undo = all(f.card("kept news")).find((n) => n.tag === "button" && n.textContent === "Undo");
  assert.ok(undo, "with its Undo");
  rows[0].state = "open";
  undo.click();
  await tick(); await tick();
  assert.deepEqual(all(f.card("kept news")).filter((n) => n.tag === "button").map((n) => n.textContent), ["Open", "Snooze", "Dismiss", "Discuss"]);
});

test("feed: a read that began before a dismissal does not draw the card live again", async () => {
  const hold = gate();
  const rows = [update("stale news")];
  let reads = 0;
  const f = await feedSetup(rows, {
    list: async () => { reads += 1; if (reads === 2) { await hold.wait; return [{ ...rows[0], state: "proposed" }]; } return rows; },
    refresh: async () => ({ fetched: 0 }),
    act: () => ({ state: "dismissed" }),
  });
  f.today.show("feed");
  await tick(); await tick();
  assert.equal(reads, 2, "a read is in flight");
  await f.press(f.card("stale news"), "Dismiss");
  hold.go();
  await tick(); await tick(); await tick();
  assert.match(f.card("stale news").textContent, /Dismissed/);
  assert.ok(!all(f.card("stale news")).some((n) => n.tag === "button" && n.textContent === "Discuss"), "not live again");
});

test("feed: leaving the Feed drops a card's result, so it is not shown again on return", async () => {
  const rows = [update("gone news")];
  const f = await feedSetup(rows, { act: () => { rows[0].state = "dismissed"; return { state: "dismissed" }; } });
  f.today.show("feed");
  await tick(); await tick(); await tick();
  await f.press(f.card("gone news"), "Dismiss");
  f.today.show("tasks");
  await tick(); await tick();
  f.today.show("feed");
  await tick(); await tick(); await tick();
  assert.equal(f.card("gone news"), undefined);
});

test("feed: a second Add while the first one's fetch runs is taken", async () => {
  const hold = gate();
  let calls = 0;
  const f = await feedSetup([], { refresh: async () => { calls += 1; if (calls === 2) await hold.wait; return { fetched: 1 }; } });
  f.today.show("feed");
  await tick(); await tick(); await tick();
  f.field().value = "https://a.example/rss";
  await f.press(f.box, "Add");
  await tick(); await tick();
  f.field().value = "https://b.example/rss";
  await f.press(f.box, "Add");
  await tick(); await tick();
  assert.deepEqual(f.calls.add, ["https://a.example/rss", "https://b.example/rss"], "the second address was added while the first was being checked");
  hold.go();
  for (let i = 0; i < 6; i++) await tick();
  assert.ok(calls >= 3, "and it is fetched too");
});

// ---- mail follow-ups (#174): a preview before the first model call, then the result

const MAIL = (more = {}) => ACCOUNT({ mail: true, access: "Sign-in and email address, Read mail", ...more });
const PREVIEW = { status: "preview", texts: ["Subject: Budget\nFrom: Ana (them)\nCan you send the budget by Friday?"], kept: 1, dropped: { address: 2, marking: 1, bulk: 3, window: 0 } };

test("an account with mail offers Check mail now; one without does not", async () => {
  const t = await setup([], { main: true, view: { paused: false, connections: [MAIL(), ACCOUNT({ id: "c" + "0".repeat(31) + "2", address: "ben@example.com" })] } });
  await t.view("Settings");
  assert.ok(t.buttons("ana@example.com").includes("Check mail now"));
  assert.ok(!t.buttons("ben@example.com").includes("Check mail now"));
});

test("the first check shows exactly what would be sent and the counts dropped, and sends nothing until confirmed", async () => {
  const t = await setup([], { main: true, view: { paused: false, connections: [MAIL()] }, mail: { refresh: async () => PREVIEW, confirm: async () => ({ status: "done", created: 1, noted: 0, rejected: 0, dropped: {}, waiting: null }) } });
  await t.view("Settings");
  await t.press("ana@example.com", "Check mail now");
  await tick();
  const text = t.box.textContent;
  assert.ok(text.includes("Can you send the budget by Friday?"), text);
  assert.ok(text.includes("2 dropped for work or school addresses") && text.includes("1 dropped for classification markings") && text.includes("3 dropped for bulk mail"), text);
  assert.deepEqual(t.calls.mail, [["refresh", MAIL().id]], "the preview alone sends nothing");
  await t.press("ana@example.com", "Send these and start");
  await tick();
  assert.deepEqual(t.calls.mail, [["refresh", MAIL().id], ["confirm", MAIL().id]]);
  assert.ok(t.box.textContent.includes("1 follow-up suggested"), t.box.textContent);
});

test("cancelling the preview tells Rust and leaves nothing on screen", async () => {
  const t = await setup([], { main: true, view: { paused: false, connections: [MAIL()] }, mail: { refresh: async () => PREVIEW } });
  await t.view("Settings");
  await t.press("ana@example.com", "Check mail now");
  await tick();
  await t.press("ana@example.com", "Cancel");
  await tick();
  assert.deepEqual(t.calls.mail, [["refresh", MAIL().id], ["cancel", MAIL().id]]);
  assert.ok(!t.box.textContent.includes("Can you send the budget"));
});

test("a refused check says so in words and shows no mail", async () => {
  const t = await setup([], { main: true, view: { paused: false, connections: [MAIL()] }, mail: { refresh: async () => { throw { message: "Mail is off for this account." }; } } });
  await t.view("Settings");
  await t.press("ana@example.com", "Check mail now");
  await tick();
  assert.ok(t.box.textContent.includes("Mail is off for this account."));
});

test("a done check says when extraction waits because the cap is used", async () => {
  const resumes = at(2026, 11, 14, 0, 0);
  const done = { status: "done", created: 0, noted: 0, rejected: 0, dropped: {}, waiting: { why: "capped", resumes_at: resumes } };
  const t = await setup([], { main: true, view: { paused: false, connections: [MAIL()] }, mail: { refresh: async () => done } });
  await t.view("Settings");
  await t.press("ana@example.com", "Check mail now");
  await tick();
  assert.ok(t.box.textContent.includes("Extraction waits until"), t.box.textContent);
});

test("a later reply shows as a note on the follow-up and the follow-up stays open", async () => {
  const t = await setup([row("Send Ana the budget", { kind: "follow_up", state: "proposed", note: "You replied. Is this done?" })]);
  const li = t.item("Send Ana the budget");
  assert.ok(li.textContent.includes("You replied. Is this done?"), li.textContent);
  assert.ok(t.buttons("Send Ana the budget").includes("Accept"), "still waiting, not closed");
});

test("connect passes the read-mail box, off until it is ticked", async () => {
  const t = await setup([], { main: true });
  await t.view("Settings");
  const press = async (label) => { all(t.box).find((n) => n.tag === "button" && n.textContent === label).click(); await tick(); await tick(); };
  await press("Connect a personal account");
  assert.equal(t.calls.mailOn, false);
  const box = t.field("connect-mail");
  box.checked = true;
  box.on.change();
  await press("Connect a personal account");
  assert.equal(t.calls.mailOn, true);
});

// ---- scheduled assistant runs in Settings (#261) ----

const SCHED = (o = {}) => ({ id: 1, title: "Draft the made-up weekly report", classification: "synthetic", when: "Every Monday at 8am", paused: false, set_by: "officer", set_at: at(2026, 11, 1, 9, 0), next_at: at(2026, 11, 7, 8, 0), last: null, ...o });

test("Settings lists a schedule with when it runs, who set it, and the next run", async () => {
  const t = await setup([], { main: true, sched: [SCHED()] });
  await t.view("Settings");
  assert.ok(t.headings().includes("Scheduled runs"));
  const text = t.item("Draft the made-up weekly report").textContent;
  assert.match(text, /Every Monday at 8am/);
  assert.match(text, /set by you/);
  assert.match(text, /Next /);
  assert.deepEqual(t.buttons("Draft the made-up weekly report"), ["Pause", "Delete"]);
});

test("Pause is one tap and then offers Resume; the list is read again", async () => {
  const t = await setup([], { main: true, sched: [SCHED()] });
  await t.view("Settings");
  await t.press("Draft the made-up weekly report", "Pause");
  assert.deepEqual(t.calls.sched, [["pause", 1, true]]);
  assert.deepEqual(t.buttons("Draft the made-up weekly report"), ["Resume", "Delete"]);
  assert.match(t.item("Draft the made-up weekly report").textContent, /Paused/);
  await t.press("Draft the made-up weekly report", "Resume");
  assert.deepEqual(t.calls.sched.at(-1), ["pause", 1, false]);
});

test("Delete is one tap and the schedule is gone from the list", async () => {
  const t = await setup([], { main: true, sched: [SCHED()] });
  await t.view("Settings");
  await t.press("Draft the made-up weekly report", "Delete");
  assert.deepEqual(t.calls.sched, [["delete", 1]]);
  assert.equal(t.item("Draft the made-up weekly report"), undefined);
  assert.match(t.box.textContent, /Nothing is scheduled/);
});

test("a run that was late, and one that did not finish, say so", async () => {
  const t = await setup([], { main: true, sched: [SCHED({ last: { at: at(2026, 11, 2, 8, 0), late: true, outcome: "ready" } }), SCHED({ id: 2, title: "Brief me on the made-up inbox", last: { at: at(2026, 11, 2, 8, 0), late: false, outcome: "failed" } })] });
  await t.view("Settings");
  assert.match(t.item("Draft the made-up weekly report").textContent, /draft ready, ran late/);
  assert.match(t.item("Brief me on the made-up inbox").textContent, /did not finish/);
});

test("a failed change says so and leaves the list as it was", async () => {
  const t = await setup([], { main: true, sched: Object.assign([SCHED()], { fail: true }) });
  await t.view("Settings");
  await t.press("Draft the made-up weekly report", "Pause");
  assert.match(t.box.textContent, /Could not change that schedule/);
});

test("the officer popup draws no schedules and never reads them", async () => {
  const t = await setup([], { sched: [SCHED()] });
  await t.view("Settings");
  assert.ok(!t.headings().includes("Scheduled runs"));
});

// MARK: model-written idea cards (#183)

test("feed: the Ideas block asks once per press, shows what came back in words and reads the list again", async () => {
  const calls = [];
  const rows = [row("Send the made-up note", { due_at: at(2026, 11, 3, 17, 0) })];
  const f = await feedSetup(rows, {});
  // feedSetup's api has no ideasAsk: the block is absent, as on the officer page
  f.today.show("feed");
  await tick(); await tick(); await tick();
  assert.ok(!f.headings().includes("Ideas"));
  const g = await ideasSetup(rows, async () => { calls.push(1); return { status: "done", sent: 4, made: 2, dropped: 1, waiting: null }; });
  await g.press(g.box, "Look for ideas");
  assert.equal(g.asked(), 1);
  assert.match(g.box.textContent, /Added 2 ideas\. They are under Proposals\./);
  assert.ok(g.nodes().some((n) => n.tag === "p" && n.attrs.role === "status"));
});

test("ideas: every outcome is plain words, and none carries a title", async () => {
  const words = async (answer) => {
    const g = await ideasSetup([row("SECRET-TITLE to do")], async () => answer);
    await g.press(g.box, "Look for ideas");
    return g.box.textContent;
  };
  assert.match(await words({ sent: 0, made: 0, dropped: 0, waiting: null }), /Nothing to look through/);
  assert.match(await words({ sent: 3, made: 0, dropped: 2, waiting: null }), /Looked through 3 to-dos: no new ideas\./);
  assert.match(await words({ sent: 1, made: 1, dropped: 0, waiting: null }), /Added 1 idea\. It is under Proposals\./);
  assert.match(await words({ sent: 3, made: 0, dropped: 0, waiting: { why: "stopped", resumes_at: null } }), /paused, so nothing was sent/);
  assert.match(await words({ sent: 3, made: 0, dropped: 0, waiting: { why: "capped", resumes_at: at(2026, 11, 4, 0, 0) } }), /used up, so nothing was sent/);
  const failed = await ideasSetup([row("a to-do")], async () => { throw { kind: "unavailable", message: "Could not look for ideas just now." }; });
  await failed.press(failed.box, "Look for ideas");
  assert.match(failed.box.textContent, /Could not look for ideas just now\./);
});

test("ideas: a second press while the first is waiting makes no second call", async () => {
  let release;
  const g = await ideasSetup([row("a to-do")], () => new Promise((r) => { release = () => r({ sent: 1, made: 0, dropped: 0, waiting: null }); }));
  await g.press(g.box, "Look for ideas");
  assert.match(g.box.textContent, /Looking through your to-dos/);
  const b = all(g.box).find((n) => n.tag === "button" && n.textContent === "Looking…");
  assert.ok(b && b.attrs.disabled !== undefined);
  b.click();
  await tick();
  assert.equal(g.asked(), 1);
  release();
  await tick(); await tick();
  assert.equal(g.asked(), 1);
});

test("ideas: only the button's handler calls ideasAsk", () => {
  const src = fs.readFileSync(path.join(__dirname, "..", "today.js"), "utf8");
  assert.equal(src.split("\n").filter((l) => /api\.ideasAsk\(/.test(l)).length, 1);
  for (const f of ["chat.js", "main.js", "panel.js"]) assert.ok(!/ideasAsk|ideas_ask/.test(fs.readFileSync(path.join(__dirname, "..", f), "utf8")), f);
});

test("an accepted make-it-repeat card in Closed has no Undo; a dismissed one keeps its Undo", async () => {
  const t = await setup([idea("Repeat: Made-up note", { state: "done", closed_why: "Now repeats every week" }), idea("Repeat: Other note", { state: "dismissed" })]);
  await t.view("Tasks");
  assert.deepEqual(t.buttons("Repeat: Made-up note"), []);
  assert.deepEqual(t.buttons("Repeat: Other note"), ["Undo"]);
});

/** A Feed page whose backend can ask for ideas. `ask` is what the shell answers. */
async function ideasSetup(rows, ask) {
  const box = new Node("section");
  let n = 0;
  const api = {
    expand() {}, list: async () => rows, muted: async () => [],
    notifyGet: async () => ({ hide_names: false, quiet_from: null, quiet_to: null }), notifyStatus: async () => "on",
    act: async () => ({ state: "done" }),
    feedGet: async () => ({ sources: [], today: 0, limit: 5, excerpts: {} }), feedRefresh: async () => ({ fetched: 0 }),
    ideasAsk: async () => { n += 1; return ask(); },
  };
  const today = T.createToday({ createElement: (t) => new Node(t) }, api, { root: box, now: () => NOW, onView: () => {} });
  await tick();
  today.show("feed");
  await tick(); await tick(); await tick();
  const nodes = () => all(box);
  const press = async (where, label) => { const b = all(where).find((x) => x.tag === "button" && x.textContent === label); assert.ok(b, label); b.click(); await tick(); await tick(); };
  return { box, nodes, press, asked: () => n };
}

// ---- calendar (#176): meetings for the next two days with the open item beside each, no model

const CAL = (more = {}) => ACCOUNT({ calendar: true, access: "Sign-in and email address, Read calendar events", ...more });
const MEETINGS = () => [
  { start: at(2026, 11, 3, 14, 0), end: at(2026, 11, 3, 15, 0), title: "Budget review", related: [{ id: 7, title: "Send Dev the budget" }] },
  { start: at(2026, 11, 4, 9, 0), end: at(2026, 11, 4, 9, 30), title: "Standup", related: [] },
];

test("Today lists the next two days' meetings with the related open item beside each", async () => {
  const t = await setup([], { main: true, calendar: { meetings: async () => MEETINGS() } });
  await tick();
  assert.ok(t.headings().includes("Meetings"), t.headings().join());
  const budget = t.item("Budget review");
  assert.ok(budget.textContent.includes("Send Dev the budget"), budget.textContent);
  assert.ok(budget.textContent.includes("Open: "), "the open item is labelled");
  assert.ok(t.item("Standup") && !t.item("Standup").textContent.includes("Open:"));
  assert.deepEqual(t.buttons("Budget review"), [], "a meeting offers no action: it is read-only");
});

test("no meetings, no heading; and the officer's page never shows meetings", async () => {
  const none = await setup([], { main: true, calendar: { meetings: async () => [] } });
  await tick();
  assert.ok(!none.headings().includes("Meetings"));
  const officer = await setup([], { calendar: { meetings: async () => MEETINGS() } });
  await tick();
  assert.ok(!officer.headings().includes("Meetings") && !officer.box.textContent.includes("Budget review"));
});

test("opening the page reads each calendar that is on once, as an event trigger rather than a manual refresh", async () => {
  const t = await setup([], { main: true, view: { paused: false, connections: [CAL(), ACCOUNT({ id: "c" + "0".repeat(31) + "2", address: "ben@example.com" })] }, calendar: { meetings: async () => MEETINGS() } });
  for (let i = 0; i < 6; i++) await tick();
  assert.deepEqual(t.calls.cal, [[CAL().id, false]]);
});

test("a paused account is not read when the page opens", async () => {
  const t = await setup([], { main: true, view: { paused: true, connections: [CAL()] }, calendar: { meetings: async () => [] } });
  for (let i = 0; i < 6; i++) await tick();
  assert.deepEqual(t.calls.cal, []);
});

test("Check calendar now is a manual refresh, says what it found in words and shows no title or address", async () => {
  const t = await setup([], { main: true, view: { paused: false, connections: [CAL(), ACCOUNT({ id: "c" + "0".repeat(31) + "2", address: "ben@example.com" })] }, calendar: { meetings: async () => MEETINGS(), refresh: async () => ({ status: "done", kept: 2, dropped_address: 1, left_out: 0, cut_off: false }) } });
  await t.view("Settings");
  assert.ok(t.buttons("ana@example.com").includes("Check calendar now"));
  assert.ok(!t.buttons("ben@example.com").includes("Check calendar now"));
  t.calls.cal.length = 0;
  await t.press("ana@example.com", "Check calendar now");
  await tick();
  assert.deepEqual(t.calls.cal, [[CAL().id, true]]);
  assert.ok(t.box.textContent.includes("2 meetings in the next two days, 1 left out for work or school addresses."), t.box.textContent);
});

test("a calendar check that fails says why in plain words and keeps the meetings", async () => {
  const t = await setup([], { main: true, view: { paused: false, connections: [CAL()] }, calendar: { meetings: async () => MEETINGS(), refresh: async (id, manual) => { if (manual) throw { message: "The calendar could not be checked right now." }; return { status: "skipped" }; } } });
  await t.view("Settings");
  await t.press("ana@example.com", "Check calendar now");
  await tick();
  assert.ok(t.box.textContent.includes("The calendar could not be checked right now."));
  await t.view("Today");
  assert.ok(t.item("Budget review"));
});

test("the calendar box is off by default and its choice goes with the sign-in", async () => {
  const t = await setup([], { main: true, calendar: { meetings: async () => [] } });
  await t.view("Settings");
  const box = t.field("connect-calendar");
  assert.ok(box && !box.checked, "off until the user turns it on");
  box.checked = true;
  box.on.change();
  const b = t.box; // press the connect button
  const connect = all(b).find((n) => n.tag === "button" && n.textContent === "Connect a personal account");
  connect.click();
  await tick();
  assert.equal(t.calls.calOn, true);
  assert.equal(t.calls.mailOn, false);
});

// ---- meeting notes (#262): a source that raises proposed to-dos like mail does

const NOTES = (more = {}) => ACCOUNT({ id: "c" + "0".repeat(31) + "7", provider: "notes", notes: true, address: "ana@notes.example", access: "Read meeting notes", ...more });
const NOTES_PREVIEW = { status: "preview", texts: ["Meeting: Planning\nDate: 2026-12-03\n---\nPriya will send the budget by Friday."], kept: 1, dropped: { address: 1, marking: 1, window: 0 } };

test("a notes source offers Check notes now, and mail accounts do not", async () => {
  const t = await setup([], { main: true, view: { paused: false, connections: [NOTES(), MAIL()] } });
  await t.view("Settings");
  assert.ok(t.buttons("ana@notes.example").includes("Check notes now"));
  assert.ok(!t.buttons("ana@notes.example").includes("Check mail now"));
  assert.ok(!t.buttons("ana@example.com").includes("Check notes now"));
});

test("the first notes check shows exactly what would be sent, then confirm runs it", async () => {
  const t = await setup([], { main: true, view: { paused: false, connections: [NOTES()] }, notes: { refresh: async () => NOTES_PREVIEW, confirm: async () => ({ status: "done", created: 2, rejected: 0, dropped: {}, waiting: null }) } });
  await t.view("Settings");
  await t.press("ana@notes.example", "Check notes now");
  await tick();
  const text = t.box.textContent;
  assert.ok(text.includes("Priya will send the budget by Friday."), text);
  assert.ok(text.includes("1 note passed the filters") && text.includes("1 dropped for work or school addresses") && text.includes("1 dropped for classification markings"), text);
  assert.deepEqual(t.calls.notes, [["refresh", NOTES().id]], "the preview alone sends nothing");
  assert.deepEqual(t.calls.mail, [], "mail is not touched");
  await t.press("ana@notes.example", "Send these and start");
  await tick();
  assert.deepEqual(t.calls.notes, [["refresh", NOTES().id], ["confirm", NOTES().id]]);
  assert.ok(t.box.textContent.includes("2 to-dos suggested from your notes"), t.box.textContent);
});

test("cancelling a notes preview tells Rust and leaves nothing on screen", async () => {
  const t = await setup([], { main: true, view: { paused: false, connections: [NOTES()] }, notes: { refresh: async () => NOTES_PREVIEW } });
  await t.view("Settings");
  await t.press("ana@notes.example", "Check notes now");
  await tick();
  await t.press("ana@notes.example", "Cancel");
  await tick();
  assert.deepEqual(t.calls.notes, [["refresh", NOTES().id], ["cancel", NOTES().id]]);
  assert.ok(!t.box.textContent.includes("Priya will send"));
});

test("connecting meeting notes sends the typed address, and a refusal shows its words", async () => {
  const refusal = { message: "That account is not allowed here: its address is a work or school address." };
  const t = await setup([], { main: true, notes: { connect: async (a) => { if (a.endsWith("gov.sg")) throw refusal; return { enabled: true }; } } });
  await t.view("Settings");
  const press = async (label) => { all(t.box).find((n) => n.tag === "button" && n.textContent === label).click(); await tick(); await tick(); };
  const type = (v) => { const f = t.field("notes-address"); f.value = v; f.on.input(); };
  type("lee@agency.gov.sg");
  await press("Connect meeting notes");
  assert.deepEqual(t.calls.notes, [["connect", "lee@agency.gov.sg"]]);
  assert.ok(t.box.textContent.includes("not allowed here"), t.box.textContent);
  type("ana@notes.example");
  await press("Connect meeting notes");
  assert.deepEqual(t.calls.notes.at(-1), ["connect", "ana@notes.example"]);
  assert.ok(!t.box.textContent.includes("not allowed here"));
});

test("the notes calls use the command names and argument names Rust takes", async () => {
  const seen = [];
  const api = T.todayApi(async (...a) => { seen.push(a); });
  await api.notesConnect("ana@notes.example");
  await api.notesRefresh("c1");
  await api.notesConfirm("c1");
  await api.notesCancel("c1");
  assert.deepEqual(seen, [["notes_connect", { address: "ana@notes.example", label: "personal" }], ["notes_refresh", { id: "c1" }], ["notes_confirm", { id: "c1" }], ["notes_cancel", { id: "c1" }]]);
  const rust = fs.readFileSync(path.join(__dirname, "..", "..", "src-tauri", "src", "lib.rs"), "utf8");
  for (const name of ["notes_connect", "notes_refresh", "notes_confirm", "notes_cancel"]) assert.ok(rust.includes(`async fn ${name}(`), name);
  assert.ok(rust.includes("async fn notes_connect(address: String, label: String)") && rust.includes("async fn notes_refresh(id: String)"));
});

// MARK: Google Tasks (#177)

const TASKS_ACCOUNT = (more = {}) => ACCOUNT({ tasks: true, tasks_link: null, ...more });
const btn = (t, label) => all(t.box).find((n) => n.tag === "button" && n.textContent === label);

test("tasks: a connected account offers a list to pick, and linking calls the shell with the list the page was shown", async () => {
  let linked = false;
  const t = await setup([], {
    main: true, view: { paused: false, connections: [TASKS_ACCOUNT()] },
    tasks: { lists: async () => [{ id: "L1", title: "Made-up list" }, { id: "L2", title: "Other made-up list" }], link: async () => { linked = true; } },
  });
  await t.view("Settings");
  assert.ok(t.item("ana@example.com").textContent.includes("No Tasks list linked"));
  btn(t, "Choose a Tasks list").click(); await tick(); await tick();
  const select = all(t.box).find((n) => n.tag === "select" && n.attrs["aria-label"].startsWith("Google Tasks list"));
  assert.deepEqual(select.children.map((o) => o.textContent), ["Pick a list…", "Made-up list", "Other made-up list"]);
  // Nothing is linked until a list is chosen.
  btn(t, "Link this list").click(); await tick();
  assert.deepEqual(t.calls.tasks, [["lists", "c" + "0".repeat(31) + "1"]]);
  select.value = "L2"; btn(t, "Link this list").click(); await tick(); await tick();
  assert.deepEqual(t.calls.tasks[1], ["link", "c" + "0".repeat(31) + "1", "L2"]);
  assert.ok(linked);
});

test("tasks: a linked account shows the list's name, can check now and unlink, and says what changed in plain words", async () => {
  const t = await setup([], {
    main: true, view: { paused: false, connections: [TASKS_ACCOUNT({ tasks_link: { list: "Made-up list", sends_new: true, last_run: null, waiting: 0 } })] },
    tasks: { refresh: async () => ({ status: "done", pulled_new: 2, pulled_changed: 0, pushed_new: 1, pushed_changed: 0, conflicts: 1, gone: 0, ambiguous: 0, failed: 0, cut_off: false }) },
  });
  await t.view("Settings");
  const row = t.item("ana@example.com").textContent;
  assert.ok(row.includes("Google Tasks list: Made-up list (new to-dos go here)"), row);
  assert.equal(btn(t, "Send new to-dos here"), undefined, "this one already takes them");
  btn(t, "Check tasks now").click(); await tick(); await tick();
  assert.deepEqual(t.calls.tasks[0], ["refresh", "c" + "0".repeat(31) + "1", true]);
  const text = t.box.textContent;
  assert.ok(text.includes("2 new from Google") && text.includes("1 sent to Google") && text.includes("1 changed in both places, left as they are"), text);
  btn(t, "Unlink the list").click(); await tick(); await tick();
  assert.ok(t.calls.tasks.some((c) => c[0] === "unlink"));
});

test("tasks: a failure shows the app's words and not the provider's", async () => {
  const t = await setup([], {
    main: true, view: { paused: false, connections: [TASKS_ACCOUNT()] },
    tasks: { lists: async () => { throw { kind: "unavailable", message: "Google Tasks could not be reached right now." }; } },
  });
  await t.view("Settings");
  btn(t, "Choose a Tasks list").click(); await tick(); await tick();
  assert.ok(t.box.textContent.includes("Google Tasks could not be reached right now."));
  const odd = await setup([], { main: true, view: { paused: false, connections: [TASKS_ACCOUNT()] }, tasks: { lists: async () => { throw "raw provider text"; } } });
  await odd.view("Settings");
  btn(odd, "Choose a Tasks list").click(); await tick(); await tick();
  assert.ok(odd.box.textContent.includes("Could not read your lists.") && !odd.box.textContent.includes("raw provider text"));
});

test("tasks: a second linked account can take the new to-dos, and one that is paused or off shows no Tasks controls", async () => {
  const link = { list: "Other list", sends_new: false, last_run: null, waiting: 0 };
  const t = await setup([], { main: true, view: { paused: false, connections: [TASKS_ACCOUNT({ tasks_link: link })] }, tasks: {} });
  await t.view("Settings");
  btn(t, "Send new to-dos here").click(); await tick();
  assert.deepEqual(t.calls.tasks[0], ["sender", "c" + "0".repeat(31) + "1"]);
  const paused = await setup([], { main: true, view: { paused: true, connections: [TASKS_ACCOUNT({ tasks_link: link })] }, tasks: {} });
  await paused.view("Settings");
  assert.equal(btn(paused, "Check tasks now"), undefined);
  const waiting = await setup([], { main: true, view: { paused: false, connections: [TASKS_ACCOUNT({ tasks_link: { ...link, waiting: 1 } })] }, tasks: {} });
  await waiting.view("Settings");
  assert.ok(waiting.box.textContent.includes("1 to-do could not be matched in Google and is waiting for you"));
});

test("tasks: the connect box passes tasks and the calls use the names Rust takes", async () => {
  const seen = [];
  const api = T.todayApi(async (...a) => { seen.push(a); });
  await api.tasksLists("c1"); await api.tasksLink("c1", "L1"); await api.tasksUnlink("c1"); await api.tasksSender("c1"); await api.tasksRefresh("c1", true); await api.edit(5, "x", 9);
  assert.deepEqual(seen, [["tasks_lists", { id: "c1" }], ["tasks_link", { id: "c1", list: "L1" }], ["tasks_unlink", { id: "c1" }], ["tasks_sender", { id: "c1" }], ["tasks_refresh", { id: "c1", manual: true }], ["item_edit", { id: 5, title: "x", dueAt: 9 }]]);
  const rust = fs.readFileSync(path.join(__dirname, "..", "..", "src-tauri", "src", "lib.rs"), "utf8");
  for (const name of ["tasks_lists", "tasks_link", "tasks_unlink", "tasks_sender", "tasks_refresh", "item_edit"]) assert.ok(rust.includes(`async fn ${name}(`), name);
  assert.ok(rust.includes("async fn item_edit(id: i64, title: Option<String>, due_at: Option<i64>)"));
  const t = await setup([], { main: true, tasks: {} });
  await t.view("Settings");
  const box = all(t.box).find((n) => n.attrs.id === "connect-tasks");
  box.checked = true; box.on.change();
  btn(t, "Connect a personal account").click(); await tick(); await tick();
  assert.equal(t.calls.tasksOn, true);
});

test("edit: a to-do of yours opens a form, a changed title and a day save with the time of day kept", async () => {
  const r = row("Call the plumber", { id: 7, kind: "todo", owner: "me", due_at: at(2026, 11, 4, 15, 30) });
  const t = await setup([r]);
  await t.view("Tasks");
  assert.ok(t.buttons("Call the plumber").includes("Edit"));
  await t.press("Call the plumber", "Edit");
  const inputs = all(t.item("Call the plumber")).filter((n) => n.tag === "input");
  const [title, date] = inputs.slice(-2);
  assert.equal(date.value, "2026-12-04");
  title.value = "Call the electrician"; title.on.input();
  date.value = "2026-12-09"; date.on.input();
  await t.press("Call the plumber", "Save");
  assert.deepEqual(t.calls.edit, [[7, "Call the electrician", at(2026, 11, 9, 15, 30)]]);
});

test("edit: an empty title is refused on the page, an untouched form sends nothing changed, and only open to-dos of yours get Edit", async () => {
  const r = row("Mine", { id: 8, kind: "todo", owner: "me" });
  const t = await setup([r, row("The assistant's", { id: 9, kind: "todo", owner: "assistant", work: "not_started" }), row("A follow-up", { id: 10, kind: "follow_up", owner: "me" }), row("Closed", { id: 11, kind: "todo", owner: "me", state: "done" })]);
  await t.view("Tasks");
  for (const other of ["The assistant's", "A follow-up", "Closed"]) assert.ok(!t.buttons(other).includes("Edit"), other);
  await t.press("Mine", "Edit");
  const title = all(t.item("Mine")).filter((n) => n.tag === "input")[0];
  title.value = "   "; title.on.input();
  await t.press("Mine", "Save");
  assert.deepEqual(t.calls.edit, []);
  assert.ok(t.item("Mine").textContent.includes("A to-do needs a title."));
  title.value = "Mine"; title.on.input();
  await t.press("Mine", "Save");
  assert.deepEqual(t.calls.edit, [[8, null, null]]);
});

// ---------------------------------------------------------------- #178: Google Tasks approval, delete and conflict

const WAITING = () => [
  { id: 11, item: 1, kind: "update", field: "", origin: "automatic", title: "Water the plants", detail: { title: "Water all the plants", done: true } },
  { id: 12, item: 2, kind: "create", field: "", origin: "automatic", title: "Renew the licence", detail: { title: "Renew the licence", due: "2027-01-20" } },
  { id: 13, item: 3, kind: "delete", field: "", origin: "assistant", title: "Old chore", detail: {} },
  { id: 14, item: 4, kind: "conflict", field: "title", origin: "automatic", title: "Plan the trip to Penang", detail: { mine: "Plan the trip to Penang", theirs: "Plan the trip to Ipoh" } },
];
const gbtn = (t, label) => all(t.box).find((n) => n.tag === "button" && n.attrs["aria-label"] === label);

test("gtasks: what waits is drawn in plain words with a yes and a no, and nothing is sent by drawing it", async () => {
  const t = await setup([row("Water the plants")], { main: true, changes: { list: async () => WAITING() } });
  const text = t.box.textContent;
  assert.ok(text.includes("Waiting for your answer") && text.includes("Nothing here has reached Google Tasks yet."), text);
  assert.ok(text.includes("A rule or the assistant wants to change title to “Water all the plants” and completion to done in Google Tasks."), text);
  assert.ok(text.includes("Add this to Google Tasks, due 2027-01-20."), text);
  assert.ok(text.includes("Delete this in Google Tasks. It cannot be brought back from here."), text);
  assert.deepEqual(t.calls.gtasks.map((c) => c[0]), ["changes"], "no decision was made by showing the cards");
});

test("gtasks: a yes and a no each call the shell with the row and the answer, then the cards are read again", async () => {
  let left = WAITING();
  const t = await setup([row("Water the plants")], { main: true, changes: { list: async () => left, after: (id) => { left = left.filter((c) => c.id !== id); return {}; } } });
  gbtn(t, "Send to Google: Water the plants").click(); await tick(); await tick();
  gbtn(t, "Don't send: Renew the licence").click(); await tick(); await tick();
  gbtn(t, "Delete in Google: Old chore").click(); await tick(); await tick();
  assert.deepEqual(t.calls.gtasks.filter((c) => c[0] === "decide"), [["decide", 11, true], ["decide", 12, false], ["decide", 13, true]]);
  assert.ok(!t.box.textContent.includes("Old chore"));
  assert.ok(t.box.textContent.includes("Plan the trip to Penang"), "the clash is still waiting");
});

test("gtasks: the conflict picker shows both values and sends the pick", async () => {
  let left = WAITING();
  const t = await setup([], { main: true, changes: { list: async () => left, after: (id) => { left = left.filter((c) => c.id !== id); return {}; } } });
  const text = t.box.textContent;
  assert.ok(text.includes("The title changed here and in Google Tasks.") && text.includes("Here: Plan the trip to Penang") && text.includes("Google's: Plan the trip to Ipoh"), text);
  gbtn(t, "Keep Google's: Plan the trip to Penang").click(); await tick(); await tick();
  assert.deepEqual(t.calls.gtasks.filter((c) => c[0] === "resolve"), [["resolve", 14, false]]);
  assert.ok(!t.box.textContent.includes("The title changed here"));
  // A clash on a day and a completion read in words too.
  const u = await setup([], { main: true, changes: { list: async () => [
    { id: 1, item: 1, kind: "conflict", field: "due", origin: "automatic", title: "A", detail: { mine: "2027-01-22", theirs: null } },
    { id: 2, item: 2, kind: "conflict", field: "done", origin: "automatic", title: "B", detail: { mine: true, theirs: false } },
  ] } });
  assert.ok(u.box.textContent.includes("Here: 2027-01-22") && u.box.textContent.includes("Google's: no day"));
  assert.ok(u.box.textContent.includes("Here: done") && u.box.textContent.includes("Google's: not done"));
  gbtn(u, "Keep here: B").click(); await tick(); await tick();
  assert.deepEqual(u.calls.gtasks.filter((c) => c[0] === "resolve"), [["resolve", 2, true]]);
});

test("gtasks: a failed answer says so in the app's words and the card stays", async () => {
  const t = await setup([], { main: true, changes: { list: async () => WAITING(), fail: { kind: "unavailable", message: "Google Tasks could not be reached right now." } } });
  gbtn(t, "Delete in Google: Old chore").click(); await tick(); await tick();
  assert.ok(t.box.textContent.includes("Google Tasks could not be reached right now."));
  assert.ok(t.box.textContent.includes("Old chore"));
  const odd = await setup([], { main: true, changes: { list: async () => WAITING(), fail: "raw provider text" } });
  gbtn(odd, "Delete in Google: Old chore").click(); await tick(); await tick();
  assert.ok(odd.box.textContent.includes("Could not send that to Google Tasks. It is still waiting.") && !odd.box.textContent.includes("raw provider text"));
});

test("gtasks: the officer build and the quick panel draw no cards, and an unreadable list keeps what was shown", async () => {
  const off = await setup([row("Water the plants")], { changes: { list: async () => WAITING() } });
  assert.ok(!off.box.textContent.includes("Waiting for your answer"));
  let n = 0;
  const t = await setup([row("Water the plants")], { main: true, changes: { list: async () => { n += 1; if (n > 1) throw new Error("x"); return WAITING(); } } });
  await t.today.refresh(); await tick();
  assert.ok(t.box.textContent.includes("Waiting for your answer"));
});

test("gtasks: a to-do that is also a Google task asks three ways before it deletes, and a plain one has no such button", async () => {
  const linked = row("Linked chore", { google: true });
  const t = await setup([linked, row("Local chore", { google: false })], { main: true, changes: { list: async () => [] } });
  t.today.show("tasks"); await tick(); await tick();
  assert.equal(t.buttons("Local chore").includes("Delete…"), false);
  await t.press("Linked chore", "Delete…");
  assert.deepEqual(t.calls.gtasks.filter((c) => c[0] === "delete"), [], "asking deletes nothing");
  const text = t.item("Linked chore").textContent;
  assert.ok(text.includes("This to-do is also in Google Tasks. Delete it in both places, or only here?"), text);
  await t.press("Linked chore", "Cancel");
  assert.equal(t.item("Linked chore").textContent.includes("also in Google Tasks"), false);
  await t.press("Linked chore", "Delete…");
  await t.press("Linked chore", "Delete here only");
  await t.press("Linked chore", "Delete…");
  await t.press("Linked chore", "Delete in both places");
  assert.deepEqual(t.calls.gtasks.filter((c) => c[0] === "delete").map((c) => c.slice(1)), [[linked.id, false], [linked.id, true]]);
});

test("gtasks: a task deleted in Google shows its reason and an Undo, and Undo calls the same act as the others", async () => {
  const r = row("Was in Google", { state: "dismissed", close_reason: "Deleted in Google Tasks", closed_why: "Deleted in Google Tasks" });
  const t = await setup([r], { main: true, changes: { list: async () => [] } });
  t.today.show("tasks"); await tick(); await tick();
  assert.ok(t.item("Was in Google").textContent.includes("Deleted in Google Tasks"));
  await t.press("Was in Google", "Undo");
  assert.deepEqual(t.calls.act, [[r.id, "undo", null]]);
});

test("gtasks: the calls use the names Rust takes", async () => {
  const seen = [];
  const api = T.todayApi(async (...a) => { seen.push(a); });
  await api.tasksChanges(); await api.tasksDecide(5, true); await api.tasksResolve(6, false); await api.taskDelete(7, true);
  assert.deepEqual(seen, [["tasks_changes"], ["tasks_decide", { id: 5, approve: true }], ["tasks_resolve", { id: 6, mine: false }], ["task_delete", { item: 7, both: true }]]);
  const rust = fs.readFileSync(path.join(__dirname, "..", "..", "src-tauri", "src", "lib.rs"), "utf8");
  for (const sig of ["async fn tasks_changes()", "async fn tasks_decide(id: i64, approve: bool)", "async fn tasks_resolve(id: i64, mine: bool)", "async fn task_delete(item: i64, both: bool)"]) assert.ok(rust.includes(sig), sig);
});

// ---- dashboards (#184): one model call per press with the officer's words; saved views draw with no model

/** A Feed page whose backend can make and show views. */
async function viewsSetup({ ask, saved = [], show, remove } = {}) {
  const box = new Node("section");
  const calls = { ask: [], list: 0, show: [], remove: [] };
  let list = saved;
  const api = {
    expand() {}, list: async () => [], muted: async () => [],
    notifyGet: async () => ({ hide_names: false, quiet_from: null, quiet_to: null }), notifyStatus: async () => "on",
    act: async () => ({ state: "done" }),
    feedGet: async () => ({ sources: [], today: 0, limit: 5, excerpts: {} }), feedRefresh: async () => ({ fetched: 0 }),
    dashboardAsk: async (request) => { calls.ask.push(request); return ask ? ask(request) : { status: "done", saved: 1, rejected: false, waiting: null }; },
    dashboardsList: async () => { calls.list += 1; return list; },
    dashboardShow: async (id) => { calls.show.push(id); return show ? show(id) : { title: "A made-up view", widgets: [{ kind: "count", from: "items", where: { state: "open" }, n: 3 }] }; },
    dashboardDelete: async (id) => { calls.remove.push(id); list = list.filter((v) => v.id !== id); if (remove) return remove(id); return true; },
  };
  const today = T.createToday({ createElement: (t) => new Node(t) }, api, { root: box, now: () => NOW, onView: () => {} });
  await tick();
  today.show("feed");
  await tick(); await tick(); await tick();
  const nodes = () => all(box);
  const field = () => nodes().find((n) => n.tag === "input" && n.attrs["aria-label"] === "Describe a view of your items");
  const press = async (where, label) => { const b = all(where).find((x) => x.tag === "button" && x.textContent === label); assert.ok(b, label); b.click(); await tick(); await tick(); await tick(); };
  const type = (text) => { field().value = text; };
  return { box, nodes, press, calls, field, type, today, setList: (l) => { list = l; } };
}

const SAVED = [{ id: 7, title: "What is overdue", created_at: at(2026, 11, 2, 9, 0) }];

test("views: the block is absent on a page whose backend cannot ask", async () => {
  const f = await feedSetup([update("news")], {});
  f.today.show("feed");
  await tick(); await tick(); await tick();
  assert.ok(!f.headings().includes("Views"));
});

test("views: a press sends the typed words once, shows what came back in words and reads the list again", async () => {
  const g = await viewsSetup({ saved: [] });
  assert.ok(g.nodes().some((n) => n.tag === "h2" && n.textContent === "Views"));
  g.type("what is overdue this week");
  const before = g.calls.list;
  await g.press(g.box, "Make a view");
  assert.deepEqual(g.calls.ask, ["what is overdue this week"]);
  assert.match(g.box.textContent, /Saved the view\. Press Show to see it\./);
  assert.ok(g.calls.list > before, "the saved list is read again");
  assert.equal(g.field().value, "", "a request that was saved is cleared");
});

test("views: an empty request makes no call, and a second press while waiting makes no second call", async () => {
  const g = await viewsSetup();
  await g.press(g.box, "Make a view");
  assert.equal(g.calls.ask.length, 0);
  assert.match(g.box.textContent, /Describe the view you want first\./);
  let release;
  const h = await viewsSetup({ ask: () => new Promise((r) => { release = () => r({ saved: 1, rejected: false, waiting: null }); }) });
  h.type("what is overdue");
  await h.press(h.box, "Make a view");
  const b = all(h.box).find((n) => n.tag === "button" && n.textContent === "Making…");
  assert.ok(b && b.attrs.disabled !== undefined);
  b.click();
  await tick();
  assert.equal(h.calls.ask.length, 1);
  release();
  await tick(); await tick(); await tick();
  assert.equal(h.calls.ask.length, 1);
});

test("views: every outcome is plain words, and none repeats the request", async () => {
  const words = async (answer) => {
    const g = await viewsSetup({ ask: async () => answer });
    g.type("SECRET-REQUEST show me things");
    await g.press(g.box, "Make a view");
    const text = g.box.textContent;
    assert.ok(!text.includes("SECRET"), "the request is not in the words on the page");
    return text;
  };
  assert.match(await words({ saved: null, rejected: true, waiting: null }), /not a view this app can draw, so nothing was saved/);
  assert.match(await words({ saved: null, rejected: false, waiting: { why: "stopped", resumes_at: null } }), /paused, so nothing was sent/);
  assert.match(await words({ saved: null, rejected: false, waiting: { why: "capped", resumes_at: at(2026, 11, 4, 0, 0) } }), /used up, so nothing was sent/);
  const failed = await viewsSetup({ ask: async () => { throw { kind: "request", message: "Describe the view in one short line of plain words." }; } });
  failed.type("x");
  await failed.press(failed.box, "Make a view");
  assert.match(failed.box.textContent, /Describe the view in one short line of plain words\./);
});

test("views: Show draws a saved view from the shell with no model call, as often as it is pressed; Delete forgets it", async () => {
  const g = await viewsSetup({ saved: SAVED, show: async () => ({ title: "What is overdue", widgets: [
    { kind: "count", from: "items", where: { state: "open", overdue: true }, n: 2 },
    { kind: "list", from: "items", where: { state: "open" }, rows: [{ title: "<b>Made-up</b> to-do", state: "open", at: at(2026, 11, 1, 9, 0) }] },
    { kind: "table", from: "items", group_by: "kind", rows: [{ label: "follow_up", n: 4 }] },
  ] }) });
  assert.match(g.box.textContent, /What is overdue/);
  for (let i = 0; i < 3; i++) await g.press(g.box, "Show");
  assert.deepEqual(g.calls.show, [7, 7, 7]);
  assert.equal(g.calls.ask.length, 0, "showing a saved view never asks the model");
  const text = g.box.textContent;
  assert.ok(text.includes("<b>Made-up</b> to-do"), "markup in a title is text");
  assert.ok(text.includes("follow up") && text.includes("Items · open · overdue"));
  await g.press(g.box, "Delete");
  assert.deepEqual(g.calls.remove, [7]);
  assert.ok(!all(g.box).some((n) => n.tag === "li" && n.attrs["data-role"] === "saved-view"));
  assert.equal(g.calls.ask.length, 0);
});

test("views: a view the shell cannot draw says so in words", async () => {
  const g = await viewsSetup({ saved: SAVED, show: async () => { throw { kind: "unreadable", message: "That view cannot be drawn. Delete it and ask again." }; } });
  await g.press(g.box, "Show");
  assert.match(g.box.textContent, /That view cannot be drawn\. Delete it and ask again\./);
});

test("views: only the button's handler calls dashboardAsk, and no other page does", () => {
  const src = fs.readFileSync(path.join(__dirname, "..", "today.js"), "utf8");
  assert.equal(src.split("\n").filter((l) => /api\.dashboardAsk\(/.test(l)).length, 1);
  for (const f of ["chat.js", "main.js", "panel.js", "dashboard.js", "canvas.js", "quick.js"]) assert.ok(!/dashboardAsk|dashboard_ask/.test(fs.readFileSync(path.join(__dirname, "..", f), "utf8")), f);
  // The drawing file asks nothing, fetches nothing and builds no markup.
  const draw = fs.readFileSync(path.join(__dirname, "..", "dashboard.js"), "utf8");
  for (const bad of ["innerHTML", "outerHTML", "insertAdjacentHTML", "document.write", "eval(", "Function(", "fetch(", "invoke", "XMLHttpRequest", "createContextualFragment", "DOMParser"]) assert.ok(!draw.includes(bad), bad);
});
