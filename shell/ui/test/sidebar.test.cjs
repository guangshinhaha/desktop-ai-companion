// The main window's sidebar (#258): Chat, Today, Tasks and Settings, and the proof each view shows what the
// officer popup showed. The real pages (index.html, main.html) are parsed into a small fake DOM and their own
// scripts run in order in a node:vm context, with a fake Tauri and a fixed clock. Made-up data only.
const { test } = require("node:test");
const assert = require("node:assert/strict");

const { all, settle, load, text } = require("./page.cjs");
const NOW = new Date(2026, 11, 3, 10, 0); // a Thursday
const at = (...a) => new Date(...a).getTime() / 1000;


let next = 0;
const row = (title, more = {}) => ({
  id: ++next, kind: "todo", title, why: "You added this", owner: "me", work: null, state: "open",
  due_at: null, snooze_until: null, close_reason: null, closed_why: null, woke: false, ...more,
});
/** One of each: due today, overdue, undated, snoozed, proposed and closed. */
const ROWS = () => {
  next = 100;
  return [
    row("due later today", { due_at: at(2026, 11, 3, 17, 0) }),
    row("overdue claim", { due_at: at(2026, 11, 1, 9, 0) }),
    row("undated errand"),
    row("snoozed errand", { state: "snoozed", snooze_until: at(2026, 11, 8, 9, 0) }),
    row("a made-up proposal", { kind: "follow_up", state: "proposed" }),
    row("finished errand", { state: "done" }),
  ];
};
const DUE_TODAY = 101;
const UNDATED = 103;
const MUTED = [{ rule: "r1", subject: "s1", title: "Weekly made-up report", every: "weekly" }];

async function open(file, { hash = "", rows = ROWS(), attachOk = true, gate = null, chatFails = false, savedCard = null, takeLine = () => null, listenFails = false, handlers = {} } = {}) {
  const invoke = async (cmd, args) => {
    if (handlers[cmd]) return handlers[cmd](args);
    switch (cmd) {
      case "profile_info": return { profile: "prototype", levels: ["synthetic", "personal"] };
      case "items_list": return rows;
      case "rules_muted": return MUTED;
      case "notify_settings_get": return { hide_names: false, quiet_from: 1320, quiet_to: 480 };
      case "notify_status": return "on";
      case "task_catalog": return [];
      case "card_get": return savedCard;
      case "chat_line_take": return takeLine();
      case "item_act": return { state: "done" };
      case "todo_add": return {};
      case "chat_send": if (gate) await gate; if (chatFails) throw { message: "The model could not be reached." }; args.onEvent.onmessage({ text: "Hello, " }); args.onEvent.onmessage({ text: "colleague." }); return { proposed: null };
      case "chat_attach": return attachOk ? { name: "minutes.docx", text: "Item 1: budget." } : Promise.reject("no");
      default: return null; // expand_canvas, card_set, todo_add
    }
  };
  const loaded = await load(file, { invoke, now: NOW, hash, listenFails });
  const { doc, calls, scripts, emit, count, $, events, targets } = loaded;
  const sidebar = () => doc.querySelectorAll("nav button");
  const page = {
    doc, calls, scripts, $, count, emit, events, targets,
    rows,
    target: (name) => (targets[name] === undefined ? undefined : JSON.parse(JSON.stringify(targets[name]))),
    pressed: () => sidebar().filter((b) => b.attrs["aria-pressed"] === "true").map((b) => b.textContent),
    side: async (label) => { const b = sidebar().find((n) => n.textContent === label); assert.ok(b, `a ${label} button`); b.click(); await settle(); },
    tab: async (label) => { const b = all($("today")).find((n) => n.tag === "button" && n.textContent === label && n.parent.attrs.class === "tabs"); assert.ok(b, `a ${label} tab`); b.click(); await settle(); },
    chatPane: () => doc.querySelector('[data-pane="chat"]'),
    headings: () => all($("today")).filter((n) => n.tag === "h2").map((n) => n.textContent),
    focused: () => all($("today")).filter((n) => n.tag === "li" && n.attrs["data-focus"] === "true").map((n) => n.textContent),
    say: async (words) => { $("ask").value = words; $("ask").fire("keydown", { key: "Enter", isComposing: false }); await settle(); },
  };
  return page;
}

/** A node as plain data: tag, attributes, text, typed value and checked state, and its children. */
const ser = (n) => (n.tag === "#text" ? n._text : { tag: n.tag, attrs: n.attrs, text: n._text, value: n.value, checked: n.checked, kids: n.children.map(ser) });
/** What is inside #today, with the popup's tab row left out. */
const listTree = (page) => $kids(page.$("today")).map(ser);
const $kids = (n) => n.children.filter((c) => c.attrs.class !== "tabs");

// ---- the sidebar ----------------------------------------------------------------------------------------------------

test("sidebar: opens on Chat, with the list hidden", async () => {
  const p = await open("main.html");
  assert.deepEqual(p.doc.querySelectorAll("nav button").map((b) => b.textContent), ["Chat", "Today", "Feed", "Tasks", "Settings"]);
  assert.deepEqual(p.pressed(), ["Chat"]);
  assert.equal(p.chatPane().hidden, false);
  assert.equal(p.$("today").hidden, true);
  assert.equal(p.$("notice").hidden, false, "the made-up-data warning shows");
  assert.ok(p.chatPane().querySelector("#log") && p.chatPane().querySelector("#ask"), "the log and the input are in the chat pane");
  assert.ok(!all(p.chatPane()).includes(p.$("notice")) && !all(p.$("today")).includes(p.$("notice")), "the notice is outside both panes");
});

test("sidebar: each button shows only its own pane and content", async () => {
  const p = await open("main.html");
  await p.side("Today");
  assert.deepEqual(p.pressed(), ["Today"]);
  assert.equal(p.$("today").hidden, false);
  assert.equal(p.chatPane().hidden, true);
  assert.deepEqual(p.headings(), ["Overdue", "Due today", "Proposals"]);
  assert.equal(all(p.$("today")).some((n) => n.attrs.class === "tabs"), false, "no tab row inside the list");
  await p.side("Tasks");
  assert.deepEqual(p.pressed(), ["Tasks"]);
  assert.equal(p.$("today").hidden, false);
  assert.deepEqual(p.headings(), ["Yours", "The assistant's", "Closed"]);
  await p.side("Settings");
  assert.deepEqual(p.pressed(), ["Settings"]);
  assert.ok(p.headings().includes("Notifications") && p.headings().includes("Muted reminders"));
  await p.side("Chat");
  assert.deepEqual(p.pressed(), ["Chat"]);
  assert.equal(p.chatPane().hidden, false);
  assert.equal(p.$("today").hidden, true);
});

test("sidebar: Today, Tasks and Settings each read the list again", async () => {
  const p = await open("main.html");
  const start = p.count("items_list");
  for (const [i, label] of ["Today", "Tasks", "Settings"].entries()) {
    await p.side(label);
    assert.equal(p.count("items_list"), start + i + 1, `${label} read the list`);
  }
  await p.side("Chat");
  assert.equal(p.count("items_list"), start + 3, "Chat does not");
});

test("sidebar: #item= in the address opens Today, or Tasks if the item is not due today", async () => {
  const today = await open("main.html", { hash: `#item=${DUE_TODAY}` });
  assert.deepEqual(today.pressed(), ["Today"]);
  assert.equal(today.$("today").hidden, false);
  assert.equal(today.chatPane().hidden, true);
  assert.deepEqual(today.focused().length, 1);
  const tasks = await open("main.html", { hash: `#item=${UNDATED}` });
  assert.deepEqual(tasks.pressed(), ["Tasks"]);
  assert.equal(tasks.$("today").hidden, false);
  assert.equal(tasks.focused().length, 1);
  assert.match(tasks.focused()[0], /undated errand/);
});

test("sidebar: focus-item from Chat lands on Today, or Tasks if the item is not due today, and after Tasks stays on Tasks", async () => {
  const a = await open("main.html");
  await a.emit("focus-item", DUE_TODAY);
  assert.deepEqual(a.pressed(), ["Today"]);
  assert.equal(a.$("today").hidden, false);
  assert.equal(a.focused().length, 1);

  const b = await open("main.html");
  await b.emit("focus-item", UNDATED);
  assert.deepEqual(b.pressed(), ["Tasks"]);
  assert.match(b.focused()[0], /undated errand/);

  const afterSettings = await open("main.html");
  await afterSettings.side("Settings");
  await afterSettings.side("Chat");
  await afterSettings.emit("focus-item", DUE_TODAY);
  assert.deepEqual(afterSettings.pressed(), ["Today"]);
  assert.equal(afterSettings.focused().length, 1);

  const afterToday = await open("main.html");
  await afterToday.side("Today");
  await afterToday.side("Chat");
  await afterToday.emit("focus-item", UNDATED);
  assert.deepEqual(afterToday.pressed(), ["Tasks"]);

  const afterTasks = await open("main.html");
  await afterTasks.side("Tasks");
  await afterTasks.side("Chat");
  await afterTasks.emit("focus-item", DUE_TODAY);
  assert.deepEqual(afterTasks.pressed(), ["Tasks"], "as in the popup, Tasks stays");
  assert.equal(afterTasks.focused().length, 1);

  const gone = await open("main.html");
  await gone.side("Settings");
  await gone.side("Chat");
  await gone.emit("focus-item", 999);
  assert.deepEqual(gone.pressed(), ["Today"], "an item that is gone still leaves Settings");
  assert.equal(gone.$("today").hidden, false);
});

test("sidebar: a drop while the list shows goes to Chat", async () => {
  const p = await open("main.html");
  await p.side("Today");
  await p.emit("tauri://drag-drop", { paths: ["/made-up/minutes.docx"] });
  assert.deepEqual(p.pressed(), ["Chat"]);
  assert.equal(p.chatPane().hidden, false);
  assert.equal(p.$("today").hidden, true);
  assert.equal(p.count("chat_attach"), 1);
  assert.match(p.$("status").textContent, /minutes\.docx/);
});

test("drop: each page hears a drop only for its own window", async () => {
  const main = await open("main.html");
  const plain = (o) => JSON.parse(JSON.stringify(o)); // the page runs in its own realm
  assert.deepEqual(plain(main.target("tauri://drag-drop")), { kind: "WebviewWindow", label: "main" });
  assert.deepEqual(plain(main.target("tauri://drag-enter")), { kind: "WebviewWindow", label: "main" });
  const popup = await open("index.html");
  assert.deepEqual(plain(popup.target("tauri://drag-drop")), { kind: "WebviewWindow", label: "canvas" });
});

test("drop: a main window that may not listen says so, and the officer popup stays quiet", async () => {
  const main = await open("main.html", { listenFails: true });
  assert.equal(main.$("status").textContent, "Dropping files does not work in this window right now.");
  const popup = await open("index.html", { listenFails: true });
  assert.equal(popup.$("status").textContent, "");
});

test("drop target: shown while a file is dragged over, on Chat and on Today, and the view does not change", async () => {
  const p = await open("main.html");
  const target = () => p.doc.querySelector("[data-drop]");
  assert.equal(target().hidden, true, "hidden at rest");
  assert.match(target().textContent, /Drop a document to summarise it/);
  await p.emit("tauri://drag-enter", { paths: ["/made-up/minutes.docx"] });
  assert.equal(target().hidden, false);
  assert.deepEqual(p.pressed(), ["Chat"]);
  await p.emit("tauri://drag-leave", {});
  assert.equal(target().hidden, true);
  await p.side("Today");
  await p.emit("tauri://drag-enter", { paths: ["/made-up/minutes.docx"] });
  assert.equal(target().hidden, false, "shown over Today");
  assert.deepEqual(p.pressed(), ["Today"], "dragging over does not switch the view");
  await p.emit("tauri://drag-leave", {});
  assert.equal(target().hidden, true);
  assert.deepEqual(p.pressed(), ["Today"], "leaving keeps the view");
});

test("drop target: cleared by a drop, and not shown for an enter with no paths", async () => {
  const p = await open("main.html");
  const target = () => p.doc.querySelector("[data-drop]");
  await p.emit("tauri://drag-enter", { paths: [] });
  assert.equal(target().hidden, true);
  await p.emit("tauri://drag-enter", { paths: ["/made-up/minutes.docx"] });
  assert.equal(target().hidden, false);
  await p.emit("tauri://drag-drop", { paths: ["/made-up/minutes.docx"] });
  assert.equal(target().hidden, true);
});

test("sidebar: returning to Chat scrolls the log to its end and focuses the input", async () => {
  const p = await open("main.html");
  p.$("log").scrollHeight = 480;
  await p.side("Today");
  p.$("log").scrollTop = 0;
  await p.side("Chat");
  assert.equal(p.$("log").scrollTop, 480);
  assert.equal(p.doc.active, p.$("ask"));
});

test("sidebar: main.js keeps nothing in storage and never writes innerHTML", () => {
  const src = text("main.js");
  for (const banned of ["localStorage", "sessionStorage", "indexedDB", "document.cookie", "innerHTML", "outerHTML", "insertAdjacentHTML"]) assert.ok(!src.includes(banned), `main.js uses ${banned}`);
});

// ---- the sidebar's views are the popup's ----------------------------------------------------------------------------

for (const [name, label] of [["Today", "Today"], ["Tasks", "Tasks"], ["Settings", "Settings"]]) {
  test(`popup match: ${name} shows what the popup's ${label} tab showed`, async () => {
    const popup = await open("index.html");
    const main = await open("main.html");
    if (label !== "Today") { await popup.tab(label); await main.side(label); } else await main.side("Today");
    const a = listTree(popup);
    let b = listTree(main);
    if (label === "Settings") {
      // Connections (#173) and Scheduled runs (#261) are the prototype main window's own sections: the popup draws
      // none, so compare without them.
      for (const heading of ["Connections", "Scheduled runs"]) {
        const at = b.findIndex((n) => n.tag === "h2" && n.text === heading);
        assert.ok(at >= 0, `the main window draws ${heading}`);
        assert.ok(!a.some((n) => n.tag === "h2" && n.text === heading), `the popup draws no ${heading}`);
        let end = b.findIndex((n, i) => i > at && n.tag === "h2");
        if (end < 0) end = b.length;
        b = [...b.slice(0, at), ...b.slice(end)];
      }
    }
    assert.ok(a.length > 0, "the popup drew something");
    assert.ok(all(popup.$("today")).some((n) => n.attrs.class === "tabs"), "the popup still draws its tab row");
    assert.ok(!all(main.$("today")).some((n) => n.attrs.class === "tabs"), "the sidebar build draws none");
    assert.deepEqual(JSON.parse(JSON.stringify(b)), JSON.parse(JSON.stringify(a)));
  });
}

test("popup match: Chat shows what the popup showed for the same message and the same typed to-do", async () => {
  const popup = await open("index.html");
  const main = await open("main.html");
  const seen = [];
  for (const p of [popup, main]) {
    p.$("classification").value = "synthetic";
    await p.say("remind me Friday to send the return");
    await p.say("Draft a thank-you note to Test Person");
    seen.push(["log", "status", "notice"].map((id) => ser(p.$(id))));
  }
  assert.ok(seen[0][0].kids.length > 0, "the popup's log has something");
  assert.match(popup.$("log").textContent, /Hello, colleague\./);
  assert.match(popup.$("log").textContent, /send the return/);
  assert.deepEqual(JSON.parse(JSON.stringify(seen[1])), JSON.parse(JSON.stringify(seen[0])));
});

test("popup match: the popup page loads no sidebar and keeps its own tab row", async () => {
  const popup = await open("index.html");
  assert.ok(!popup.scripts.includes("main.js"));
  assert.equal(popup.doc.querySelectorAll("nav").length, 0);
  assert.deepEqual(all(popup.$("today")).filter((n) => n.tag === "button" && n.parent.attrs.class === "tabs").map((n) => n.textContent), ["Today", "Tasks", "Settings"]);
});

// ---- the assistant's panel (#254) -------------------------------------------------------------------------------------

const panelOf = (p) => ({
  status: () => p.doc.querySelector("[data-panel-status]"),
  avatar: () => p.doc.querySelector("[data-panel] .avatar"),
  send: () => p.doc.querySelector("[data-send]"),
  bar: () => p.doc.querySelector("[data-panel-progress]"),
  count: () => p.doc.querySelector("[data-panel-count]").textContent,
  list: () => p.doc.querySelector("[data-panel-list]").children,
  marked: (name) => all(p.chatPane()).filter((n) => name in n.attrs),
});

test("panel: the officer popup has none of it", async () => {
  const popup = await open("index.html");
  assert.equal(popup.doc.querySelector("[data-panel]"), null);
  assert.equal(popup.doc.querySelector("[data-send]"), null);
});

test("panel: Ready, then Working with Memo thinking while a reply is pending, then Ready and idle", async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const p = await open("main.html", { gate });
  const m = panelOf(p);
  assert.equal(m.status().textContent, "Ready");
  assert.equal(m.avatar().attrs["data-mood"], "idle");
  p.$("classification").value = "synthetic";
  await p.say("Draft a thank-you note to Test Person");
  assert.equal(m.status().textContent, "Working");
  assert.equal(m.status().attrs["data-state"], "working");
  assert.equal(m.avatar().attrs["data-mood"], "think");
  assert.ok("disabled" in m.send().attrs, "Send is off while a reply is pending");
  const reply = p.$("log").children[1];
  assert.equal(reply.textContent, "");
  assert.ok("data-pending" in reply.attrs, "the empty reply is marked so the stylesheet can say Thinking");
  release();
  await settle();
  assert.equal(m.status().textContent, "Ready");
  assert.equal(m.avatar().attrs["data-mood"], "idle");
  assert.ok(!("disabled" in m.send().attrs));
  assert.equal(p.$("log").children[1], reply, "the streamed chunks went into the same node");
  assert.equal(reply.textContent, "Hello, colleague.");
  assert.ok(!("data-pending" in reply.attrs));
});

test("panel: a failed send is Ready again to retry, and Memo shows the error until the next turn", async () => {
  const p = await open("main.html", { chatFails: true });
  const m = panelOf(p);
  p.$("classification").value = "synthetic";
  await p.say("Draft a thank-you note to Test Person");
  assert.equal(m.status().textContent, "Ready");
  assert.equal(m.avatar().attrs["data-mood"], "error");
  assert.equal(p.$("ask").value, "Draft a thank-you note to Test Person", "the text stays");
  assert.ok(!("disabled" in m.send().attrs));
});

test("panel: Send asks the same way Enter does", async () => {
  const p = await open("main.html");
  p.$("classification").value = "synthetic";
  p.$("ask").value = "Draft a thank-you note to Test Person";
  panelOf(p).send().click();
  await settle();
  assert.match(p.$("log").textContent, /Hello, colleague\./);
  assert.equal(p.$("ask").value, "");
});

test("panel: the progress line counts what is due today and lists overdue items without counting them", async () => {
  const rows = ROWS();
  const p = await open("main.html", { rows });
  const m = panelOf(p);
  assert.equal(m.count(), "0 of 1 done");
  assert.deepEqual([m.bar().attrs.value, m.bar().attrs.max], ["0", "1"]);
  assert.deepEqual(m.list().map((li) => [li.attrs["data-due"], li.textContent]), [["overdue", "overdue claim"], ["today", "due later today"]]);
  await p.side("Today");
  const done = all(p.$("today")).find((n) => n.tag === "button" && n.attrs["aria-label"] === "Done: due later today");
  done.click();
  await settle();
  assert.equal(m.count(), "1 of 1 done", "marking it done in Today updates the panel");
  assert.equal(m.bar().attrs.value, "1");
});

test("panel: Today rows say when they are late, in the sidebar build and the popup alike", async () => {
  for (const file of ["main.html", "index.html"]) {
    const p = await open(file);
    if (file === "main.html") await p.side("Today");
    const due = all(p.$("today")).filter((n) => n.tag === "li" && "data-due" in n.attrs).map((n) => [n.attrs["data-due"], n.children[0].children[0].textContent]);
    assert.deepEqual(due, [["overdue", "overdue claim"], ["today", "due later today"]], file);
  }
});

test("panel: a to-do the assistant adds makes Memo happy and drops its row in once, and leaving Chat clears both", async () => {
  const rows = ROWS();
  const p = await open("main.html", { rows });
  const m = panelOf(p);
  p.$("classification").value = "synthetic";
  await p.say("remind me tomorrow 3pm to send the return");
  const add = all(p.$("log")).find((n) => n.tag === "button" && n.textContent === "Add");
  assert.ok(add, "a card to confirm");
  assert.ok(!("data-new" in m.list().map((li) => li.attrs).reduce((a, b) => ({ ...a, ...b }), {})), "nothing is new yet");
  rows.push(row("send the return", { due_at: at(2026, 11, 3, 17, 30) }));
  add.click();
  await settle();
  assert.equal(m.avatar().attrs["data-mood"], "happy");
  assert.deepEqual(m.list().filter((li) => "data-new" in li.attrs).map((li) => li.textContent), ["send the return"]);
  assert.equal(m.count(), "0 of 2 done");
  // A later draw does not mark it again, and the one-shot animation ending returns Memo to idle.
  await p.side("Today");
  assert.equal(m.avatar().attrs["data-mood"], "idle", "leaving Chat settles a happy Memo");
  await p.side("Chat");
  assert.equal(m.marked("data-new").length, 0);
  m.avatar().attrs["data-mood"] = "happy";
  m.avatar().fire("animationend");
  assert.equal(m.avatar().attrs["data-mood"], "idle");
  m.avatar().fire("animationend");
  assert.equal(m.avatar().attrs["data-mood"], "idle", "an animationend with nothing to end changes nothing");
});

test("panel: a new message enters once, and leaving Chat removes the marker so it cannot restart", async () => {
  const p = await open("main.html");
  const m = panelOf(p);
  p.$("classification").value = "synthetic";
  await p.say("Draft a thank-you note to Test Person");
  const [mine, reply] = p.$("log").children;
  assert.ok("data-enter" in mine.attrs && "data-enter" in reply.attrs);
  reply.fire("animationend");
  assert.ok(!("data-enter" in reply.attrs), "its animation ending removes the marker");
  assert.equal(m.marked("data-enter").length, 1);
  await p.side("Tasks");
  assert.equal(m.marked("data-enter").length, 0);
  await p.side("Chat");
  assert.equal(m.marked("data-enter").length, 0);
});

test("panel: a window rebuilt with a saved card shows it without an entrance animation", async () => {
  const p = await open("main.html", { savedCard: { kind: "todo_confirm", title: "send the return", due: null, dated: true, typed: null } });
  assert.match(p.$("log").textContent, /Add this to-do/);
  assert.ok(all(p.$("log")).some((n) => n.tag === "button" && n.textContent === "Add"), "the card is back");
  assert.equal(panelOf(p).marked("data-enter").length, 0, "first paint animates nothing");
});

// ---- the quick panel's two messages to the main window (#255) ---------------------------------------------------------

const todayRows = (p) => all(p.$("today")).filter((n) => n.tag === "li").map((n) => n.textContent);

test("items-changed: a to-do added elsewhere shows in Today and Tasks with no button pressed", async () => {
  const p = await open("main.html");
  await p.side("Today");
  const before = p.count("items_list");
  assert.ok(!todayRows(p).some((t) => t.includes("a made-up errand from the panel")));
  p.rows.push(row("a made-up errand from the panel", { due_at: at(2026, 11, 3, 15, 0) }));
  await p.emit("items-changed");
  assert.equal(p.count("items_list"), before + 1, "one more read of the list, no more");
  assert.ok(todayRows(p).some((t) => t.includes("a made-up errand from the panel")), "it shows in Today");
  await p.side("Tasks");
  assert.ok(todayRows(p).some((t) => t.includes("a made-up errand from the panel")), "and in Tasks");
});

test("items-changed: heard while Chat is showing, the list is already fresh when it is opened", async () => {
  const p = await open("main.html");
  p.rows.push(row("added while chat was open", { due_at: at(2026, 11, 3, 16, 0) }));
  await p.emit("items-changed");
  await p.side("Today");
  assert.ok(todayRows(p).some((t) => t.includes("added while chat was open")));
});

test("items-changed: only the prototype's main page listens; the officer page registers nothing of the kind", async () => {
  const main = await open("main.html");
  assert.equal(typeof main.events["items-changed"], "function");
  const officer = await open("index.html");
  assert.equal(officer.events["items-changed"], undefined);
  assert.equal(officer.events["chat-line"], undefined);
});

test("items-changed: nothing fires an event at the list's own read, so there is no loop", async () => {
  const p = await open("main.html");
  const reads = p.count("items_list");
  await p.emit("items-changed");
  await p.emit("items-changed");
  assert.equal(p.count("items_list"), reads + 2, "one read per notice");
});

test("chat-line: a line the panel handed over lands in the chat input, unsent", async () => {
  const lines = ["what is due this week"];
  const p = await openWithLines(lines);
  assert.equal(p.count("chat_line_take"), 1, "the page asks once the listener is registered");
  assert.equal(typeof p.events["chat-line"], "function", "registered before the first take");
  assert.equal(p.$("ask").value, "what is due this week");
  assert.equal(p.count("chat_send"), 0, "never sent");
  assert.deepEqual(p.pressed(), ["Chat"]);
});

test("chat-line: it goes after what is already typed, and shows Chat", async () => {
  const lines = [];
  const p = await openWithLines(lines);
  await p.side("Today");
  p.$("ask").value = "half a thought";
  lines.push("and the panel's line");
  await p.emit("chat-line");
  assert.equal(p.$("ask").value, "half a thought and the panel's line");
  assert.deepEqual(p.pressed(), ["Chat"]);
  assert.equal(p.count("chat_send"), 0);
});

test("chat-line: an event with nothing waiting changes nothing", async () => {
  const p = await openWithLines([]);
  p.$("ask").value = "keep me";
  await p.emit("chat-line");
  assert.equal(p.$("ask").value, "keep me");
});

/** The main page with `chat_line_take` answering from `lines`, as Rust's slot does: everything waiting, joined. */
async function openWithLines(lines) {
  const take = () => (lines.length ? lines.splice(0).join(" ") : null);
  const base = await open("main.html", { takeLine: take });
  return base;
}


// ---- the Feed (#181) ------------------------------------------------------------------------------------------------

const NEWS = (id, title) => ({
  id, kind: "update", title, why: "From A Made-up Feed", owner: "me", work: null, state: "proposed", due_at: null, snooze_until: null,
  close_reason: null, closed_why: null, woke: false, link: `https://news.example/${id}`,
});
const FEED = { sources: [{ id: 1, url: "https://feed.example/rss", name: "A Made-up Feed", problem: null }], today: 1, limit: 5, excerpts: { 500: "About a made-up thing." } };
const withNews = () => [...ROWS(), NEWS(500, "A made-up article")];
const feedHandlers = (more = {}) => ({ feed_get: () => FEED, feed_refresh: () => ({ fetched: 1 }), item_open: () => ({ state: "done" }), chat_discuss: (a) => { a.onEvent.onmessage({ text: "It is about a made-up thing." }); return { proposed: null }; }, ...more });

test("feed: the sidebar has a Feed button between Today and Tasks, and it shows the Feed", async () => {
  const p = await open("main.html", { rows: withNews(), handlers: feedHandlers() });
  assert.deepEqual(p.doc.querySelectorAll("nav button").map((b) => b.textContent), ["Chat", "Today", "Feed", "Tasks", "Settings"]);
  await p.side("Feed");
  assert.deepEqual(p.pressed(), ["Feed"]);
  assert.equal(p.$("today").hidden, false);
  assert.equal(p.chatPane().hidden, true);
  assert.deepEqual(p.headings(), ["Overdue", "Due today", "Proposals", "Ideas", "Views", "Updates", "Sources"]);
  assert.match(p.$("today").textContent, /A made-up article/);
  assert.equal(p.count("feed_refresh"), 1, "opening it fetched once");
  assert.ok(p.count("feed_get") >= 2, "and read before and after");
});

test("feed: nothing fetches until the Feed is opened", async () => {
  const p = await open("main.html", { rows: withNews(), handlers: feedHandlers() });
  await p.side("Today"); await p.side("Tasks"); await p.side("Settings"); await p.side("Chat");
  assert.equal(p.count("feed_refresh"), 0);
  assert.equal(p.count("feed_get"), 0);
});

test("feed: the update is in neither Today nor Tasks", async () => {
  const p = await open("main.html", { rows: withNews(), handlers: feedHandlers() });
  await p.side("Today");
  assert.doesNotMatch(p.$("today").textContent, /A made-up article/);
  await p.side("Tasks");
  assert.doesNotMatch(p.$("today").textContent, /A made-up article/);
});

test("feed: the officer page never shows it and holds no Feed button", async () => {
  const popup = await open("index.html", { rows: withNews(), handlers: feedHandlers() });
  assert.equal(popup.doc.querySelectorAll("nav button").length, 0);
  assert.deepEqual(popup.doc.querySelectorAll("button").filter((b) => b.textContent === "Feed"), []);
  assert.equal(popup.count("feed_get") + popup.count("feed_refresh"), 0);
  assert.doesNotMatch(popup.$("today").textContent, /A made-up article/);
});

test("feed: Open sends the card's id alone to item_open", async () => {
  const p = await open("main.html", { rows: withNews(), handlers: feedHandlers() });
  await p.side("Feed");
  const open500 = all(p.$("today")).find((n) => n.tag === "button" && n.textContent === "Open");
  open500.click();
  await settle();
  const calls = JSON.parse(JSON.stringify(p.calls.filter((c) => c[0] === "item_open")));
  assert.deepEqual(calls, [["item_open", { id: 500 }]]);
});

test("feed: Discuss shows Chat with the title and a way out, and the next question goes to chat_discuss by id", async () => {
  const p = await open("main.html", { rows: withNews(), handlers: feedHandlers() });
  await p.side("Feed");
  const discuss = all(p.$("today")).find((n) => n.tag === "button" && n.textContent === "Discuss");
  discuss.click();
  await settle();
  assert.deepEqual(p.pressed(), ["Chat"]);
  assert.equal(p.chatPane().hidden, false);
  assert.match(p.$("log").textContent, /Discussing: A made-up article/);
  assert.match(p.$("log").textContent, /Stop discussing/);
  assert.equal(p.count("chat_discuss") + p.count("chat_send"), 0, "nothing is sent until a question is asked");
  await p.say("What is this about?");
  assert.deepEqual(JSON.parse(JSON.stringify(p.calls.filter((c) => c[0] === "chat_discuss").map((c) => [c[1].item, c[1].messages]))), [[500, [{ role: "user", content: "What is this about?" }]]]);
  assert.equal(p.count("chat_send"), 0);
  assert.match(p.$("log").textContent, /It is about a made-up thing\./);
});

test("feed: a clicked reminder while the Feed shows lands on the item", async () => {
  const p = await open("main.html", { rows: withNews(), handlers: feedHandlers() });
  await p.side("Feed");
  await p.emit("focus-item", DUE_TODAY);
  assert.deepEqual(p.pressed(), ["Today"]);
  assert.equal(p.focused().length, 1);
});

test("feed: Discuss while a chat question waits shows Chat with the reason, not a hidden pane", async () => {
  const p = await open("main.html", { rows: withNews(), handlers: feedHandlers() });
  p.$("classification").value = "synthetic";
  await p.say("remind me Friday to send the return");
  await p.side("Feed");
  all(p.$("today")).find((n) => n.tag === "button" && n.textContent === "Discuss").click();
  await settle();
  assert.deepEqual(p.pressed(), ["Chat"]);
  assert.equal(p.chatPane().hidden, false);
  assert.match(p.$("status").textContent, /Finish or cancel the question above first\./);
  assert.equal(p.count("chat_discuss"), 0);
});
