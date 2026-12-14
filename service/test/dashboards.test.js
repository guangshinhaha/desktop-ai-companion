import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { mockDashboardRoute, readParams, readView, renderRequest, runDashboard, SYSTEM_PROMPT, VOCAB } from "../src/dashboards.ts";

const FIXTURE = JSON.parse(readFileSync(new URL("./fixtures/views.json", import.meta.url), "utf8"));
const C = (n) => String.fromCharCode(n);
const GOOD = { title: "What is overdue", widgets: [{ kind: "count", from: "items", where: { state: "open", overdue: true } }] };
const reply = (v) => JSON.stringify(v);

/** A fake io: records every prompt and answers with `model(system, text)`. `refuse` says no to the slot. */
function fakeIo({ model = () => reply(GOOD), refuse } = {}) {
  const prompts = [];
  let slots = 0;
  return {
    prompts,
    get slots() { return slots; },
    io: {
      async slot(fn) {
        slots++;
        if (refuse) return refuse;
        const value = await fn(new AbortController().signal);
        return { kept: true, value };
      },
      async complete(system, text) {
        prompts.push({ system, text });
        return model(system, text);
      },
    },
  };
}
const run = (request, o) => {
  const f = fakeIo(o);
  return runDashboard({ request }, f.io).then((r) => ({ r, ...f }));
};

test("a plain request: one model call, the request is all that is sent, and the view comes back whole", async () => {
  const { r, prompts, slots } = await run("show me what is overdue");
  assert.equal(slots, 1);
  assert.equal(prompts.length, 1);
  assert.equal(prompts[0].text, "show me what is overdue");
  assert.equal(prompts[0].system, SYSTEM_PROMPT);
  assert.deepEqual(r.view, GOOD);
  assert.deepEqual(r.counts, { model_calls: 1, rejected: 0 });
  assert.equal(r.stopped, null);
});

test("no row of any kind is in what the model is sent: only the request and the fixed field list", async () => {
  const { prompts } = await run("a made-up request");
  const sent = JSON.stringify(prompts);
  // The system text holds the vocabulary and no data; the user text is the request, byte for byte.
  assert.equal(prompts[0].text, "a made-up request");
  for (const word of ["Made-up to-do", "SECRET", "title:", "due_at", "id:"]) assert.ok(!sent.includes(word), word);
  for (const w of VOCAB.widgets) assert.ok(SYSTEM_PROMPT.includes(w), w);
  assert.ok(SYSTEM_PROMPT.includes("you never see that data"));
});

test("the request is one plain line of at most 300 characters, as exactly one param", () => {
  assert.deepEqual(readParams({ request: "  what   is  overdue " }), { request: "what is overdue" });
  assert.equal(renderRequest({ request: "x" }), "x");
  for (const bad of [null, [], "x", {}, { request: "" }, { request: "   " }, { request: 5 }, { request: "x".repeat(301) }, { request: "a" + C(10) + "b" }, { request: "a" + C(0x202e) + "b" }, { request: "a" + C(0x200b) + "b" }, { request: "x", todos: [{ id: 1, title: "t" }] }, { request: "x", rows: [] }]) {
    assert.equal(readParams(bad), null, JSON.stringify(bad));
  }
  assert.deepEqual(readParams({ request: "x".repeat(300) }), { request: "x".repeat(300) });
});

test("the stop switch and the cap give no view and say why", async () => {
  const stopped = await run("what is overdue", { refuse: { refused: "stopped" } });
  assert.equal(stopped.r.stopped, "stopped");
  assert.equal(stopped.r.view, null);
  assert.equal(stopped.prompts.length, 0);
  assert.equal(stopped.r.counts.model_calls, 0);
  const capped = await run("what is overdue", { refuse: { refused: "capped", resumes_at: 1234 } });
  assert.equal(capped.r.stopped, "capped");
  assert.equal(capped.r.resumes_at, 1234);
});

test("a reply the shell did not keep is not read", async () => {
  const f = fakeIo();
  f.io.slot = async (fn) => { await fn(new AbortController().signal); return { refused: "stopped" }; };
  const r = await runDashboard({ request: "x" }, f.io);
  assert.equal(r.view, null);
  assert.equal(r.stopped, "stopped");
});

test("every view in the shared fixture is read whole, and every invalid one is dropped (the shell runs the same file)", () => {
  for (const v of FIXTURE.valid) assert.deepEqual(readView(reply(v)).view, v, v.title);
  for (const { why, view } of FIXTURE.invalid) {
    const got = readView(typeof view === "string" ? view : reply(view));
    assert.equal(got.view, null, why);
    assert.equal(got.rejected, 1, why);
  }
});

test("a reply with a lone surrogate is dropped, and the title limit counts characters as the shell does", () => {
  for (const { why, text } of FIXTURE.invalid_raw) {
    assert.equal(readView(text).view, null, why);
    assert.equal(readView(text).rejected, 1, why);
  }
  assert.equal(readParams({ request: "a" + C(0xd800) + "b" }), null, "a request with a lone surrogate");
  assert.equal(readView(JSON.stringify({ title: "\u{1F600}".repeat(80), widgets: [{ kind: "count", from: "items" }] })).view.title.length, 160);
  assert.equal(readView(JSON.stringify({ title: "\u{1F600}".repeat(81), widgets: [{ kind: "count", from: "items" }] })).view, null);
});

test("the fixture covers every part of the vocabulary", () => {
  const seen = new Set();
  for (const v of FIXTURE.valid) for (const w of v.widgets) {
    seen.add(`kind:${w.kind}`); seen.add(`from:${w.from}`);
    if (w.group_by) seen.add(`group:${w.from}:${w.group_by}`);
    for (const [k, val] of Object.entries(w.where || {})) seen.add(`where:${w.from}:${k}:${val}`);
  }
  for (const k of VOCAB.widgets) assert.ok(seen.has(`kind:${k}`), k);
  for (const s of VOCAB.sources) {
    assert.ok(seen.has(`from:${s}`), s);
    for (const g of VOCAB.group_by[s]) assert.ok(seen.has(`group:${s}:${g}`), g);
    for (const [f, vals] of Object.entries(VOCAB.filters[s])) for (const val of vals) assert.ok(seen.has(`where:${s}:${f}:${val}`), `${f}=${val}`);
  }
});

test("hostile replies: prose, a fence, code, a second object, a huge reply and a prototype key give no view", () => {
  const view = reply(GOOD);
  for (const text of [
    "", "not json", `Here you go: ${view}`, "```json\n" + view + "\n```", view + view, `${view}\n<script>alert(1)</script>`, "[" + view + "]", "null", "3", '"x"',
    "x".repeat(5000), '{"__proto__":{"kind":"count"},"title":"T","widgets":[]}',
    '{"title":"T","widgets":[{"kind":"count","from":"items","where":{"__proto__":"open"}}]}',
    '{"title":"T","widgets":[{"kind":"count","from":"items","constructor":1}]}',
    JSON.stringify({ title: "<img src=x onerror=alert(1)>", widgets: [{ kind: "count", from: "items", html: "<script>" }] }),
  ]) {
    assert.equal(readView(text).view, null, text.slice(0, 60));
  }
});

test("a title that is only text is kept as text: no markup is read as markup, and none is repaired", () => {
  const html = reply({ title: "<b>bold</b> & more", widgets: [{ kind: "count", from: "items" }] });
  assert.equal(readView(html).view.title, "<b>bold</b> & more");
});

test("a reply is rebuilt from the allowed parts and never carries the reply's own objects", () => {
  const input = { title: "T", widgets: [{ kind: "count", from: "items", where: { state: "open" } }] };
  const out = readView(reply(input)).view;
  assert.deepEqual(out, input);
  assert.notEqual(out.widgets[0], input.widgets[0]);
});

test("a model that answers badly still costs exactly one call", async () => {
  for (const model of [() => "not json", () => reply({ title: "T", widgets: [] }), () => reply({ ...GOOD, html: "x" })]) {
    const { r, slots, prompts } = await run("anything", { model });
    assert.equal(slots, 1);
    assert.equal(prompts.length, 1);
    assert.equal(r.view, null);
    assert.deepEqual(r.counts, { model_calls: 1, rejected: 1 });
  }
});

test("a null reply from the slot is one rejected call", async () => {
  const f = fakeIo();
  f.io.slot = async () => ({ kept: true, value: null });
  const r = await runDashboard({ request: "x" }, f.io);
  assert.deepEqual(r.counts, { model_calls: 1, rejected: 1 });
  assert.equal(r.view, null);
});

test("the mock route answers the dashboard prompt only, with a view that passes the same check", async () => {
  const inner = { name: "inner", async *stream() { yield "inner"; } };
  const route = mockDashboardRoute(inner);
  const out = [];
  for await (const c of route.stream({ messages: [{ role: "system", content: SYSTEM_PROMPT }, { role: "user", content: "x" }] })) out.push(c);
  assert.ok(readView(out.join("")).view);
  const other = [];
  for await (const c of route.stream({ messages: [{ role: "system", content: "other" }, { role: "user", content: "x" }] })) other.push(c);
  assert.deepEqual(other, ["inner"]);
});
