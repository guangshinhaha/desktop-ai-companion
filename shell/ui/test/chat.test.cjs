// DOM tests for chat in the canvas, against a small fake DOM and a fake backend (no web view).
// Synthetic data only.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { createChat, briefingText, tauriApi, applyProfile, loadProfile, bootOpts, SUMMARY_PROMPT } = require("../chat.js");

class Node {
  constructor(tag) { this.tag = tag; this.children = []; this.attrs = {}; this.value = ""; this._text = ""; this.on = {}; }
  setAttribute(k, v) { this.attrs[k] = v; }
  addEventListener(type, f) { this.on[type] = f; }
  click() { return this.on.click && this.on.click(); }
  removeAttribute(k) { delete this.attrs[k]; }
  replaceChildren(...k) { this.children = k; }
  append(...k) { this.children.push(...k); }
  set textContent(t) { this._text = t; this.children = []; }
  get textContent() { return this._text + this.children.map((c) => c.textContent).join(""); }
}
const fakeDoc = { createElement: (t) => new Node(t) };

function setup({ send, attach, tasks, discuss } = {}) {
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  const calls = { send: [], expand: 0, attach: [], discuss: [] };
  const api = {
    expand: () => { calls.expand++; },
    ...(tasks ? { tasks } : {}),
    send: send ? (c, m, on) => { calls.send.push({ c, m: JSON.parse(JSON.stringify(m)) }); return send(c, m, on); }
      : async (c, m, on) => { calls.send.push({ c, m: JSON.parse(JSON.stringify(m)) }); on("Dear "); on("colleague."); return { ok: true }; },
    discuss: async (item, m, on) => {
      calls.discuss.push({ item, m: JSON.parse(JSON.stringify(m)) });
      if (discuss) return discuss(item, m, on);
      on("It is about "); on("a made-up thing."); return { ok: true, proposed: null };
    },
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

// ---- a dropped file always answers (#286) ----

const WAIT_DROP = "Wait until I have finished, then drop the file again.";
const WAIT_LEVEL = "Wait until I have finished. Your choice is kept, and the waiting document goes then.";
const held = () => { let release; const gate = new Promise((r) => { release = r; }); return { gate, release }; };

test("a drop with no paths says what happened", async () => {
  const { chat, ui, calls } = setup();
  ui.select.value = "official-open";
  assert.equal(await chat.drop([]), false);
  assert.equal(ui.status.textContent, "I could not read what you dropped. Drop a .docx, .pdf or .txt file.");
  assert.equal(await chat.drop(undefined), false);
  assert.match(ui.status.textContent, /could not read what you dropped/);
  assert.equal(calls.attach.length, 0);
});

test("two files dropped at once: one line that stays, and nothing is read", async () => {
  const { chat, ui, calls } = setup();
  ui.select.value = "official-open";
  assert.equal(await chat.drop(["/tmp/a.docx", "/tmp/b.docx"]), false);
  assert.equal(ui.status.textContent, "Drop one document at a time.");
  assert.equal(calls.attach.length, 0);
  assert.equal(calls.send.length, 0);
});

test("a file that throws on read says why and frees the chat", async () => {
  let n = 0;
  const { chat, ui, calls } = setup({ attach: async () => { if (n++ === 0) throw new Error("the file was moved"); return { ok: true, name: "b.txt", text: "Made-up." }; } });
  ui.select.value = "official-open";
  assert.equal(await chat.drop(["/tmp/a.txt"]), false);
  assert.match(ui.status.textContent, /the file was moved/);
  assert.equal(calls.send.length, 0);
  assert.equal(chat.state().busy, false);
  assert.equal(await chat.drop(["/tmp/b.txt"]), true, "the next drop is not refused");
});

test("a file being read says so at once, and typing waits without losing the text", async () => {
  const { gate, release } = held();
  const { chat, ui, calls } = setup({ attach: async () => { await gate; return { ok: true, name: "minutes.docx", text: "Made-up." }; } });
  ui.select.value = "official-open";
  const dropping = chat.drop(["/Users/test/Desktop/minutes.docx"]);
  assert.equal(ui.status.textContent, "Reading minutes.docx…");
  assert.equal(chat.state().busy, true);
  ui.input.value = "hello";
  assert.equal(await chat.ask(), false);
  assert.equal(ui.input.value, "hello", "the typed text is kept");
  assert.equal(ui.status.textContent, "Reading minutes.docx…");
  release();
  assert.equal(await dropping, true);
  assert.equal(calls.send.length, 1);
  assert.equal(chat.state().busy, false);
});

test("a level picked while the file is read is used when the read ends", async () => {
  const { gate, release } = held();
  const { chat, ui, calls } = setup({ attach: async () => { await gate; return { ok: true, name: "minutes.docx", text: "Made-up." }; } });
  const dropping = chat.drop(["/tmp/minutes.docx"]);
  ui.select.value = "official-open";
  assert.equal(await chat.classificationChanged(), false);
  assert.equal(ui.status.textContent, "Reading minutes.docx…", "the read is still shown");
  release();
  assert.equal(await dropping, true);
  assert.equal(calls.send.length, 1);
  assert.equal(calls.send[0].c, "official-open");
});

test("a second drop while a file is read is told to wait, and the line outlasts the first drop", async () => {
  const { gate, release } = held();
  const { chat, ui, calls } = setup({ attach: async () => { await gate; return { ok: true, name: "minutes.docx", text: "Made-up." }; } });
  ui.select.value = "official-open";
  const first = chat.drop(["/tmp/minutes.docx"]);
  assert.equal(await chat.drop(["/tmp/other.docx"]), false);
  assert.match(ui.status.textContent, new RegExp(WAIT_DROP));
  release();
  assert.equal(await first, true);
  assert.equal(ui.status.textContent, WAIT_DROP, "still there once the first drop has finished");
  assert.equal(calls.attach.length, 1);
});

test("the wait line joins the first drop's own line", async () => {
  const { gate, release } = held();
  const { chat, ui } = setup({ attach: async () => { await gate; return { ok: true, name: "minutes.docx", text: "Made-up." }; } });
  const first = chat.drop(["/tmp/minutes.docx"]); // no level: the file waits for one
  await chat.drop(["/tmp/other.docx"]);
  release();
  assert.equal(await first, false);
  assert.equal(ui.status.textContent, `Ready to summarise minutes.docx. Choose a classification and I will send it. ${WAIT_DROP}`);
});

test("a drop while a reply runs is told to wait, and the line lasts after the reply", async () => {
  const { gate, release } = held();
  const { chat, ui, calls } = setup({ send: async (c, m, on) => { await gate; on("Done."); return { ok: true }; } });
  ui.select.value = "official-open";
  ui.input.value = "hi";
  const reply = chat.ask();
  assert.equal(await chat.drop(["/tmp/minutes.docx"]), false);
  assert.equal(ui.status.textContent, WAIT_DROP);
  release();
  await reply;
  assert.equal(ui.status.textContent, WAIT_DROP);
  assert.equal(calls.attach.length, 0);
});

test("a level picked while the document itself is being sent says nothing", async () => {
  const { gate, release } = held();
  const { chat, ui } = setup({ send: async (c, m, on) => { await gate; on("Summary."); return { ok: true }; } });
  assert.equal(await chat.drop(["/tmp/minutes.docx"]), false); // waits for a level
  ui.select.value = "official-open";
  const sending = chat.classificationChanged();
  ui.select.value = "personal";
  assert.equal(await chat.classificationChanged(), false);
  assert.equal(ui.status.textContent, "", "no document is waiting: it is the one being sent");
  release();
  assert.equal(await sending, true);
  assert.equal(ui.status.textContent, "");
});

test("a level picked while a reply runs and a document waits is kept, and the document goes at it when the reply ends", async () => {
  const { gate, release } = held();
  let n = 0;
  const levels = [];
  // 1: the document's own send fails (it waits). 2: a typed reply, held. 3: the document again.
  const { chat, ui } = setup({ send: async (c, m, on) => { levels.push(c); n++; if (n === 1) return { ok: false, error: { message: "Could not send." } }; if (n === 2) await gate; on("Summary."); return { ok: true }; } });
  ui.select.value = "official-open";
  assert.equal(await chat.drop(["/tmp/minutes.docx"]), false);
  assert.equal(chat.state().pendingDoc, true);
  ui.input.value = "hi";
  const reply = chat.ask();
  ui.select.value = "personal";
  assert.equal(await chat.classificationChanged(), false);
  assert.equal(ui.select.value, "personal", "the officer's choice is never lowered");
  assert.match(ui.status.textContent, new RegExp(WAIT_LEVEL));
  release();
  await reply;
  assert.deepEqual(levels, ["official-open", "official-open", "personal"], "the reply went at the old level, the waiting document at the chosen one");
  assert.equal(chat.state().pendingDoc, false);
  assert.equal(ui.select.value, "personal");
});

test("a level raised while a reply runs and a document waits: the next typed message goes at it, even if the document's send fails", async () => {
  const { gate, release } = held();
  let n = 0;
  const levels = [];
  const { chat, ui } = setup({ send: async (c, m, on) => { levels.push(c); n++; if (n === 1 || n === 3) return { ok: false, error: { message: "Could not send." } }; if (n === 2) await gate; on("Ok."); return { ok: true }; } });
  ui.select.value = "synthetic";
  assert.equal(await chat.drop(["/tmp/minutes.docx"]), false);
  ui.input.value = "hi";
  const reply = chat.ask();
  ui.select.value = "personal";
  await chat.classificationChanged();
  release();
  await reply; // the waiting document goes at personal and fails: it still waits, with a line
  assert.equal(chat.state().pendingDoc, true);
  assert.notEqual(ui.status.textContent, "", "a waiting document is never silent");
  ui.input.value = "my personal note";
  await chat.ask();
  assert.equal(levels[levels.length - 1], "personal", "text marked personal is never sent as made-up");
});

test("a level picked while a to-do is saved and a document waits: the document goes at it when the save ends", async () => {
  const { gate, release } = held();
  const t = todos({ reply: async () => { await gate; return { added: 1 }; } });
  assert.equal(await t.chat.drop(["/tmp/minutes.docx"]), false); // no level: the document waits
  t.ui.select.value = "official-open";
  await t.say("send the made-up return tomorrow 3pm");
  const adding = t.press("Add");
  t.ui.select.value = "personal";
  assert.equal(await t.chat.classificationChanged(), false);
  assert.equal(t.ui.select.value, "personal");
  release();
  await adding;
  for (let i = 0; i < 5; i++) await tick();
  assert.deepEqual(t.calls.send, ["personal"], "the document went, at the chosen level");
  assert.equal(t.chat.state().pendingDoc, false);
});

const DOC_HELD = "The waiting document has not gone. Choose a level again, or drop it again, to send it.";

test("a to-do save that fails keeps its error, and the waiting document does not go over it", async () => {
  const { gate, release } = held();
  const t = todos({ reply: async () => { await gate; throw new Error("down"); } });
  assert.equal(await t.chat.drop(["/tmp/minutes.docx"]), false);
  t.ui.select.value = "official-open";
  await t.say("send the made-up return tomorrow 3pm");
  const adding = t.press("Add");
  t.ui.select.value = "personal";
  await t.chat.classificationChanged();
  release();
  await adding;
  for (let i = 0; i < 5; i++) await tick();
  assert.match(t.ui.status.textContent, /Could not add that\. Try again\./, "the error stays on screen");
  assert.ok(t.ui.status.textContent.includes(DOC_HELD), "and it says how to send the document");
  assert.deepEqual(t.calls.send, [], "the document did not go");
  assert.equal(t.chat.state().pendingDoc, true);
});

test("a reply that fails keeps its error, and the waiting document does not go over it", async () => {
  const { gate, release } = held();
  let n = 0;
  const { chat, ui, calls } = setup({ send: async (c, m, on) => { n++; if (n === 1) return { ok: false, error: { message: "Could not send." } }; await gate; return { ok: false, error: { message: "REPLY FAILED" } }; } });
  ui.select.value = "official-open";
  await chat.drop(["/tmp/minutes.docx"]);
  ui.input.value = "hi";
  const reply = chat.ask();
  ui.select.value = "personal";
  await chat.classificationChanged();
  release();
  await reply;
  assert.match(ui.status.textContent, /REPLY FAILED/);
  assert.ok(ui.status.textContent.includes(DOC_HELD));
  assert.equal(calls.send.length, 2, "the document did not go again");
  assert.equal(ui.status.textContent.includes(WAIT_LEVEL), false, "it no longer says the document goes");
});

test("after a failed reply the line is true: choosing a level again does send the waiting document", async () => {
  const { gate, release } = held();
  let n = 0;
  const { chat, ui, calls } = setup({ send: async (c, m, on) => { n++; if (n === 1) return { ok: false, error: { message: "Could not send." } }; if (n === 2) { await gate; return { ok: false, error: { message: "REPLY FAILED" } }; } on("Ok."); return { ok: true }; } });
  ui.select.value = "official-open";
  await chat.drop(["/tmp/minutes.docx"]);
  ui.input.value = "hi";
  const reply = chat.ask();
  ui.select.value = "personal";
  await chat.classificationChanged();
  release();
  await reply;
  assert.ok(ui.status.textContent.includes("Choose a level again"), "the line says a level choice sends it");
  assert.equal(calls.send.length, 2);
  ui.select.value = "official-open";
  await chat.classificationChanged();
  assert.equal(calls.send.length, 3, "the level choice sent the document, as the line says");
  assert.equal(chat.state().pendingDoc, false);
});

test("a reply that succeeds clears the box before the waiting document goes, so what is typed meanwhile stays", async () => {
  const { gate, release } = held();
  const { gate: docGate, release: docRelease } = held();
  let n = 0;
  const { chat, ui } = setup({ send: async (c, m, on) => { n++; if (n === 1) return { ok: false, error: { message: "Could not send." } }; if (n === 2) await gate; if (n === 3) await docGate; on("Ok."); return { ok: true }; } });
  ui.select.value = "official-open";
  await chat.drop(["/tmp/minutes.docx"]);
  ui.input.value = "my question";
  const reply = chat.ask();
  ui.select.value = "personal";
  await chat.classificationChanged();
  release();
  for (let i = 0; i < 5; i++) await tick();
  assert.equal(ui.input.value, "", "the box is cleared when the reply has gone");
  ui.input.value = "typed next"; // while the document is being sent
  docRelease();
  await reply;
  assert.equal(ui.input.value, "typed next");
});

function running({ ok = true, send } = {}) {
  const { gate, release } = held();
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  const sent = [];
  const api = {
    expand() {},
    tasks: async () => [{ id: "tsk_s", version: 1, name: "Send report", inputs: [] }],
    send: send || (async (c, m, on) => { sent.push(c); on("Ok."); return { ok: true }; }),
    attach: async () => ({ ok: true, name: "minutes.docx", text: "Made-up." }),
    replay: async () => { await gate; return ok ? { ok: true } : { ok: false, started: false, message: "RUN FAILED" }; },
  };
  const chat = createChat(fakeDoc, api, ui, { now: () => NOW });
  const say = async (t) => { ui.input.value = t; return chat.ask(); };
  return { chat, ui, sent, say, release };
}

test("a task run that ends sends the waiting document at the chosen level", async () => {
  const t = running();
  await t.chat.drop(["/tmp/minutes.docx"]); // no level: it waits
  t.ui.select.value = "official-open";
  await t.say("run Send report");
  await t.say("yes");
  const started = t.say("Test Officer");
  t.ui.select.value = "personal";
  await t.chat.classificationChanged();
  t.release();
  await started;
  for (let i = 0; i < 5; i++) await tick();
  assert.deepEqual(t.sent, ["personal"]);
  assert.equal(t.chat.state().pendingDoc, false);
});

test("a 'drop the file again' line from an earlier reply does not come back when a task run sends the waiting document", async () => {
  const { gate, release } = held();
  let n = 0;
  const t = running({ send: async (c, m, on) => { n++; if (n === 1) return { ok: false, error: { message: "Could not send." } }; if (n === 2) await gate; on("Ok."); return { ok: true }; } });
  t.ui.select.value = "official-open";
  await t.chat.drop(["/tmp/minutes.docx"]); // the send fails: the document waits
  t.ui.input.value = "hi";
  const reply = t.chat.ask();
  await tick();
  assert.equal(await t.chat.drop(["/tmp/other.docx"]), false); // refused while the reply runs: told to drop it again
  release();
  await reply;
  assert.equal(t.chat.state().pendingDoc, true, "the document still waits");
  await t.say("run Send report");
  await t.say("yes");
  const started = t.say("Test Officer");
  t.ui.select.value = "personal";
  await t.chat.classificationChanged();
  t.release();
  await started;
  for (let i = 0; i < 5; i++) await tick();
  assert.equal(t.chat.state().pendingDoc, false, "the waiting document went when the run finished");
  assert.ok(!t.ui.status.textContent.includes(WAIT_DROP), `no drop was refused in this run: ${t.ui.status.textContent}`);
});

test("a task run that fails does not send the waiting document over it, and says how to send it", async () => {
  const t = running({ ok: false });
  await t.chat.drop(["/tmp/minutes.docx"]);
  t.ui.select.value = "official-open";
  await t.say("run Send report");
  await t.say("yes");
  const started = t.say("Test Officer");
  t.ui.select.value = "personal";
  await t.chat.classificationChanged();
  t.release();
  await started;
  for (let i = 0; i < 5; i++) await tick();
  assert.deepEqual(t.sent, []);
  assert.ok(t.ui.status.textContent.includes(DOC_HELD));
  assert.equal(t.chat.state().pendingDoc, true);
});

test("a drop refused while a to-do is saved does not come back after the next drop", async () => {
  const { gate, release } = held();
  const t = todos({ reply: async () => { await gate; return { added: 1 }; } });
  t.ui.select.value = "official-open";
  await t.say("send the made-up return tomorrow 3pm");
  const adding = t.press("Add");
  assert.equal(await t.chat.drop(["/tmp/minutes.docx"]), false);
  assert.match(t.ui.status.textContent, new RegExp(WAIT_DROP));
  release();
  await adding;
  assert.doesNotMatch(t.ui.status.textContent, /Wait until/, "nothing is running now");
  assert.equal(await t.chat.drop(["/tmp/minutes.docx"]), true);
  assert.doesNotMatch(t.ui.status.textContent, /Wait until/, "and it does not return after the next drop");
});

test("a level chosen while the waiting document is sent, and that send fails, is not lost: the line says how to send it", async () => {
  const { gate, release } = held();
  const { chat, ui, calls } = setup({ send: async (c, m, on) => { if (c === "secret") { await gate; return above; } on("Summary."); return { ok: true }; } });
  assert.equal(await chat.drop(["/tmp/minutes.docx"]), false); // no level: it waits
  ui.select.value = "secret";
  const sending = chat.classificationChanged();
  ui.select.value = "official-open"; // lowered while that send is held
  assert.equal(await chat.classificationChanged(), false);
  release();
  await sending;
  assert.deepEqual(calls.send.map((s) => s.c), ["secret"], "nothing goes over the failure");
  assert.equal(chat.state().pendingDoc, true);
  assert.ok(ui.status.textContent.includes(DOC_HELD), "the officer is told the document has not gone and how to send it");
});

test("a drop refused during a reply keeps its line when the waiting document then goes", async () => {
  const { gate, release } = held();
  let n = 0;
  const { chat, ui, calls } = setup({ send: async (c, m, on) => { n++; if (n === 1) return { ok: false, error: { message: "Could not send." } }; if (n === 2) await gate; on("Ok."); return { ok: true }; } });
  ui.select.value = "official-open";
  await chat.drop(["/tmp/minutes.docx"]); // the send fails: it waits
  ui.input.value = "hi";
  const reply = chat.ask();
  ui.select.value = "personal";
  await chat.classificationChanged(); // kept while the reply runs
  assert.equal(await chat.drop(["/tmp/other.docx"]), false);
  release();
  await reply;
  assert.equal(calls.send.length, 3, "the waiting document went after the reply");
  assert.equal(calls.attach.length, 1, "the refused file was never read");
  assert.ok(ui.status.textContent.includes(WAIT_DROP), "and the screen still says to drop the refused file again");
});

test("a 'drop the file again' line from an earlier reply does not come back when a to-do add sends the waiting document", async () => {
  const { gate, release } = held();
  const { gate: addGate, release: addRelease } = held();
  let n = 0;
  const t = todos({
    send: async (c, m, on) => { n++; if (n === 1) return { ok: false, error: { message: "Could not send." } }; if (n === 2) await gate; on("Ok."); return { ok: true }; },
    reply: async () => { await addGate; return { added: 1 }; },
  });
  const { chat, ui } = t;
  ui.select.value = "official-open";
  await chat.drop(["/tmp/minutes.docx"]); // the send fails: the document waits
  ui.input.value = "hi";
  const reply = chat.ask();
  await tick();
  assert.equal(await chat.drop(["/tmp/other.docx"]), false); // refused while the reply runs: told to drop it again
  release();
  await reply;
  assert.equal(chat.state().pendingDoc, true, "the document still waits");
  await t.say("remind me Friday to send the return");
  const adding = t.press("Add"); // a to-do add runs...
  await tick();
  ui.select.value = "restricted";
  await chat.classificationChanged(); // ...and the officer picks a level meanwhile
  addRelease();
  await adding;
  await tick();
  assert.equal(chat.state().pendingDoc, false, "the waiting document went when the add finished");
  assert.ok(!ui.status.textContent.includes(WAIT_DROP), `no drop was refused in this run: ${ui.status.textContent}`);
});

test("a drop that lands while a typed message looks up tasks: the typed message is told to wait, not swallowed", async () => {
  const { gate, release } = held();
  const { gate: readGate, release: readRelease } = held();
  const { chat, ui, calls } = setup({ tasks: async () => { await gate; return []; }, attach: async () => { await readGate; return { ok: true, name: "minutes.docx", text: "Made-up." }; } });
  ui.select.value = "official-open";
  ui.input.value = "Draft a note to Test Person";
  const asking = chat.ask();
  const dropping = chat.drop(["/tmp/minutes.docx"]); // lands while tasks are looked up
  release();
  assert.equal(await asking, false);
  assert.equal(ui.input.value, "Draft a note to Test Person", "the typed text is still in the box");
  assert.ok(ui.status.textContent.length > 0, "and the window says why it did not go");
  readRelease();
  await dropping;
  assert.equal(calls.send.length, 1, "only the document went");
  assert.ok(/wait|finished/i.test(ui.status.textContent), "the wait line is still showing after the read");
});

test("a new drop clears a document still waiting", async () => {
  let n = 0;
  const { chat, ui } = setup({ attach: async () => (n++ === 0 ? { ok: true, name: "a.docx", text: "Made-up." } : { ok: false, message: "I can read .docx, .pdf and .txt files." }) });
  assert.equal(await chat.drop(["/tmp/a.docx"]), false);
  assert.equal(chat.state().pendingDoc, true);
  assert.equal(await chat.drop(["/tmp/b.xlsx"]), false);
  assert.equal(chat.state().pendingDoc, false, "the old document is not sent when a level is chosen");
  assert.equal(ui.status.textContent, "I can read .docx, .pdf and .txt files.");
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

function todos({ reply, card, savedCard, send, attach } = {}) {
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  const calls = { send: [], add: [], added: 0 };
  const sent = [];
  const api = {
    expand() {},
    tasks: async () => [],
    send: send || (async (c, m, on) => { calls.send.push(c); sent.push(m.at(-1).content); on("Sure."); return { ok: true }; }),
    attach: attach || (async () => ({ ok: true, name: "minutes.docx", text: "Made-up." })),
    todoAdd: async (todo) => { calls.add.push({ ...todo }); return reply ? reply(todo, calls.add.length) : { added: calls.add.length }; },
  };
  const chat = createChat(fakeDoc, api, ui, { now: () => NOW, onTodoAdded: () => { calls.added++; }, ...(card ? { card, savedCard } : {}) });
  const say = async (t) => { ui.input.value = t; return chat.ask(); };
  const nodes = () => all(ui.log);
  const button = (label) => nodes().find((n) => n.tag === "button" && n.textContent === label);
  const press = async (label) => { const b = button(label); assert.ok(b, `a ${label} button`); b.click(); await tick(); };
  const field = (label) => nodes().find((n) => n.attrs["aria-label"] === label);
  const log = () => ui.log.children.map((c) => c.textContent).join("\n");
  return { chat, ui, calls, sent, say, button, press, field, log };
}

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

test("'remind me to test in 2 minutes' shows the resolved clock time, then adds that whole-second time (#288)", async () => {
  const t = todos();
  await t.say("remind me to test in 2 minutes");
  assert.ok(t.log().includes("Thu 3 Dec, 10:02 am"), t.log());
  assert.equal(t.field("To-do title").value, "test");
  assert.equal(t.calls.add.length, 0);
  await t.press("Add");
  assert.deepEqual(t.calls.add[0], { title: "test", dueAt: at(2026, 11, 3, 10, 2), classification: "", allowDuplicate: false });
  assert.ok(Number.isInteger(t.calls.add[0].dueAt));
  assert.equal(t.calls.send.length, 0, "no model call");
});

test("'test reminder in 2 minutes' is a to-do, not chat (#288)", async () => {
  const t = todos();
  await t.say("test reminder in 2 minutes");
  assert.ok(t.log().includes("Thu 3 Dec, 10:02 am"), t.log());
  assert.equal(t.field("To-do title").value, "test reminder");
  assert.equal(t.calls.send.length, 0);
});

test("a bare 'in 20 minutes' answers 'When?'; 'in a bit' asks again (#288)", async () => {
  const t = todos();
  await t.say("remind me to water the plants");
  await t.say("in a bit");
  assert.match(t.log(), /exact time/);
  assert.ok(t.field("Day"), "still asking");
  await t.say("in 20 minutes");
  assert.ok(t.log().includes("Thu 3 Dec, 10:20 am"), t.log());
  await t.say("yes");
  assert.equal(t.calls.add[0].dueAt, at(2026, 11, 3, 10, 20));
  assert.equal(t.calls.send.length, 0);
});

test("a card left open past its time is not saved; it asks 'When?' again (#288)", async () => {
  let clock = NOW;
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  const adds = [];
  const api = { expand() {}, tasks: async () => [], send: async () => ({ ok: true }), todoAdd: async (x) => { adds.push(x); return { added: 1 }; } };
  const chat = createChat(fakeDoc, api, ui, { now: () => clock });
  ui.input.value = "remind me to test in 2 minutes";
  await chat.ask();
  clock = new Date(2026, 11, 3, 10, 3); // three minutes on
  const add = all(ui.log).find((n) => n.tag === "button" && n.textContent === "Add");
  add.click();
  await tick();
  assert.equal(adds.length, 0, "nothing saved with a time that has passed");
  const text = ui.log.children.map((c) => c.textContent).join("\n");
  assert.match(text, /That time has passed/);
  assert.match(text, /When\?/);
  assert.ok(all(ui.log).find((n) => n.attrs["aria-label"] === "Day"));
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

// #170: a reply may suggest one to-do. It shows as a line of text, the list refreshes, and nothing is added,
// accepted or run from here.
function suggesting(proposed, tasks = []) {
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  ui.select.value = "synthetic";
  const calls = { send: [], add: 0, replay: 0, refreshed: 0 };
  const api = {
    expand() {},
    tasks: async () => tasks,
    send: async (c, m, on) => { calls.send.push(m.at(-1).content); on("Sure. "); return { ok: true, proposed }; },
    todoAdd: async () => { calls.add++; return { added: 1 }; },
    replay: async () => { calls.replay++; return { ok: true }; },
  };
  const chat = createChat(fakeDoc, api, ui, { onTodoAdded: () => { calls.refreshed++; } });
  const say = async (t) => { ui.input.value = t; return chat.ask(); };
  const lines = () => ui.log.children.map((c) => [c.attrs["data-role"], c.textContent]);
  return { chat, ui, calls, say, lines };
}

test("a reply with a suggested to-do shows it as a line, refreshes the list once, and adds and runs nothing", async () => {
  const t = suggesting({ id: 3, title: "Book the made-up venue" });
  await t.say("Help me plan the made-up offsite");
  assert.deepEqual(t.lines(), [
    ["user", "Help me plan the made-up offsite"],
    ["assistant", "Sure. "],
    ["assistant", "Suggested a to-do: Book the made-up venue. Accept it in your list if you want it."],
  ]);
  assert.equal(t.calls.refreshed, 1);
  assert.equal(t.calls.add, 0);
  assert.equal(t.calls.replay, 0);
  assert.equal(t.chat.state().lastRequest.proposed, "Book the made-up venue");
});

test("a title is only ever shown as text", async () => {
  const t = suggesting({ id: 4, title: "<img src=x onerror=alert(1)>" });
  await t.say("hello");
  assert.equal(t.lines()[2][1], "Suggested a to-do: <img src=x onerror=alert(1)>. Accept it in your list if you want it.");
});

test("no suggestion shows no line and does not refresh the list", async () => {
  for (const proposed of [null, undefined, "x", { id: 1 }]) {
    const t = suggesting(proposed);
    await t.say("hello");
    assert.equal(t.lines().length, 2, String(proposed));
    assert.equal(t.calls.refreshed, 0);
    assert.equal(t.chat.state().lastRequest.proposed, undefined);
  }
});

test("a reply that offers to run a saved task cannot start it: the officer's yes goes to chat, never to replay", async () => {
  const tasks = [{ id: "tsk_s", version: 1, name: "Send report", inputs: [] }];
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  ui.select.value = "synthetic";
  const sent = [];
  let replays = 0;
  const api = {
    expand() {},
    tasks: async () => tasks,
    send: async (c, m, on) => {
      sent.push(m.at(-1).content);
      on(sent.length === 1 ? 'I have a saved task called "Send report". Run it? Say yes or no.' : "OK.");
      return { ok: true, proposed: null };
    },
    replay: async () => { replays++; return { ok: true }; },
  };
  const chat = createChat(fakeDoc, api, ui);
  ui.input.value = "What should I do next?";
  await chat.ask();
  ui.input.value = "yes";
  await chat.ask();
  assert.deepEqual(sent, ["What should I do next?", "yes"]);
  assert.equal(replays, 0);
});

test("send maps chat_send's result: a suggestion, none, or nothing at all", async () => {
  const run = async (result) => tauriApi(async () => result, class { })  .send("synthetic", [{ role: "user", content: "x" }], () => {});
  assert.deepEqual(await run({ proposed: { id: 3, title: "x" } }), { ok: true, proposed: { id: 3, title: "x" } });
  assert.deepEqual(await run({ proposed: null }), { ok: true, proposed: null });
  assert.deepEqual(await run(undefined), { ok: true, proposed: null });
  assert.deepEqual(await run({ proposed: "x" }), { ok: true, proposed: null });
});

// ---- the pending card survives a rebuilt main window (#253, decision 0018) ----

/** A fake card store, like the Rust slot: `sets` records every call, `now()` is what a rebuilt window would read. */
function slot() {
  const sets = [];
  let held = null;
  return { sets, set: (c) => { sets.push(c); held = c; }, now: () => JSON.parse(JSON.stringify(held)) };
}

test("the live check: 'tomorrow 3pm' saves a title card with its date, and a new window asks again", async () => {
  const store = slot();
  const a = todos({ card: store });
  await a.say("tomorrow 3pm");
  const saved = store.now();
  assert.equal(saved.kind, "todo_title");
  assert.equal(saved.due, at(2026, 11, 4, 15, 0));
  assert.equal(saved.dated, true);
  // The window is rebuilt: a fresh chat, given what the slot holds.
  const b = todos({ card: slot(), savedCard: saved });
  assert.match(b.log(), /What should I remind you about\?/);
  assert.equal(b.chat.state().flow, "todo_title");
  await b.say("file the made-up claim");
  assert.equal(b.field("To-do title").value, "file the made-up claim");
  assert.ok(b.log().includes("Fri 4 Dec, 3:00 pm"), b.log());
  await b.press("Add");
  assert.equal(b.calls.add.length, 1);
  assert.equal(b.calls.add[0].title, "file the made-up claim");
  assert.equal(b.calls.add[0].dueAt, at(2026, 11, 4, 15, 0));
  assert.equal(b.calls.added, 1);
});

test("adding clears the saved card", async () => {
  const store = slot();
  const t = todos({ card: store });
  await t.say("remind me to file the made-up claim");
  await t.press("No date");
  assert.equal(store.now().kind, "todo_confirm");
  await t.press("Add");
  assert.equal(store.now(), null);
});

test("a confirm card saves the edited title as it is typed, and a new window shows it with 'Ask chat instead'", async () => {
  const store = slot();
  const t = todos({ card: store });
  await t.say("file the made-up claim tomorrow 3pm");
  assert.equal(store.now().kind, "todo_confirm");
  assert.equal(store.now().typed, "file the made-up claim tomorrow 3pm");
  t.field("To-do title").value = "file the made-up claim today";
  t.field("To-do title").on.input();
  assert.equal(store.now().title, "file the made-up claim today");
  const b = todos({ card: slot(), savedCard: store.now() });
  assert.equal(b.field("To-do title").value, "file the made-up claim today");
  assert.ok(b.button("Ask chat instead"), "the typed line came back too");
  assert.ok(b.log().includes("Fri 4 Dec, 3:00 pm"), b.log());
});

test("the 'remind me' path saves a confirm card with no typed line", async () => {
  const store = slot();
  const t = todos({ card: store });
  await t.say("remind me to file the made-up claim");
  await t.press("No date");
  assert.deepEqual(store.now(), { kind: "todo_confirm", title: "file the made-up claim", due: null, dated: true, typed: null });
  const b = todos({ card: slot(), savedCard: store.now() });
  assert.equal(b.field("To-do title").value, "file the made-up claim");
  assert.equal(b.button("Ask chat instead"), undefined);
});

test("a date question comes back as a date question", async () => {
  const store = slot();
  const t = todos({ card: store });
  await t.say("remind me");
  await t.say("water the made-up plants");
  assert.equal(store.now().kind, "todo_when");
  const b = todos({ card: slot(), savedCard: store.now() });
  assert.match(b.log(), /When\?/);
  assert.ok(b.field("Day"));
});

test("a duplicate question comes back", async () => {
  const store = slot();
  const t = todos({ card: store, reply: () => ({ duplicate: true }) });
  await t.say("remind me to water the plants");
  await t.press("No date");
  await t.press("Add");
  assert.equal(store.now().kind, "todo_duplicate");
  const b = todos({ card: slot(), savedCard: store.now() });
  assert.ok(b.button("Add anyway"));
  assert.match(b.log(), /You already have this/);
});

test("cancel saves null", async () => {
  const store = slot();
  const t = todos({ card: store });
  await t.say("remind me to water the plants");
  await t.press("Cancel");
  assert.equal(store.now(), null);
});

test("a restored card sends nothing and leaves the chat history alone", async () => {
  const b = todos({ card: slot(), savedCard: { kind: "todo_title", title: "", due: null, dated: false, typed: null } });
  assert.deepEqual(b.chat.state().messages, []);
  assert.equal(b.calls.send.length, 0);
});

test("a bad saved card is ignored", () => {
  for (const savedCard of [null, undefined, "todo_title", { kind: "offer_task", title: "x" }, { kind: "todo_title", title: 5 }]) {
    const b = todos({ card: slot(), savedCard });
    assert.equal(b.chat.state().flow, null, JSON.stringify(savedCard));
  }
});

test("streamed chunks save the card at most once", async () => {
  const store = slot();
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  ui.select.value = "synthetic";
  const api = { expand() {}, tasks: async () => [], send: async (c, m, on) => { on("a"); on("b"); on("c"); return { ok: true }; } };
  const chat = createChat(fakeDoc, api, ui, { card: store });
  ui.input.value = "What should I do next?";
  await chat.ask();
  assert.ok(store.sets.length <= 1, `${store.sets.length} saves`);
});

test("with no card store nothing is saved or called", async () => {
  const t = todos();
  await t.say("remind me to water the plants");
  await t.press("Cancel");
  assert.equal(t.chat.state().flow, null);
});

test("bootOpts: the officer page asks for nothing; the main page reads the saved card once", async () => {
  const calls = [];
  const invoke = async (name, args) => { calls.push([name, args]); return name === "card_get" ? { kind: "todo_title", title: "", due: null, dated: false, typed: null } : undefined; };
  assert.deepEqual(await bootOpts({ body: { dataset: {} } }, invoke), {});
  assert.deepEqual(await bootOpts({ body: {} }, invoke), {});
  assert.deepEqual(calls, []);
  const main = await bootOpts({ body: { dataset: { window: "main" } } }, invoke);
  assert.deepEqual(calls, [["card_get", undefined]]);
  assert.equal(main.savedCard.kind, "todo_title");
  await main.card.set(null);
  assert.deepEqual(calls[1], ["card_set", { card: null }]);
});

test("bootOpts: a card that cannot be read is no card", async () => {
  const main = await bootOpts({ body: { dataset: { window: "main" } } }, async () => { throw new Error("no"); });
  assert.equal(main.savedCard, null);
  assert.equal(typeof main.card.set, "function");
});

// ---- the thinking orb (#269) ----

/** A fake orb factory that records what chat does with each orb. */
function orbs() {
  const made = [];
  const factory = (state, size) => {
    const orb = { state, size, el: new Node("canvas"), on: false, starts: 0, stops: 0, start() { this.on = true; this.starts++; }, stop() { this.on = false; this.stops++; } };
    orb.el.remove = () => { orb.removed = true; };
    made.push(orb);
    return orb;
  };
  return { made, factory };
}

function withOrb(send, factory) {
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  const api = { expand() {}, send: async (c, m, on) => send(on, ui), attach: async () => ({ ok: true, name: "x", text: "x" }) };
  const chat = createChat(fakeDoc, api, ui, factory ? { orb: factory } : {});
  ui.select.value = "synthetic";
  return { chat, ui };
}

test("the 64 px working orb is in the empty reply and running while a reply is pending, and stops on the first text", async () => {
  const { made, factory } = orbs();
  let release;
  const gate = new Promise((r) => { release = r; });
  const seen = [];
  const { chat, ui } = withOrb(async (on) => {
    const reply = () => ui.log.children[ui.log.children.length - 1];
    seen.push(["pending", made[0].on, reply().children.includes(made[0].el), "data-pending" in reply().attrs]);
    await gate;
    on("Dear ");
    seen.push(["first text", made[0].on]);
    on("colleague.");
    return { ok: true };
  }, factory);
  ui.input.value = "Draft a note";
  const turn = chat.ask();
  await tick();
  release();
  assert.equal(await turn, true);
  assert.deepEqual([made.length, made[0].state, made[0].size], [1, "working", 64]);
  assert.deepEqual(seen, [["pending", true, true, true], ["first text", false]]);
  assert.equal(made[0].starts, 1);
  assert.equal(made[0].on, false);
  assert.equal(ui.log.children[1].textContent, "Dear colleague.");
});

test("the log is scrolled to the bottom again after the orb is added, so the orb is not cut off", async () => {
  const { made, factory } = orbs();
  let release;
  const gate = new Promise((r) => { release = r; });
  const { chat, ui } = withOrb(async () => { await gate; return { ok: true }; }, factory);
  // scrollHeight grows by the orb's 64 px once its canvas is in the log
  Object.defineProperty(ui.log, "scrollHeight", { get() { return 1000 + (made.length && !made[0].removed ? 64 : 0); } });
  ui.input.value = "hello";
  const turn = chat.ask();
  await tick();
  assert.equal(ui.log.scrollTop, 1064);
  release();
  await turn;
});

test("the orb is stopped and taken out of the reply after an error, a throw, and a reply with no text", async () => {
  for (const send of [async () => ({ ok: false, error: { message: "Refused." } }), async () => { throw new Error("down"); }, async () => ({ ok: true })]) {
    const { made, factory } = orbs();
    const { chat, ui } = withOrb(send, factory);
    ui.input.value = "hello";
    await chat.ask();
    assert.equal(made.length, 1);
    assert.deepEqual([made[0].on, made[0].removed], [false, true]);
  }
});

test("the same orb is not rebuilt by a streamed redraw: one orb per turn", async () => {
  const { made, factory } = orbs();
  const { chat, ui } = withOrb(async (on) => { on("a"); on("b"); on("c"); return { ok: true }; }, factory);
  ui.input.value = "one";
  await chat.ask();
  ui.input.value = "two";
  await chat.ask();
  assert.equal(made.length, 2);
  assert.ok(made.every((o) => o.starts === 1 && !o.on));
});

test("a reply never waits on the orb: a factory that throws, or an orb that will not start or stop, changes nothing", async () => {
  const boom = () => { throw new Error("no canvas"); };
  const stuck = () => ({ el: new Node("canvas"), start() { throw new Error("start"); }, stop() { throw new Error("stop"); } });
  for (const factory of [boom, stuck, undefined]) {
    const { chat, ui } = withOrb(async (on) => { on("Fine."); return { ok: true }; }, factory);
    ui.input.value = "hi";
    assert.equal(await chat.ask(), true);
    assert.equal(ui.log.children[1].textContent, "Fine.");
  }
});

test("an orb that will not start leaves no canvas in the reply", async () => {
  const el = new Node("canvas");
  let removed = 0;
  el.remove = () => { removed += 1; };
  const stuck = () => ({ el, start() { throw new Error("start"); }, stop() {} });
  const { chat, ui } = withOrb(async () => ({ ok: true }), stuck);
  ui.input.value = "hi";
  await chat.ask();
  assert.equal(removed, 1, "the canvas was taken out when start threw");
});

// MARK: the morning briefing (#260)

const made = {
  dueToday: [{ item: 1, title: "Send the made-up report", reason: "due today 3pm" }, { item: 2, title: "Call back", reason: "due today 12pm, snoozed twice" }],
  overdue: [{ item: 3, title: "Renew the made-up pass", reason: "due 8 Dec" }],
  nothing: null,
};

function withBriefing(takes) {
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  const sent = [];
  const api = { expand() {}, send: async (c, m, on) => { sent.push(JSON.parse(JSON.stringify(m))); on("ok"); return { ok: true }; }, attach: async () => ({ ok: false }) };
  let taken = 0;
  const briefing = { take: async () => { const v = takes[Math.min(taken, takes.length - 1)]; taken++; return typeof v === "function" ? v() : v; } };
  const chat = createChat(fakeDoc, api, ui, { briefing });
  return { chat, ui, sent, taken: () => taken };
}

test("the briefing shows what is due and what slipped, each with its reason", async () => {
  const { chat, ui } = withBriefing([made]);
  assert.equal(await chat.briefing(), true);
  const [node] = ui.log.children;
  assert.equal(node.attrs["data-kind"], "briefing");
  assert.equal(
    node.textContent,
    "Due today\n• Send the made-up report: due today 3pm\n• Call back: due today 12pm, snoozed twice\nOverdue\n• Renew the made-up pass: due 8 Dec"
  );
});

test("a second open the same day shows nothing more", async () => {
  const { chat, ui } = withBriefing([made, null]);
  await chat.briefing();
  assert.equal(await chat.briefing(), false);
  assert.equal(ui.log.children.length, 1);
});

test("an empty day says exactly Nothing due today", async () => {
  const { chat, ui } = withBriefing([{ dueToday: [], overdue: [], nothing: "Nothing due today" }]);
  await chat.briefing();
  assert.equal(ui.log.children[0].textContent, "Nothing due today");
  assert.equal(briefingText({}), "Nothing due today");
});

test("the briefing is never sent to the model: it is not in the messages of the next send", async () => {
  const { chat, ui, sent } = withBriefing([made]);
  await chat.briefing();
  ui.select.value = "official-open";
  ui.input.value = "What should I do first?";
  await chat.ask();
  const everything = JSON.stringify(sent);
  assert.ok(!everything.includes("made-up report") && !everything.includes("Overdue"), everything);
  assert.equal(chat.state().messages.length, 2);
  assert.equal(chat.state().turns.filter((t) => t.kind === "briefing").length, 1);
});

test("a briefing that arrives during a reply is held until the reply ends, and a failed turn does not eat it", async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  const api = { expand() {}, send: async () => { await gate; return { ok: false, error: { message: "no" } }; }, attach: async () => ({ ok: false }) };
  const chat = createChat(fakeDoc, api, ui, { briefing: { take: async () => made } });
  ui.select.value = "official-open";
  ui.input.value = "Hello";
  const asking = chat.ask();
  assert.equal(await chat.briefing(), true);
  assert.equal(ui.log.children.filter((c) => c.attrs["data-kind"] === "briefing").length, 0, "not drawn mid-reply");
  release();
  await asking;
  assert.equal(chat.state().turns.filter((t) => t.kind === "briefing").length, 1);
});

// A briefing that lands while a to-do add or a task run is in flight is shown when that call ends, on every path.
function briefingDuring(apiPart) {
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  ui.select.value = "synthetic";
  const api = { expand() {}, tasks: async () => [{ id: "tsk_s", version: 1, name: "Send report", inputs: [] }], send: async () => ({ ok: true }), ...apiPart.api(), };
  const chat = createChat(fakeDoc, api, ui, { briefing: { take: async () => made } });
  const say = async (t) => { ui.input.value = t; return chat.ask(); };
  const shown = () => chat.state().turns.filter((t) => t.kind === "briefing").length;
  return { chat, ui, say, shown };
}

for (const [name, outcome] of [["adds", () => ({ added: 1 })], ["is a duplicate", () => ({ duplicate: true })], ["fails", () => { throw new Error("no"); }]]) {
  test(`a briefing held while a to-do add is in flight shows when the add ${name}`, async () => {
    let release;
    const gate = new Promise((r) => { release = r; });
    const t = briefingDuring({ api: () => ({ todoAdd: async () => { await gate; return outcome(); } }) });
    await t.say("send the made-up return tomorrow 3pm");
    const add = [...all(t.ui.log)].find((n) => n.tag === "button" && n.textContent === "Add");
    add.click();
    await tick();
    assert.equal(t.chat.state().busy, true);
    assert.equal(await t.chat.briefing(), true);
    assert.equal(t.shown(), 0, "held while the add is in flight");
    release();
    await tick();
    assert.equal(t.chat.state().busy, false);
    assert.equal(t.shown(), 1, "shown once the add ends");
  });
}

test("a briefing held while a task runs shows when the run ends", async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const t = briefingDuring({ api: () => ({ replay: async () => { await gate; return { ok: true }; } }) });
  await t.say("run Send report");
  await t.say("yes");
  const running = t.say("Dana");
  await tick();
  assert.equal(t.chat.state().busy, true, JSON.stringify(t.chat.state().turns));
  assert.equal(await t.chat.briefing(), true);
  assert.equal(t.shown(), 0);
  release();
  await running;
  assert.equal(t.shown(), 1);
});

test("without a briefing hook (the officer page) nothing is asked and nothing is shown", async () => {
  const { chat, ui } = setup();
  assert.equal(await chat.briefing(), false);
  assert.equal(ui.log.children.length, 0);
});

test("a briefing that cannot be read is no briefing", async () => {
  const { chat, ui } = withBriefing([() => { throw new Error("no"); }]);
  assert.equal(await chat.briefing(), false);
  assert.equal(ui.log.children.length, 0);
});

test("bootOpts gives the main page a lazy briefing hook that calls briefing_take only when asked", async () => {
  const calls = [];
  const main = await bootOpts({ body: { dataset: { window: "main" } } }, async (name) => { calls.push(name); return null; });
  assert.deepEqual(calls, ["card_get"]);
  await main.briefing.take();
  assert.deepEqual(calls, ["card_get", "briefing_take"]);
  assert.equal((await bootOpts({ body: { dataset: {} } }, async () => null)).briefing, undefined);
});

test("the briefing code uses no timer, no fetch and no model call of its own", () => {
  const src = fs.readFileSync(path.join(__dirname, "..", "chat.js"), "utf8");
  const a = src.indexOf("The morning briefing (#260)");
  const body = src.slice(a, src.indexOf("function say(", a));
  for (const banned of ["setTimeout", "setInterval", "fetch(", "api.send", "XMLHttpRequest", "requestAnimationFrame"]) assert.ok(!body.includes(banned), banned);
  const boot = src.slice(src.indexOf("The briefing (#260): on load"), src.indexOf('tauri.event.listen("focus-item"'));
  assert.ok(!/setTimeout|setInterval/.test(boot));
});

// ---- a discussion about a feed card (#181) ----

const CARD = { id: 41, title: "A made-up article" };
const banner = (ui) => ui.log.children.filter((c) => c.attrs["data-discuss"] === "true");

test("discuss: starting shows who is discussed and a way out, and sends nothing", () => {
  const { chat, ui, calls } = setup();
  assert.equal(chat.startDiscussion(CARD), true);
  assert.equal(banner(ui).length, 1);
  assert.equal(banner(ui)[0].children[0].textContent, "Discussing: A made-up article");
  assert.equal(banner(ui)[0].children[1].textContent, "Stop discussing");
  assert.equal(calls.send.length + calls.discuss.length, 0);
  assert.equal(chat.state().discussing, 41);
});

test("discuss: a question goes to chat_discuss with the card's id and the talk so far, with no classification chosen", async () => {
  const { chat, ui, calls } = setup();
  chat.startDiscussion(CARD);
  ui.input.value = "What is this about?";
  assert.equal(await chat.ask(), true);
  assert.equal(calls.send.length, 0, "never the ordinary chat");
  assert.deepEqual(calls.discuss, [{ item: 41, m: [{ role: "user", content: "What is this about?" }] }]);
  ui.input.value = "And then?";
  await chat.ask();
  assert.deepEqual(calls.discuss[1].m, [
    { role: "user", content: "What is this about?" }, { role: "assistant", content: "It is about a made-up thing." }, { role: "user", content: "And then?" },
  ]);
  assert.equal(calls.discuss.every((c) => Object.keys(c).sort().join() === "item,m"), true);
});

test("discuss: it starts with no earlier messages, and after Stop discussing the next chat turn carries none of it", async () => {
  const { chat, ui, calls } = setup();
  ui.select.value = "personal";
  ui.input.value = "an ordinary question";
  await chat.ask();
  assert.equal(chat.state().messages.length, 2);
  chat.startDiscussion(CARD);
  assert.deepEqual(chat.state().messages, [], "none of the earlier chat is in the discussion");
  ui.input.value = "what does the article say?";
  await chat.ask();
  assert.deepEqual(calls.discuss[0].m, [{ role: "user", content: "what does the article say?" }]);
  assert.equal(chat.stopDiscussion(), true);
  assert.deepEqual(chat.state().messages, [], "stopping clears the discussion");
  assert.equal(banner(ui).length, 0);
  ui.input.value = "back to ordinary chat";
  await chat.ask();
  assert.deepEqual(calls.send[1].m, [{ role: "user", content: "back to ordinary chat" }], "no article text, no discussion");
  assert.equal(calls.discuss.length, 1);
});

test("discuss: Stop and Discuss pressed mid-reply do nothing", async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const { chat, ui, calls } = setup({ discuss: async (item, m, on) => { on("part"); await gate; return { ok: true, proposed: null }; } });
  chat.startDiscussion(CARD);
  ui.input.value = "slow question";
  const asked = chat.ask();
  await new Promise((r) => setImmediate(r));
  assert.equal(chat.state().busy, true);
  assert.equal(chat.stopDiscussion(), false, "Stop does nothing mid-reply");
  assert.equal(chat.startDiscussion({ id: 42, title: "Another" }), false, "Discuss does nothing mid-reply");
  assert.equal(chat.state().discussing, 41);
  release();
  await asked;
  assert.deepEqual(chat.state().messages, [{ role: "user", content: "slow question" }, { role: "assistant", content: "part" }]);
  assert.equal(calls.discuss.length, 1);
});

test("discuss: Discuss mid-reply of an ordinary chat does nothing, so the chat never carries the article", async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const { chat, ui } = setup({ send: async (c, m, on) => { on("x"); await gate; return { ok: true }; } });
  ui.select.value = "personal";
  ui.input.value = "ordinary";
  const asked = chat.ask();
  await new Promise((r) => setImmediate(r));
  assert.equal(chat.startDiscussion(CARD), false);
  assert.equal(chat.state().discussing, null);
  assert.match(ui.status.textContent, /Wait for the reply to finish first\./, "it says why, not nothing");
  release();
  await asked;
  assert.equal(chat.state().messages.length, 2);
});

test("discuss: a document waiting for a classification is dropped on start and never sent to chat_discuss", async () => {
  const { chat, ui, calls } = setup();
  assert.equal(await chat.drop(["/tmp/minutes.docx"]), false);
  assert.equal(chat.state().pendingDoc, true);
  chat.startDiscussion(CARD);
  assert.equal(chat.state().pendingDoc, false);
  ui.select.value = "personal";
  await chat.classificationChanged();
  assert.equal(calls.send.length + calls.discuss.length, 0, "the document went nowhere");
});

test("discuss: Discuss pressed while a dropped document is still being read leaves no document waiting", async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const { chat, ui, calls } = setup({ attach: async () => { await gate; return { ok: true, name: "minutes.docx", text: "made-up minutes" }; } });
  const dropped = chat.drop(["/tmp/minutes.docx"]);
  await new Promise((r) => setImmediate(r));
  assert.equal(chat.startDiscussion(CARD), true);
  release();
  assert.equal(await dropped, false);
  assert.equal(chat.state().pendingDoc, false, "nothing waits for a classification");
  assert.match(ui.status.textContent, /Not summarising minutes\.docx/);
  ui.select.value = "personal";
  await chat.classificationChanged();
  assert.equal(calls.send.length + calls.discuss.length, 0, "the document went nowhere");
});

test("discuss: dropping a document ends the discussion", async () => {
  const { chat, ui, calls } = setup();
  chat.startDiscussion(CARD);
  ui.select.value = "personal";
  await chat.drop(["/tmp/minutes.docx"]);
  assert.equal(chat.state().discussing, null);
  assert.equal(banner(ui).length, 0);
  assert.equal(calls.discuss.length, 0);
  assert.equal(calls.send.length, 1, "the summary is an ordinary chat turn");
});

test("discuss: a to-do question is not routed to the to-do path while discussing", async () => {
  const { chat, ui, calls } = setup();
  chat.startDiscussion(CARD);
  ui.input.value = "remind me Friday to send the return";
  await chat.ask();
  assert.equal(calls.discuss.length, 1);
  assert.equal(chat.state().flow, null);
});

test("discuss: it will not start over a to-do question that is waiting", async () => {
  const { chat, ui } = setup();
  ui.input.value = "remind me Friday to send the return";
  await chat.ask();
  assert.ok(chat.state().flow, "a to-do question is open");
  assert.equal(chat.startDiscussion(CARD), false);
  assert.match(ui.status.textContent, /Finish or cancel/);
});

test("discuss: a failed turn is taken back and the discussion stays", async () => {
  const { chat, ui } = setup({ discuss: async () => ({ ok: false, error: { message: "The reply stopped early." } }) });
  chat.startDiscussion(CARD);
  ui.input.value = "hello";
  assert.equal(await chat.ask(), false);
  assert.equal(chat.state().discussing, 41);
  assert.deepEqual(chat.state().messages, []);
  assert.equal(ui.input.value, "hello");
});

test("discuss: the card's title is drawn as text", () => {
  const { chat, ui } = setup();
  chat.startDiscussion({ id: 9, title: "<img src=x onerror=alert(1)>" });
  assert.equal(banner(ui)[0].children[0].textContent, "Discussing: <img src=x onerror=alert(1)>");
  assert.equal(banner(ui)[0].children[0].tag, "p");
});

test("discuss: tauriApi sends chat_discuss with the item, the messages and a channel, and nothing else", async () => {
  const sent = [];
  class Channel {}
  const invoke = async (cmd, args) => { sent.push([cmd, Object.keys(args).sort()]); args.onEvent.onmessage({ text: "hi" }); return { proposed: null }; };
  const got = [];
  const r = await tauriApi(invoke, Channel).discuss(41, [{ role: "user", content: "q" }], (t) => got.push(t));
  assert.deepEqual(sent, [["chat_discuss", ["item", "messages", "onEvent"]]]);
  assert.deepEqual([r.ok, got], [true, ["hi"]]);
});


// ---- scheduled runs from chat (#261) ----

function scheduling({ on = true, level = "synthetic", add } = {}) {
  const ui = { input: new Node("input"), select: new Node("select"), log: new Node("div"), status: new Node("p") };
  ui.select.value = level;
  const calls = { send: [], schedule: [], added: 0 };
  const api = {
    expand() {},
    tasks: async () => [],
    send: async (c, m, on) => { calls.send.push(m.at(-1).content); on("Sure."); return { ok: true }; },
    scheduleAdd: async (s) => { calls.schedule.push({ ...s }); if (add) return add(s); return { added: 1 }; },
  };
  const chat = createChat(fakeDoc, api, ui, { now: () => NOW, onScheduleAdded: () => { calls.added++; }, ...(on ? { schedules: true } : {}) });
  const say = async (t) => { ui.input.value = t; return chat.ask(); };
  const nodes = () => all(ui.log);
  const button = (label) => nodes().find((n) => n.tag === "button" && n.textContent === label);
  const press = async (label) => { const b = button(label); assert.ok(b, `a ${label} button`); b.click(); await tick(); };
  const log = () => ui.log.children.map((c) => c.textContent).join("\n");
  return { chat, ui, calls, say, button, press, log };
}

test("a schedule line shows a card with the whole instruction, and saves nothing until Confirm", async () => {
  const t = scheduling();
  await t.say("every Monday 8am, draft the weekly report");
  assert.match(t.log(), /Every Monday at 8am: draft the weekly report/);
  assert.match(t.log(), /counts as you starting it/);
  assert.match(t.log(), /sends nothing/);
  assert.equal(t.calls.schedule.length, 0, "nothing is saved before Confirm");
  assert.equal(t.calls.send.length, 0, "no model call");
  await t.press("Confirm");
  assert.deepEqual(t.calls.schedule, [{ title: "draft the weekly report", classification: "synthetic", weekday: 0, minute: 480 }]);
  assert.equal(t.calls.added, 1);
  assert.match(t.log(), /Scheduled: Every Monday at 8am: draft the weekly report/);
  assert.equal(t.button("Confirm"), undefined, "the card is gone");
  assert.equal(t.calls.send.length, 0);
});

test("yes in words confirms and no cancels; cancelling saves nothing", async () => {
  const a = scheduling();
  await a.say("every Friday 5:30pm, send me a summary of the week");
  await a.say("yes");
  assert.equal(a.calls.schedule[0].minute, 17 * 60 + 30);
  const b = scheduling();
  await b.say("every Friday 5:30pm, send me a summary of the week");
  await b.press("Cancel");
  assert.equal(b.calls.schedule.length, 0);
  assert.match(b.log(), /I did not schedule it/);
  const c = scheduling();
  await c.say("every Friday 5:30pm, summarise the week");
  await c.say("no");
  assert.equal(c.calls.schedule.length, 0);
});

test("with no classification chosen nothing is saved and the card stays", async () => {
  const t = scheduling({ level: "" });
  await t.say("every Monday 8am, draft the weekly report");
  await t.press("Confirm");
  assert.equal(t.calls.schedule.length, 0);
  assert.ok(t.button("Confirm"), "the card is still there");
  t.ui.select.value = "synthetic";
  await t.press("Confirm");
  assert.equal(t.calls.schedule.length, 1);
});

test("a missing time or task is asked for, never guessed, and nothing is saved", async () => {
  const t = scheduling();
  await t.say("every Monday, draft the weekly report");
  assert.match(t.log(), /What time\?/);
  assert.equal(t.button("Confirm"), undefined);
  await t.say("every Monday 8am");
  assert.match(t.log(), /What should I do then\?/);
  assert.equal(t.calls.schedule.length, 0);
});

test("a save that fails says so and nothing is scheduled", async () => {
  const t = scheduling({ add: async () => { throw new Error("no"); } });
  await t.say("every Monday 8am, draft the weekly report");
  await t.press("Confirm");
  assert.equal(t.calls.added, 0);
  assert.match(t.ui.status.textContent, /Nothing was scheduled/);
});

test("another request typed while the card is open drops it and schedules nothing", async () => {
  const t = scheduling();
  await t.say("every Monday 8am, draft the weekly report");
  await t.say("Summarise the made-up memo");
  assert.equal(t.calls.schedule.length, 0);
  assert.equal(t.calls.send.length, 1, "the new line went to chat");
});

test("on the officer's page the same line is not a schedule", async () => {
  const t = scheduling({ on: false });
  await t.say("every Monday 8am, draft the weekly report");
  assert.equal(t.button("Confirm"), undefined);
  assert.equal(t.calls.schedule.length, 0);
});
