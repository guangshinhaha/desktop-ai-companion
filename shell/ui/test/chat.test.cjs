// DOM tests for chat in the canvas, against a small fake DOM and a fake backend (no web view).
// Synthetic data only.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { createChat, tauriApi, applyProfile, loadProfile, SUMMARY_PROMPT } = require("../chat.js");

class Node {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.value = ""; this._text = ""; this.on = {}; }
  setAttribute(k, v) { this.attrs[k] = v; }
  addEventListener(type, f) { this.on[type] = f; }
  click() { return this.on.click && this.on.click(); }
  replaceChildren(...k) { this.children = k; }
  set textContent(t) { this._text = t; this.children = []; }
  get textContent() { return this._text + this.children.map((c) => c.textContent).join(""); }
}
const fakeDoc = { createElement: (t) => new Node(t) };

function setup({ send, attach } = {}) {
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  const calls = { send: [], expand: 0, attach: [] };
  const api = {
    expand: () => { calls.expand++; },
    send: send ? (c, m, on) => { calls.send.push({ c, m: JSON.parse(JSON.stringify(m)) }); return send(c, m, on); }
      : async (c, m, on) => { calls.send.push({ c, m: JSON.parse(JSON.stringify(m)) }); on("Dear "); on("colleague."); return { ok: true }; },
    attach: async (p) => { calls.attach.push(p); return attach ? attach(p) : { ok: true, name: "minutes.docx", text: "Item 1: budget. Action: Test Person." }; },
  };
  const chat = createChat(fakeDoc, api, ui);
  const lines = () => ui.log.children.map((c) => [c.attrs["data-role"], c.textContent]);
  return { chat, ui, calls, lines };
}

const above = { ok: false, error: { kind: "above_ceiling", message: "This chat is classified higher than the model is cleared for, so it was not sent. Your text is still here." } };

test("typing sends the conversation with the officer's classification and streams the reply into the log", async () => {
  const { chat, ui, calls, lines } = setup();
  ui.select.value = "official-open";
  ui.input.value = "Draft a thank-you note to Test Person";
  assert.equal(await chat.ask(), true);
  assert.deepEqual(calls.send[0], { c: "official-open", m: [{ role: "user", content: "Draft a thank-you note to Test Person" }] });
  assert.deepEqual(lines(), [["user", "Draft a thank-you note to Test Person"], ["assistant", "Dear colleague."]]);
  assert.equal(ui.input.value, "", "cleared once answered");
  assert.equal(calls.expand, 1, "the canvas opens up to show the conversation");
});

test("the reply grows as chunks arrive", async () => {
  const seen = [];
  let ctx;
  const send = async (c, m, on) => { on("a"); seen.push(ctx.lines()[1][1]); on("b"); seen.push(ctx.lines()[1][1]); return { ok: true }; };
  ctx = setup({ send });
  ctx.ui.select.value = "official-open";
  ctx.ui.input.value = "hi";
  await ctx.chat.ask();
  assert.deepEqual(seen, ["a", "ab"]);
});

test("a second message carries the whole conversation", async () => {
  const { chat, ui, calls } = setup();
  ui.select.value = "official-open";
  ui.input.value = "first";
  await chat.ask();
  ui.input.value = "second";
  await chat.ask();
  assert.deepEqual(calls.send[1].m, [
    { role: "user", content: "first" }, { role: "assistant", content: "Dear colleague." }, { role: "user", content: "second" },
  ]);
});

test("no classification: nothing is sent and the officer's text stays in the input", async () => {
  const { chat, ui, calls } = setup();
  ui.input.value = "Summarise the incident for Test Person";
  assert.equal(await chat.ask(), false);
  assert.equal(calls.send.length, 0);
  assert.equal(ui.input.value, "Summarise the incident for Test Person");
  assert.match(ui.status.textContent, /Choose a classification/);
  assert.equal(ui.status.attrs.role, "alert");
});

test("above the ceiling: a plain message shows, the text stays in the input, the turn is taken back, history is unchanged", async () => {
  const { chat, ui, lines } = setup({ send: async () => above });
  ui.select.value = "secret";
  ui.input.value = "Test Person case notes";
  assert.equal(await chat.ask(), false);
  assert.equal(ui.input.value, "Test Person case notes");
  assert.match(ui.status.textContent, /not sent/);
  assert.equal(ui.status.attrs.role, "alert");
  assert.deepEqual(lines(), []);
  assert.deepEqual(chat.state().messages, []);
});

test("after a refusal the officer can lower the classification and send the same text", async () => {
  let n = 0;
  const { chat, ui, calls } = setup({ send: async (c, m, on) => { if (n++ === 0) return above; on("ok"); return { ok: true }; } });
  ui.select.value = "secret";
  ui.input.value = "hello";
  await chat.ask();
  ui.select.value = "official-open";
  await chat.ask();
  assert.equal(calls.send[1].c, "official-open");
  assert.deepEqual(calls.send[1].m, [{ role: "user", content: "hello" }], "the refused turn left no trace in the conversation");
  assert.equal(ui.input.value, "");
  assert.equal(ui.status.textContent, "");
});

test("a send that throws is a plain failure, the text stays", async () => {
  const { chat, ui } = setup({ send: async () => { throw new Error("boom: Test Person"); } });
  ui.select.value = "official-open";
  ui.input.value = "hi";
  assert.equal(await chat.ask(), false);
  assert.equal(ui.input.value, "hi");
  assert.ok(!ui.status.textContent.includes("boom"), "internal errors are not shown");
});

test("an empty input sends nothing", async () => {
  const { chat, ui, calls } = setup();
  ui.select.value = "official-open";
  ui.input.value = "   ";
  assert.equal(await chat.ask(), false);
  assert.equal(calls.send.length, 0);
});

test("dropping a document extracts it, then asks for a summary of it", async () => {
  const { chat, ui, calls, lines } = setup();
  ui.select.value = "official-closed";
  assert.equal(await chat.drop(["/tmp/minutes.docx"]), true);
  assert.deepEqual(calls.attach, ["/tmp/minutes.docx"]);
  assert.equal(calls.send[0].c, "official-closed");
  assert.equal(calls.send[0].m[0].content, SUMMARY_PROMPT("minutes.docx", "Item 1: budget. Action: Test Person."));
  assert.match(calls.send[0].m[0].content, /Summarise/);
  assert.deepEqual(lines()[0], ["user", "Summarise: minutes.docx"], "the document body is not dumped into the log");
});

test("a document dropped before a classification is chosen waits, then goes when it is set", async () => {
  const { chat, ui, calls } = setup();
  assert.equal(await chat.drop(["/tmp/minutes.docx"]), false);
  assert.equal(calls.send.length, 0);
  assert.equal(chat.state().pendingDoc, true);
  assert.match(ui.status.textContent, /Choose a classification/);
  ui.select.value = "official-open";
  assert.equal(await chat.classificationChanged(), true);
  assert.equal(calls.send.length, 1);
  assert.equal(chat.state().pendingDoc, false);
});

test("a document above the ceiling is refused and stays waiting; lowering the classification sends it", async () => {
  let n = 0;
  const { chat, ui, calls } = setup({ send: async (c, m, on) => { if (n++ === 0) return above; on("Summary."); return { ok: true }; } });
  ui.select.value = "secret";
  assert.equal(await chat.drop(["/tmp/minutes.docx"]), false);
  assert.match(ui.status.textContent, /not sent/);
  assert.equal(chat.state().pendingDoc, true);
  ui.select.value = "official-open";
  assert.equal(await chat.classificationChanged(), true);
  assert.equal(calls.send.length, 2);
});

test("a file that cannot be read says so plainly and sends nothing", async () => {
  const { chat, ui, calls } = setup({ attach: async () => ({ ok: false, message: "I can read .docx, .pdf and .txt files." }) });
  ui.select.value = "official-open";
  assert.equal(await chat.drop(["/tmp/a.xlsx"]), false);
  assert.equal(ui.status.textContent, "I can read .docx, .pdf and .txt files.");
  assert.equal(calls.send.length, 0);
  assert.equal(chat.state().pendingDoc, false);
});

test("only one turn at a time", async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const { chat, ui, calls } = setup({ send: async () => { await gate; return { ok: true }; } });
  ui.select.value = "official-open";
  ui.input.value = "one";
  const first = chat.ask();
  ui.input.value = "two";
  assert.equal(await chat.ask(), false);
  release();
  await first;
  assert.equal(calls.send.length, 1);
});

test("the page uses no browser storage and no innerHTML (text goes in as text)", () => {
  const src = fs.readFileSync(path.join(__dirname, "..", "chat.js"), "utf8");
  for (const bad of ["localStorage", "sessionStorage", "indexedDB", "document.cookie", "innerHTML", "fetch(", "XMLHttpRequest", "WebSocket"]) {
    assert.ok(!src.includes(bad), bad);
  }
});

// ---- typed to-dos (#163) ----

const NOW = new Date(2026, 11, 3, 10, 0); // a Thursday
const at = (...a) => new Date(...a).getTime() / 1000;
const all = (n) => [n, ...n.children.flatMap(all)];
const tick = () => new Promise((r) => setImmediate(r));

function todos({ reply, saved } = {}) {
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  const calls = { send: [], add: [], added: 0, pending: [] };
  const sent = [];
  const api = {
    expand() {},
    tasks: async () => [],
    send: async (c, m, on) => { calls.send.push(c); sent.push(m.at(-1).content); on("Sure."); return { ok: true }; },
    todoAdd: async (todo) => { calls.add.push({ ...todo }); return reply ? reply(todo, calls.add.length) : { added: calls.add.length }; },
    pendingSet: async (card) => { calls.pending.push(card && { ...card }); },
    pendingGet: async () => saved || null,
  };
  const chat = createChat(fakeDoc, api, ui, { now: () => NOW, onTodoAdded: () => { calls.added++; } });
  const say = async (t) => { ui.input.value = t; return chat.ask(); };
  const nodes = () => all(ui.log);
  const button = (label) => nodes().find((n) => n.tag === "button" && n.textContent === label);
  const press = async (label) => { const b = button(label); assert.ok(b, `a ${label} button`); b.click(); await tick(); };
  const field = (label) => nodes().find((n) => n.attrs["aria-label"] === label);
  const log = () => ui.log.children.map((c) => c.textContent).join("\n");
  return { chat, ui, calls, sent, say, button, press, field, log };
}

// A card waiting for an answer is kept by the shell, so closing the canvas on blur does not lose it (#243).
const lastPending = (t) => t.calls.pending.at(-1);

test("a to-do card waiting for a title is handed to the shell with the line as typed", async () => {
  const t = todos();
  t.ui.select.value = "synthetic";
  await t.say("tomorrow 3pm");
  assert.equal(lastPending(t).kind, "todo_title");
  assert.equal(lastPending(t).line, "tomorrow 3pm");
  assert.equal(lastPending(t).classification, "synthetic");
  assert.equal(lastPending(t).dated, true);
});

test("a reopened canvas shows the same line and question, and answering adds the to-do once", async () => {
  const first = todos();
  first.ui.select.value = "synthetic";
  await first.say("tomorrow 3pm");
  const saved = lastPending(first);
  const t = todos({ saved });
  await t.chat.restore();
  assert.equal(t.ui.select.value, "synthetic", "the pick comes back");
  assert.equal(t.log(), first.log());
  await t.say("water the made-up plants");
  await t.say("yes");
  assert.equal(t.calls.add.length, 1);
  assert.equal(t.calls.add[0].title, "water the made-up plants");
  assert.equal(t.calls.add[0].classification, "synthetic");
  assert.equal(t.calls.send.length, 0, "nothing went to chat");
});

test("a restored when-card, confirm card and duplicate card each come back", async () => {
  for (const [typed, kind, button] of [["remind me", "todo_when", "Set"], ["remind me Friday to send the return", "todo_confirm", "Add"]]) {
    const first = todos();
    await first.say(typed);
    if (kind === "todo_when") await first.say("water the made-up plants");
    assert.equal(lastPending(first).kind, kind);
    const t = todos({ saved: lastPending(first) });
    await t.chat.restore();
    assert.ok(t.button(button), `${kind} has its ${button} button`);
  }
  const dup = todos({ reply: (todo) => (todo.allowDuplicate ? { added: 2 } : { duplicate: true }) });
  await dup.say("remind me Friday to send the return");
  await dup.press("Add");
  assert.equal(lastPending(dup).kind, "todo_duplicate");
  const t = todos({ saved: lastPending(dup) });
  await t.chat.restore();
  assert.ok(t.button("Add anyway"));
  assert.match(t.log(), /You already have this\./);
});

test("an answered, cancelled or dropped card is cleared in the shell", async () => {
  const added = todos();
  await added.say("remind me Friday to send the return");
  await added.press("Add");
  assert.equal(lastPending(added), null);
  const cancelled = todos();
  await cancelled.say("tomorrow 3pm");
  assert.equal(lastPending(cancelled).kind, "todo_title");
  await cancelled.say("cancel");
  assert.equal(lastPending(cancelled), null);
  const chatted = todos();
  await chatted.say("send the made-up return tomorrow 3pm");
  chatted.ui.select.value = "synthetic";
  await chatted.press("Ask chat instead");
  assert.equal(lastPending(chatted), null);
});

test("nothing is restored when the shell holds no card", async () => {
  const t = todos();
  await t.chat.restore();
  assert.equal(t.log(), "");
  assert.equal(t.calls.pending.length, 0);
});

test("streamed chat chunks do not call the shell again", async () => {
  const t = todos();
  t.ui.select.value = "synthetic";
  await t.say("tell me about made-up cats");
  assert.equal(t.calls.pending.length, 0, "a chat turn is no to-do card");
});

test("a card is sent to the shell only when it changes", async () => {
  const t = todos();
  await t.say("remind me");
  const n = t.calls.pending.length;
  assert.equal(n, 1);
  await t.say("what did you do?");
  assert.equal(t.calls.pending.length, n);
});

test("tauriApi names the two pending commands", async () => {
  const seen = [];
  const api = tauriApi(async (...a) => { seen.push(a); return null; }, class {});
  await api.pendingGet();
  await api.pendingSet({ kind: "todo_title" });
  assert.deepEqual(seen, [["todo_pending_get"], ["todo_pending_set", { card: { kind: "todo_title" } }]]);
});

for (const [typed, title, date] of [
  ["remind me Friday to send the return", "send the return", "Fri 4 Dec, 9:00 am"],
  ["send the made-up return tomorrow 3pm", "send the made-up return", "Fri 4 Dec, 3:00 pm"],
  ["send the made-up return 5 Dec", "send the made-up return", "Sat 5 Dec, 9:00 am"],
]) {
  test(`"${typed}" shows a card with the title and the date, and adds on Add`, async () => {
    const t = todos();
    await t.say(typed);
    assert.equal(t.ui.input.value, "");
    assert.equal(t.field("To-do title").value, title);
    assert.ok(t.log().includes(date), t.log());
    assert.equal(t.calls.add.length, 0, "nothing is added before the officer says so");
    await t.press("Add");
    assert.equal(t.calls.add[0].title, title);
    assert.equal(t.calls.add[0].allowDuplicate, false);
    assert.equal(t.calls.add[0].classification, "");
    assert.equal(t.calls.added, 1);
    assert.equal(t.button("Add"), undefined, "the card is gone");
    assert.equal(t.calls.send.length, 0);
  });
}

for (const typed of ["tomorrow 3pm", "5 Dec"]) {
  test(`"${typed}" alone asks what to be reminded about, then shows the card`, async () => {
    const t = todos();
    await t.say(typed);
    assert.match(t.log(), /What should I remind you about\?/);
    assert.equal(t.button("Add"), undefined);
    await t.say("water the made-up plants");
    assert.equal(t.field("To-do title").value, "water the made-up plants");
    assert.match(t.log(), /(Fri 4 Dec, 3:00 pm|Sat 5 Dec, 9:00 am)/);
    await t.say("yes");
    assert.equal(t.calls.add[0].title, "water the made-up plants");
    assert.ok(t.calls.add[0].dueAt > 0);
    assert.equal(t.calls.send.length, 0);
  });
}

test("bare 'remind me' asks for the title, then for the date, and guesses neither", async () => {
  const t = todos();
  await t.say("remind me");
  assert.match(t.log(), /What should I remind you about\?/);
  await t.say("water the made-up plants");
  assert.match(t.log(), /When\?/);
  assert.ok(t.field("Day"));
  assert.equal(t.calls.add.length, 0);
  assert.equal(t.calls.send.length, 0);
});

test("no date understood: a day and time picker; Set shows the card with what was picked", async () => {
  const t = todos();
  t.ui.select.value = "restricted";
  await t.say("remind me to water the plants");
  const day = t.field("Day");
  const time = t.field("Time");
  assert.equal(day.children.length, 60);
  assert.equal(day.children[1].textContent, "Fri 4 Dec");
  assert.equal(time.children.length, 48);
  assert.equal(time.value, "09:00");
  day.value = day.children[1].attrs.value;
  time.value = "14:30";
  await t.press("Set");
  assert.ok(t.log().includes("Fri 4 Dec, 2:30 pm"), t.log());
  await t.press("Add");
  assert.deepEqual(t.calls.add[0], { title: "water the plants", dueAt: at(2026, 11, 4, 14, 30), classification: "restricted", allowDuplicate: false });
  assert.equal(t.calls.send.length, 0);
});

test("a picked time that has passed is asked again", async () => {
  const t = todos();
  await t.say("remind me today to water the plants");
  assert.match(t.log(), /When\?/);
  await t.press("Set");
  assert.match(t.ui.status.textContent, /passed/);
  assert.ok(t.field("Day"), "still asking");
  assert.equal(t.calls.add.length, 0);
  assert.equal(t.calls.send.length, 0);
});

test("a typed answer to 'When?' is read by the same parser; anything else asks again", async () => {
  const t = todos();
  await t.say("remind me to water the plants");
  await t.say("next Friday");
  assert.match(t.log(), /did not catch a date/);
  assert.ok(t.ui.log.children.at(-1).children.includes(t.field("Day")), "the picker stays at the bottom");
  await t.say("on Friday");
  assert.ok(t.log().includes("Fri 4 Dec, 9:00 am"), t.log());
  await t.say("yes");
  assert.equal(t.calls.add[0].dueAt, at(2026, 11, 4, 9, 0));
  assert.equal(t.calls.send.length, 0);
});

test("'No date' is the officer's own choice and adds with none", async () => {
  const t = todos();
  await t.say("remind me to water the plants");
  await t.press("No date");
  assert.match(t.log(), /No date/);
  await t.press("Add");
  assert.equal(t.calls.add[0].dueAt, null);
  assert.equal(t.calls.send.length, 0);
});

test("Change goes back to the picker and keeps an edited title; an emptied title is not added", async () => {
  const t = todos();
  await t.say("remind me Friday to send the return");
  t.field("To-do title").value = "send the made-up return";
  await t.press("Change");
  await t.press("No date");
  assert.equal(t.field("To-do title").value, "send the made-up return");
  t.field("To-do title").value = "  ";
  await t.press("Add");
  assert.match(t.ui.status.textContent, /needs a title/);
  assert.equal(t.calls.add.length, 0);
  assert.equal(t.calls.send.length, 0);
});

test("the same title as an open to-do says so; Add anyway adds it", async () => {
  const t = todos({ reply: (todo) => (todo.allowDuplicate ? { added: 2 } : { duplicate: true }) });
  await t.say("remind me Friday to send the return");
  await t.press("Add");
  assert.match(t.log(), /You already have this/);
  assert.equal(t.calls.added, 0);
  await t.press("Add anyway");
  assert.deepEqual(t.calls.add.map((a) => a.allowDuplicate), [false, true]);
  assert.equal(t.calls.added, 1);
  assert.equal(t.calls.send.length, 0);
});

test("Cancel adds nothing, and 'what did you do?' says so", async () => {
  const t = todos();
  await t.say("remind me Friday to send the return");
  await t.say("what did you do?");
  assert.match(t.log(), /to-do path.*not added it/);
  await t.press("Cancel");
  assert.equal(t.button("Add"), undefined);
  await t.say("what did you do?");
  assert.match(t.ui.log.children.at(-1).textContent, /to-do path.*did not add it/);
  assert.equal(t.calls.add.length, 0);
  assert.equal(t.calls.send.length, 0);
});

test("'what did you do?' after adding names the to-do path and the date", async () => {
  const t = todos();
  await t.say("remind me Friday to send the return");
  await t.press("Add");
  await t.say("what did you do?");
  assert.match(t.ui.log.children.at(-1).textContent, /to-do path: I added it for Fri 4 Dec, 9:00 am\. Nothing went to chat\./);
  assert.equal(t.calls.send.length, 0);
});

test("a failed add keeps the card and shows no internal error", async () => {
  const t = todos({ reply: (todo, n) => { if (n === 1) throw new Error("boom"); return { added: 1 }; } });
  await t.say("remind me Friday to send the return");
  await t.press("Add");
  assert.match(t.ui.status.textContent, /Could not add/);
  assert.ok(!t.ui.status.textContent.includes("boom"));
  await t.press("Add");
  assert.equal(t.calls.added, 1);
  assert.equal(t.calls.send.length, 0);
});

test("a second press while the add is on its way adds once", async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const t = todos({ reply: async () => { await gate; return { added: 1 }; } });
  await t.say("remind me Friday to send the return");
  const add = t.button("Add");
  add.click();
  add.click();
  release();
  await tick();
  add.click();
  await tick();
  assert.equal(t.calls.add.length, 1);
  assert.equal(t.calls.send.length, 0);
});

test("a new request instead of an answer drops the card and says nothing was added", async () => {
  const t = todos();
  await t.say("remind me Friday to send the return");
  await t.say("remind me tomorrow to water the plants");
  assert.match(t.log(), /did not add/);
  assert.equal(t.field("To-do title").value, "water the plants");
  await t.say("hello");
  assert.equal(t.calls.add.length, 0);
  assert.equal(t.ui.input.value, "hello", "chat refused it for want of a classification: the text is kept");
  assert.equal(t.calls.send.length, 0);
});

test("a line taken for a to-do only by its date can be sent to chat instead, as typed", async () => {
  for (const choose of [(t) => t.press("Ask chat instead"), (t) => t.say("chat")]) {
    const t = todos();
    t.ui.select.value = "official-open";
    await t.say("book the made-up room tomorrow");
    await choose(t);
    await tick();
    assert.equal(t.calls.send.length, 1);
    assert.equal(t.sent[0], "book the made-up room tomorrow");
    assert.equal(t.button("Add"), undefined, "the card is gone");
    assert.equal(t.calls.add.length, 0);
    await t.say("what did you do?");
    assert.match(t.ui.log.children.at(-1).textContent, /chat path: your request went to chat/);
  }
});

test("'Ask chat instead' with no classification sends nothing and keeps the card", async () => {
  const t = todos();
  await t.say("book the made-up room tomorrow at 3");
  await t.press("Ask chat instead");
  assert.match(t.ui.status.textContent, /classification/);
  assert.ok(t.field("Day"), "still asking");
  assert.equal(t.calls.send.length, 0);
  await t.say("what did you do?");
  assert.match(t.log(), /to-do path.*not added it/, "the card is still last, under the answer");
  t.ui.select.value = "official-open";
  await t.press("Ask chat instead");
  assert.equal(t.calls.send.length, 1);
});

test("a 'remind me' line is never offered to chat", async () => {
  const t = todos();
  t.ui.select.value = "official-open";
  await t.say("remind me Friday to send the return");
  assert.equal(t.button("Ask chat instead"), undefined);
  await t.say("chat");
  assert.equal(t.calls.send.length, 0);
});

test("a time that cannot be read on the 'When?' card says what is needed", async () => {
  const t = todos();
  await t.say("remind me to water the plants");
  await t.say("tomorrow at 3");
  assert.match(t.log(), /such as 3pm or 15:00/);
  assert.ok(t.field("Day"));
  assert.equal(t.calls.add.length, 0);
  assert.equal(t.calls.send.length, 0);
});

test("the page's calls use the names the Rust commands take", async () => {
  const seen = [];
  const api = tauriApi(async (...a) => { seen.push(a); return { added: 1 }; });
  await api.todoAdd({ title: "t", dueAt: null, classification: "", allowDuplicate: false });
  assert.deepEqual(seen, [["todo_add", { title: "t", dueAt: null, classification: "", allowDuplicate: false }]]);
});

// #219: the select offers only the build's levels, and the prototype says to use made-up data only.
function profileUi() {
  const select = new Node("select");
  select.value = "";
  const notice = new Node("p");
  notice.hidden = true;
  return { select, notice };
}
const options = (select) => select.children.map((o) => [o.attrs.value, o.textContent]);

test("the prototype offers the placeholder, made-up and personal, and shows the notice", () => {
  const ui = profileUi();
  applyProfile(fakeDoc, ui, { profile: "prototype", levels: ["synthetic", "personal"] });
  assert.deepEqual(options(ui.select), [["", "Classification"], ["synthetic", "Made-up (synthetic)"], ["personal", "Personal"]]);
  assert.equal(ui.notice.textContent, "Prototype: use made-up data only.");
  assert.equal(ui.notice.hidden, false);
  assert.equal(ui.select.value, "", "nothing is pre-selected");
});

test("the officer build offers the five levels and hides the notice", () => {
  const ui = profileUi();
  applyProfile(fakeDoc, ui, { profile: "officer", levels: ["official-open", "official-closed", "restricted", "confidential", "secret"] });
  assert.deepEqual(options(ui.select), [["", "Classification"], ["official-open", "Official (Open)"], ["official-closed", "Official (Closed)"], ["restricted", "Restricted"], ["confidential", "Confidential"], ["secret", "Secret"]]);
  assert.equal(ui.notice.textContent, "");
  assert.equal(ui.notice.hidden, true);
  assert.equal(ui.select.value, "");
});

test("a level the page does not know is dropped, and a failed profile call offers no level at all", async () => {
  const ui = profileUi();
  applyProfile(fakeDoc, ui, { profile: "officer", levels: ["official-open", "made-up-level", 7] });
  assert.deepEqual(options(ui.select).map((o) => o[0]), ["", "official-open"]);
  const bad = profileUi();
  await loadProfile(fakeDoc, bad, async () => { throw new Error("no"); });
  assert.deepEqual(options(bad.select).map((o) => o[0]), [""]);
  assert.notEqual(bad.notice.textContent, "");
  const good = profileUi();
  await loadProfile(fakeDoc, good, async (cmd) => (cmd === "profile_info" ? { profile: "prototype", levels: ["synthetic", "personal"] } : null));
  assert.deepEqual(options(good.select).map((o) => o[0]), ["", "synthetic", "personal"]);
});

test("the page ships with only the placeholder in the select and a hidden notice", () => {
  const html = fs.readFileSync(path.join(__dirname, "..", "index.html"), "utf8");
  const sel = html.match(/<select id="classification"[\s\S]*?<\/select>/)[0];
  assert.equal((sel.match(/<option/g) || []).length, 1);
  assert.match(html, /<p id="notice"[^>]*\bhidden\b/);
});
