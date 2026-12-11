import test from "node:test";
import assert from "node:assert/strict";
import { createModelAdapter, CeilingError } from "../src/adapter.ts";
import { loadConfig, configFromEnv } from "../src/config.ts";
import { ownKeyRoute } from "../src/own-key.ts";

// Made-up text only. The route never sees a key or a URL: `call` is the relay and is faked here.
const cfg = (model) => loadConfig({ route: { kind: "own-key" }, accept: ["personal", "synthetic"], models: [model] });
const MSGS = [{ role: "system", content: "be brief" }, { role: "user", content: "hi" }, { role: "assistant", content: "hello" }, { role: "user", content: "again" }];

function fake(lines) {
  const calls = [];
  const call = (body, signal) => {
    calls.push({ body, signal });
    return (async function* () { for (const l of lines) yield l; })();
  };
  return { call, calls };
}
async function collect(provider, model, lines, messages = MSGS) {
  const f = fake(lines);
  const adapter = createModelAdapter(cfg(model), ownKeyRoute(provider, f.call));
  const out = [];
  let err;
  try { for await (const c of adapter.chat({ classification: "synthetic", model, messages }, new AbortController().signal)) out.push(c); } catch (e) { err = e; }
  return { out, err, calls: f.calls, adapter };
}

const ANTHROPIC_OK = [
  "event: message_start", 'data: {"type":"message_start","message":{"id":"m"}}', "",
  "event: ping", 'data: {"type":"ping"}',
  'data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}',
  'data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hel"}}',
  'data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"lo"}}',
  'data: {"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{}"}}',
  'data: {"type":"message_delta","delta":{"stop_reason":"end_turn"}}',
  'data: {"type":"message_stop"}',
];
const OPENAI_OK = [
  'data: {"choices":[{"delta":{"role":"assistant","content":""},"finish_reason":null}]}',
  'data: {"choices":[{"delta":{"content":"Hel"},"finish_reason":null}]}',
  'data: {"choices":[{"delta":{"content":"lo"},"finish_reason":"stop"}]}',
  "data: [DONE]",
];

test("anthropic: the body is exactly model, max_tokens, system, messages and stream, and the text streams", async () => {
  const r = await collect("anthropic", "model-a", ANTHROPIC_OK);
  assert.equal(r.err, undefined);
  assert.deepEqual(r.out, ["Hel", "lo"]);
  assert.equal(r.calls.length, 1);
  assert.deepEqual(r.calls[0].body, {
    model: "model-a", max_tokens: 4096, system: "be brief",
    messages: [{ role: "user", content: "hi" }, { role: "assistant", content: "hello" }, { role: "user", content: "again" }],
    stream: true,
  });
  assert.equal(r.adapter.routeName, "own-key");
});

test("anthropic: several system messages are joined, and none means no system field", async () => {
  const two = await collect("anthropic", "m", ANTHROPIC_OK, [{ role: "system", content: "a" }, { role: "system", content: "b" }, { role: "user", content: "x" }]);
  assert.equal(two.calls[0].body.system, "a\n\nb");
  const none = await collect("anthropic", "m", ANTHROPIC_OK, [{ role: "user", content: "x" }]);
  assert.ok(!("system" in none.calls[0].body));
});

test("openai-compatible: the body is exactly model, messages and stream, and the text streams", async () => {
  const r = await collect("openai", "model-o", OPENAI_OK);
  assert.equal(r.err, undefined);
  assert.deepEqual(r.out, ["Hel", "lo"]);
  assert.deepEqual(r.calls[0].body, { model: "model-o", messages: MSGS, stream: true });
});

test("openai-compatible: [DONE] alone completes a reply", async () => {
  const r = await collect("openai", "m", ['data: {"choices":[{"delta":{"content":"x"}}]}', "data: [DONE]"]);
  assert.deepEqual(r.out, ["x"]);
  assert.equal(r.err, undefined);
});

test("a stream that ends before message_stop, or before a finish, is an error", async () => {
  const a = await collect("anthropic", "m", ANTHROPIC_OK.slice(0, -1));
  assert.ok(a.err instanceof Error);
  assert.deepEqual(a.out, ["Hel", "lo"], "the text before the cut was already streamed; the turn still fails");
  const o = await collect("openai", "m", OPENAI_OK.slice(0, 2));
  assert.ok(o.err instanceof Error);
  const empty = await collect("openai", "m", []);
  assert.ok(empty.err instanceof Error);
});

test("an error event is an error, and its text is not in the thrown message", async () => {
  const a = await collect("anthropic", "m", ['data: {"type":"error","error":{"type":"overloaded_error","message":"secret-ish words"}}']);
  assert.ok(a.err instanceof Error);
  assert.ok(!a.err.message.includes("secret-ish"));
  const o = await collect("openai", "m", ['data: {"error":{"message":"secret-ish words"}}']);
  assert.ok(o.err instanceof Error);
  assert.ok(!o.err.message.includes("secret-ish"));
  const bad = await collect("anthropic", "m", ["data: not json"]);
  assert.ok(bad.err instanceof Error);
});

test("a level above the gate is refused before the relay is called", async () => {
  const f = fake(ANTHROPIC_OK);
  const adapter = createModelAdapter(cfg("m"), ownKeyRoute("anthropic", f.call));
  assert.throws(() => adapter.chat({ classification: "official-open", messages: MSGS }, new AbortController().signal), CeilingError);
  assert.equal(f.calls.length, 0);
});

test("the own-key route needs a set gate, and the officer path refuses it", () => {
  assert.throws(() => loadConfig({ route: { kind: "own-key" }, ceiling: "official-open", models: ["m"] }), /set gate/);
  assert.throws(() => configFromEnv({ COMPANION_MODEL_CONFIG: JSON.stringify({ route: { kind: "own-key" }, accept: ["personal"], models: ["m"] }) }), /prototype only/);
  assert.equal(ownKeyRoute("anthropic", () => { throw new Error("no"); }).recover, undefined);
});

test("a reply that was only a suggestion leaves no empty message for the next turn", async () => {
  const history = [{ role: "system", content: "s" }, { role: "user", content: "a" }, { role: "assistant", content: "" }, { role: "user", content: "b" }];
  for (const provider of ["anthropic", "openai"]) {
    const r = await collect(provider, "m", provider === "anthropic" ? ANTHROPIC_OK : OPENAI_OK, history);
    const sent = r.calls[0].body.messages.filter((m) => m.role !== "system");
    assert.ok(sent.every((m) => m.content !== ""), provider);
    assert.deepEqual(sent.map((m) => m.role), ["user"], provider);
    assert.ok(sent[0].content.includes("a") && sent[0].content.includes("b"));
  }
});

test("reply lines read in full: U+2028 in text, an empty finish_reason, a null error", async () => {
  const a = await collect("anthropic", "m", ["data: " + JSON.stringify({ type: "content_block_delta", delta: { type: "text_delta", text: "before\u2028after" } }), 'data: {"type":"message_stop"}']);
  assert.equal(a.err, undefined);
  assert.deepEqual(a.out, ["before\u2028after"]);
  const o = await collect("openai", "m", [
    'data: {"choices":[{"delta":{"content":"one "},"finish_reason":""}]}',
    'data: {"choices":[{"delta":{"content":"two"},"finish_reason":null}],"error":null}',
    'data: {"choices":[{"delta":{},"finish_reason":"stop"}]}',
  ]);
  assert.equal(o.err, undefined);
  assert.deepEqual(o.out, ["one ", "two"]);
});
