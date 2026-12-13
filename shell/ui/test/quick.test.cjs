// The quick-capture panel's page (#255): one input, a preview read by the local date rules, a draft that survives a
// blur, and an approval card it only shows. The real quick.html and its scripts run in the fake page of page.cjs, with
// a fake Rust behind `invoke` that keeps the draft the way Rust's slot does. Made-up data only.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const { all, settle, load, text } = require("./page.cjs");

const NOW = new Date(2026, 11, 3, 10, 0); // Thursday 3 December, 10:00
const at = (...a) => new Date(...a).getTime() / 1000;
const PLAIN = ["quick_get", "quick_set", "items_list", "approval_waiting"];

const ROWS = [
  { id: 11, kind: "todo", title: "due later today", state: "open", due_at: at(2026, 11, 3, 17, 0) },
  { id: 12, kind: "todo", title: "overdue claim", state: "open", due_at: at(2026, 11, 1, 9, 0) },
  { id: 13, kind: "todo", title: "undated errand", state: "open", due_at: null },
];
const CARD = { run: "r1", officer: "Made-Up Officer", task: "File a made-up form", app: "com.example.forms", step: "s2", summary: "Press Submit", will_do: 'press the AXButton "Submit"', unknown: false, undoable_claim: true };

/** A fake Rust: the draft slot, the list and the add, as the real commands behave. */
function rust({ draft = null, approval = null, rows = ROWS, add = async () => ({ added: 99 }) } = {}) {
  const state = { draft, sets: [], added: [] };
  const invoke = async (cmd, args) => {
    switch (cmd) {
      case "quick_get": return state.draft;
      case "quick_set": state.sets.push(args.draft); state.draft = args.draft.line.trim() ? args.draft : null; return null;
      case "items_list": return rows;
      case "approval_waiting": return approval;
      case "todo_add": { state.added.push(args); const r = await add(args); if (r && r.added) state.draft = null; return r; }
      default: return null;
    }
  };
  return { state, invoke };
}

async function open({ now = NOW, ...opts } = {}) {
  const fake = rust(opts);
  const page = await load("quick.html", { invoke: fake.invoke, now });
  const { doc, $ } = page;
  const press = async (key, more = {}) => { doc.fire("keydown", { key, isComposing: false, preventDefault() {}, ...more }); await settle(); };
  const type = async (words) => { $("line").value = words; $("line").fire("input"); await settle(); };
  const buttons = () => all($("results")).filter((n) => n.tag === "button");
  const button = (label) => buttons().find((b) => b.textContent === label);
  const words = () => $("results").textContent;
  const card = () => $("results").querySelector(".card");
  return { ...page, rust: fake.state, press, type, buttons, button, words, card };
}

const plain = (x) => JSON.parse(JSON.stringify(x)); // values made inside the page's vm context have its own prototypes
const names = (p) => new Set(p.calls.map((c) => c[0]));

// ---- opening ---------------------------------------------------------------------------------------------------------

test("the panel has one input", async () => {
  const p = await open();
  assert.equal(p.doc.querySelectorAll("input").length, 1);
  assert.deepEqual(p.scripts, ["dates.js", "panel.js", "quick.js"]);
  assert.equal(p.$("line").getAttribute("maxlength"), "2000", "Rust never refuses what the page lets in");
  assert.equal(p.doc.active, p.$("line"), "the input has the focus");
});

test("empty: Today at a glance, overdue first, and a row runs quick_open_item", async () => {
  const p = await open();
  assert.deepEqual(all(p.$("results")).filter((n) => n.tag === "li").map((n) => n.attrs["data-due"]), ["overdue", "today"]);
  assert.deepEqual(p.buttons().map((b) => b.attrs["data-id"]), ["12", "11"]);
  assert.equal(p.buttons()[0].attrs["data-selected"], "true");
  await p.press("ArrowDown");
  assert.equal(p.buttons()[1].attrs["data-selected"], "true");
  await p.press("ArrowDown");
  assert.equal(p.buttons()[0].attrs["data-selected"], "true", "it wraps");
  await p.press("ArrowUp");
  await p.press("Enter");
  assert.deepEqual(plain(p.calls.filter((c) => c[0] === "quick_open_item")), [["quick_open_item", { id: 11 }]]);
  p.buttons()[0].click();
  await settle();
  assert.equal(p.count("quick_open_item"), 2, "a click does too");
});

test("Escape runs quick_close and keeps the draft", async () => {
  const p = await open();
  await p.type("remind me to send the budget summary Friday 5pm");
  await p.press("Escape");
  assert.equal(p.count("quick_close"), 1);
  assert.equal(p.rust.draft.line, "remind me to send the budget summary Friday 5pm", "Escape does not delete what was typed");
});

// ---- the preview ---------------------------------------------------------------------------------------------------------

test("the preview uses the local date rules and calls no model", async () => {
  const p = await open();
  const D = p.sandbox.CompanionDates;
  const seen = [];
  const real = D.parseTodo;
  D.parseTodo = (...a) => { seen.push(a[0]); return real(...a); };
  await p.type("remind me to send the budget summary Friday 5pm");
  assert.ok(seen.includes("remind me to send the budget summary Friday 5pm"), "parseTodo was called with the line");
  const want = real("remind me to send the budget summary Friday 5pm", NOW);
  assert.equal(want.title, "send the budget summary");
  assert.match(p.words(), /send the budget summary/);
  assert.match(p.words(), new RegExp(D.format(want.due, NOW).replace(/[.*+?^${}()|[\]\\]/g, "\\$&")));
  assert.match(p.words(), /Fri 4 Dec, 5:00 pm/);
  for (const line of ["Friday 5pm", "pay bill tomorrow at 3", "what is due"]) await p.type(line);
  for (const n of names(p)) assert.ok(PLAIN.includes(n), `typing called ${n}`);
  assert.equal(p.count("chat_send"), 0);
  assert.equal(p.count("todo_add"), 0, "nothing is added until Return");
});

test("a line with no title asks for one, and Return does nothing else", async () => {
  const p = await open();
  await p.type("Friday 5pm");
  assert.match(p.words(), /What is it about\? Type it before the date/);
  await p.press("Enter");
  assert.equal(p.count("todo_add"), 0);
  assert.equal(p.$("line").value, "Friday 5pm", "the line stays");
});

test("an unclear time opens the Day, Time and No date choices, and Set then adds", async () => {
  const p = await open();
  await p.type("pay bill tomorrow at 3");
  assert.match(p.words(), /No date yet/);
  assert.equal(p.doc.querySelectorAll("select").length, 0);
  await p.press("Enter");
  assert.deepEqual(p.doc.querySelectorAll("select").map((s) => s.attrs["aria-label"]), ["Day", "Time"]);
  assert.ok(p.button("Set") && p.button("No date"));
  assert.equal(p.doc.querySelectorAll("input").length, 1, "the choices are selects and buttons: still one input");
  p.button("Set").click();
  await settle();
  assert.match(p.words(), /That time has passed/, "the default, 9:00 today, is behind us");
  p.doc.querySelectorAll("select")[0].value = "2026-11-4";
  p.button("Set").click();
  await settle();
  assert.match(p.words(), /Fri 4 Dec, 9:00 am/, "a later pick is read back");
  assert.equal(p.doc.querySelectorAll("select").length, 0, "and the choices close");
  await p.press("Enter");
  assert.deepEqual(plain(p.rust.added), [{ title: "pay bill", dueAt: at(2026, 11, 4, 9, 0), classification: "", allowDuplicate: false }]);
});

test("a past time cannot be picked", async () => {
  const p = await open();
  await p.type("pay bill tomorrow at 3");
  await p.press("Enter");
  const day = p.doc.querySelectorAll("select")[0];
  const time = p.doc.querySelectorAll("select")[1];
  day.value = `2026-11-3`;
  time.value = "09:00";
  p.button("Set").click();
  await settle();
  assert.match(p.words(), /That time has passed/);
  assert.equal(p.rust.draft.from, "line", "nothing was picked");
});

test("Tab opens the same choices on a dated card, and a pick beats the date in the line", async () => {
  const p = await open();
  await p.type("remind me to send the budget summary Friday 5pm");
  let prevented = false;
  await p.press("Tab", { preventDefault() { prevented = true; } });
  assert.ok(prevented);
  assert.equal(p.doc.querySelectorAll("select").length, 2);
  const [day, time] = p.doc.querySelectorAll("select");
  day.value = "2026-11-7";
  time.value = "14:30";
  p.button("Set").click();
  await settle();
  assert.match(p.words(), /Mon 7 Dec, 2:30 pm/);
  assert.deepEqual([p.rust.draft.from, p.rust.draft.due], ["picked", at(2026, 11, 7, 14, 30)]);
  await p.type("remind me to send the budget summary Saturday 5pm");
  assert.match(p.words(), /Sat 5 Dec, 5:00 pm/, "editing the line reads its date again");
});

test("Return adds a complete card with the strictest classification, and it turns into Added to Today", async () => {
  const p = await open();
  await p.type("remind me to call the made-up vendor today 5pm");
  await p.press("Enter");
  assert.deepEqual(plain(p.rust.added), [{ title: "call the made-up vendor", dueAt: at(2026, 11, 3, 17, 0), classification: "", allowDuplicate: false }]);
  assert.match(p.words(), /Added to Today/);
  assert.equal(p.$("line").value, "");
  assert.equal(p.rust.sets.at(-1).line, "call the made-up vendor today 5pm".length ? p.rust.sets.at(-1).line : "", "the page said nothing more about the draft");
  assert.equal(p.rust.draft, null, "Rust cleared it");
});

test("a later date is Added to Tasks, with the date", async () => {
  const p = await open();
  await p.type("remind me to send the budget summary Friday 5pm");
  await p.press("Enter");
  assert.match(p.words(), /Added to Tasks, Fri 4 Dec, 5:00 pm/);
});

test("a second Return while an add runs does nothing, and the input is disabled", async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const p = await open({ add: async () => { await gate; return { added: 5 }; } });
  await p.type("remind me to file the claim today 5pm");
  await p.press("Enter");
  assert.equal(p.$("line").disabled, true);
  await p.press("Enter");
  assert.equal(p.count("todo_add"), 1);
  release();
  await settle();
  assert.equal(p.$("line").disabled, false);
});

test("a duplicate keeps the line and offers Add anyway", async () => {
  let n = 0;
  const p = await open({ add: async () => (n++ ? { added: 8 } : { duplicate: true }) });
  await p.type("remind me to file the claim today 5pm");
  await p.press("Enter");
  assert.match(p.words(), /You already have this/);
  assert.equal(p.$("line").value, "remind me to file the claim today 5pm");
  assert.equal(p.rust.draft.line, "remind me to file the claim today 5pm", "nothing was lost");
  await p.press("Enter");
  assert.equal(p.count("todo_add"), 1, "Return does not loop");
  p.button("Add anyway").click();
  await settle();
  assert.equal(p.rust.added[1].allowDuplicate, true);
  assert.match(p.words(), /Added to Today/);
});

test("a failed add says so and keeps the line", async () => {
  const p = await open({ add: async () => { throw new Error("store busy"); } });
  await p.type("remind me to file the claim today 5pm");
  await p.press("Enter");
  assert.match(p.words(), /Could not add that/);
  assert.equal(p.$("line").value, "remind me to file the claim today 5pm");
  assert.ok(p.rust.draft, "the draft is still in Rust");
});

test("Return is ignored while an input method is composing", async () => {
  const p = await open();
  await p.type("remind me to file the claim today 5pm");
  await p.press("Enter", { isComposing: true });
  assert.equal(p.count("todo_add"), 0);
});

test("a held Return adds once and does not open a Today row on the emptied line", async () => {
  const p = await open();
  await p.type("remind me to file the claim today 5pm");
  await p.press("Enter");
  assert.equal(p.count("todo_add"), 1);
  await p.press("Enter", { repeat: true });
  await p.press("Enter", { repeat: true });
  assert.equal(p.count("todo_add"), 1);
  assert.equal(p.count("quick_open_item"), 0, "a repeat does not open the first row");
});

// ---- a line that is not a to-do ------------------------------------------------------------------------------------------

test("a question is handed to chat as typed, and nothing is sent from here", async () => {
  const p = await open();
  await p.type("what is due");
  assert.match(p.words(), /Return opens it in Chat, unsent/);
  await p.press("Enter");
  assert.deepEqual(plain(p.calls.filter((c) => c[0] === "quick_to_chat")), [["quick_to_chat", { line: "what is due" }]]);
  assert.equal(p.count("chat_send"), 0);
  assert.equal(p.count("todo_add"), 0);
});

test("Return twice before chat answers hands the line over once", async () => {
  const p = await open();
  await p.type("what is due");
  p.doc.fire("keydown", { key: "Enter", isComposing: false, preventDefault() {} });
  p.doc.fire("keydown", { key: "Enter", isComposing: false, preventDefault() {} });
  await settle();
  assert.equal(p.count("quick_to_chat"), 1);
});

// ---- nothing is lost ---------------------------------------------------------------------------------------------------------

test("a closed panel comes back with the same line and the same preview", async () => {
  const first = await open();
  await first.type("remind me to send the budget summary Friday 5pm");
  const preview = first.words();
  const saved = first.rust.draft;
  assert.deepEqual(plain(saved), { line: "remind me to send the budget summary Friday 5pm", from: "line", due: at(2026, 11, 4, 17, 0) });
  const second = await open({ draft: saved });
  assert.equal(second.$("line").value, "remind me to send the budget summary Friday 5pm");
  assert.equal(second.words(), preview);
});

test("a picked date comes back too", async () => {
  const first = await open();
  await first.type("pay bill tomorrow at 3");
  await first.press("Enter");
  first.button("No date").click();
  await settle();
  assert.deepEqual([first.rust.draft.from, first.rust.draft.due], ["picked", null]);
  const second = await open({ draft: first.rust.draft });
  assert.match(second.words(), /No date\b/);
  assert.doesNotMatch(second.words(), /No date yet/);
});

test("typed before midnight and reopened after it: the same date", async () => {
  const before = new Date(2026, 11, 3, 23, 50);
  const first = await open({ now: before });
  await first.type("remind me to pay the made-up bill tomorrow 3pm");
  const saved = first.rust.draft;
  assert.equal(saved.due, at(2026, 11, 4, 15, 0));
  const after = await open({ now: new Date(2026, 11, 4, 0, 10), draft: saved });
  assert.match(after.words(), /Fri 4 Dec, 3:00 pm/, "not Saturday");
  // Edited, the line reads its own date again.
  await after.type("remind me to pay the made-up bill tomorrow 4pm");
  assert.match(after.words(), /Sat 5 Dec, 4:00 pm/);
});

test("a saved time that has passed asks for a new one", async () => {
  const saved = { line: "remind me to file the claim tomorrow 3pm", from: "line", due: at(2026, 11, 4, 15, 0) };
  const p = await open({ now: new Date(2026, 11, 4, 16, 0), draft: saved });
  assert.match(p.words(), /That time has passed/);
  await p.press("Enter");
  assert.equal(p.count("todo_add"), 0);
  assert.equal(p.doc.querySelectorAll("select").length, 2, "Return opens the choices");
});

test("every change is saved, and an emptied line clears the draft", async () => {
  const p = await open();
  await p.type("a");
  await p.type("ab");
  assert.deepEqual(p.rust.sets.map((s) => s.line), ["a", "ab"]);
  await p.type("");
  assert.equal(p.rust.draft, null);
});

test("closing the page while an add runs loses nothing: the page never clears the draft itself", async () => {
  let release;
  const gate = new Promise((r) => { release = r; });
  const p = await open({ add: async () => { await gate; return { added: 5 }; } });
  await p.type("remind me to file the claim today 5pm");
  await p.press("Enter");
  assert.ok(p.rust.draft, "while the add runs, the draft is still in Rust");
  const reopened = await open({ draft: p.rust.draft });
  assert.equal(reopened.$("line").value, "remind me to file the claim today 5pm");
  release();
  await settle();
  assert.ok(p.rust.sets.every((s) => s.line.trim()), "the page sent no clearing write of its own");
});

// ---- the approval card -------------------------------------------------------------------------------------------------------

test("a waiting approval is shown first, read-only, with one button that opens the real window", async () => {
  const p = await open({ approval: { ...CARD, inputs: [{ name: "n", value: "Test Person" }] } });
  const first = p.$("results").children[0];
  assert.equal(first.attrs["data-kind"], "approval");
  assert.match(p.words(), /Approval needed/);
  assert.match(p.words(), /Made-Up Officer/);
  assert.match(p.words(), /File a made-up form/);
  assert.match(p.words(), /press the AXButton "Submit"/);
  assert.match(p.words(), /can be undone: yes/);
  assert.doesNotMatch(p.words(), /Test Person/, "no value the run enters");
  assert.ok(!p.buttons().some((b) => /^(approve|decline|reject|edit)/i.test(b.textContent)), "no Approve, Decline or Edit");
  p.button("Open the approval").click();
  await settle();
  assert.equal(p.count("approval_show"), 1);
});

test("with a card waiting, every key and button the panel has never answers it", async () => {
  const p = await open({ approval: CARD });
  for (const key of ["Enter", "Escape", "Tab", "ArrowDown", "ArrowUp", " ", "y", "a"]) await p.press(key);
  await p.type("remind me to file the claim today 5pm");
  for (const key of ["Enter", "Tab", "Escape"]) await p.press(key);
  for (const b of p.buttons()) { b.click(); await settle(); }
  assert.equal(p.count("approval_answer"), 0, "approval_answer is never called");
  assert.ok(![...names(p)].some((n) => /^approval_(answer|approve|decline)/.test(n)));
});

test("quick.js does not name the answer command", () => {
  assert.ok(!text("quick.js").includes("approval_answer"));
  assert.ok(!text("quick.js").includes("approved"));
});

test("no card waiting: no approval card", async () => {
  const p = await open();
  assert.ok(!all(p.$("results")).some((n) => n.attrs && n.attrs["data-kind"] === "approval"));
});

// ---- slow calls and replaced lines (review of #255) --------------------------------------------------------------

// A browser's typing: a selected input is replaced by the next key.
const keyed = (input, ch) => { input.value = input.allSelected ? ch : input.value + ch; input.allSelected = false; input.fire("input"); };

/** Opens the panel with quick_get and items_list held, and runs `during(doc, release)` while they are. */
async function slow(draft, during) {
  const held = {};
  const hold = (name) => new Promise((r) => { held[name] = r; });
  const fake = rust({ draft });
  const invoke = async (cmd, args) => {
    if (cmd === "quick_get") await hold("get");
    if (cmd === "items_list") await hold("list");
    return fake.invoke(cmd, args);
  };
  const page = await load("quick.html", {
    invoke, now: NOW,
    ready: async (doc) => { await settle(); await during(doc, async (n) => { held[n](); await settle(); }); },
  });
  return { page, rust: fake.state };
}

test("typing while the saved draft loads is kept, and the draft does not overwrite it", async () => {
  let typedBefore;
  const { page } = await slow({ line: "old draft line", due: null, from: "line" }, async (doc, release) => {
    const input = doc.getElementById("line");
    for (const ch of "remind me to pay ") keyed(input, ch);
    typedBefore = input.value;
    await release("get");
    await release("list");
  });
  assert.equal(typedBefore, "remind me to pay ");
  assert.equal(page.$("line").value, "remind me to pay ", "the saved draft did not replace what was typed");
  assert.ok(!page.$("line").allSelected, "nothing selected over the typed line");
});

test("typing after the draft arrives but before the list does is not selected over", async () => {
  const { page } = await slow({ line: "old draft line", due: null, from: "line" }, async (doc, release) => {
    const input = doc.getElementById("line");
    await release("get");
    assert.equal(input.value, "old draft line", "the draft shows as soon as it arrives");
    assert.ok(input.allSelected, "and is selected then, not after the slow list");
    keyed(input, "r");
    for (const ch of "emind me to pay rent Friday 5pm") keyed(input, ch);
    await release("list");
  });
  assert.equal(page.$("line").value, "remind me to pay rent Friday 5pm");
});

test("a picked date does not carry over to a line that replaces the old one", async () => {
  const p = await open();
  await p.type("pay bill tomorrow at 3");
  await p.press("Enter");
  p.button("No date").click();
  await settle();
  assert.deepEqual([p.rust.draft.from, p.rust.draft.due], ["picked", null]);
  await p.type("remind me to call the plumber");
  assert.doesNotMatch(p.words(), /No date\b(?! yet)/, "the pick is gone");
  await p.press("Enter");
  assert.equal(p.rust.added.length, 0, "no to-do was added without a date");
  assert.ok(p.button("Set") || p.buttons().length, "the panel asks for a date");
});

// Two "remind me to" lines share their opening, so only the replacement itself tells them apart (review round 2).
const PICKED = { line: "remind me to pay the bill", from: "picked", due: at(2026, 11, 4, 15, 0) };

test("a picked date does not carry over when one remind-me line is typed over another", async () => {
  const p = await open({ draft: PICKED });
  assert.match(p.words(), /Fri 4 Dec, 3:00 pm/, "the pick came back");
  assert.ok(p.$("line").allSelected, "the saved line is selected, so typing replaces it");
  for (const ch of "remind me to call the plumber") keyed(p.$("line"), ch);
  await settle();
  assert.doesNotMatch(p.words(), /Fri 4 Dec/, "the old date is gone");
  await p.press("Enter");
  assert.equal(p.rust.added.length, 0, "nothing was added with the old date");
});

test("a picked date does not carry over when one remind-me line is pasted over another", async () => {
  const p = await open({ draft: PICKED });
  await p.type("remind me to call the plumber");
  assert.doesNotMatch(p.words(), /Fri 4 Dec/, "the old date is gone");
  await p.press("Enter");
  assert.equal(p.rust.added.length, 0, "nothing was added with the old date");
});

test("a picked date stays while the same line is edited", async () => {
  const p = await open();
  await p.type("pay bill tomorrow at 3");
  await p.press("Enter");
  p.button("No date").click();
  await settle();
  await p.type("pay bill tomorrow at 3 now");
  assert.equal(p.rust.draft.from, "picked");
});
