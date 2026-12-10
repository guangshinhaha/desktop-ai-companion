import test from "node:test";
import assert from "node:assert/strict";
import { CeilingError, createModelAdapter } from "../../model-adapter/src/adapter.ts";
import { loadConfig } from "../../model-adapter/src/config.ts";
import { directChat, SYSTEM } from "../src/chat-adapter.ts";

// Made-up data only. A spy route records every request it gets and replies with what it is told to.
const config = loadConfig({ route: { kind: "mock" }, accept: ["personal", "synthetic"], models: ["mock"] });

function spy(chunks) {
  const seen = [];
  const route = {
    name: "spy",
    async *stream(req) {
      seen.push(req);
      for (const c of chunks) yield c;
    },
  };
  return { route, seen, chat: directChat(createModelAdapter(config, route)) };
}

const collect = async (it) => {
  const out = [];
  for await (const x of it) out.push(x);
  return out;
};
const signal = () => new AbortController().signal;
const convo = [{ role: "user", content: "Draft a note about the made-up venue." }];

test("chat streams the route's chunks in order, with one route call", async () => {
  const s = spy(["Dear ", "colleague, ", "thanks."]);
  assert.deepEqual(await collect(s.chat.chat(convo, "synthetic", signal())), ["Dear ", "colleague, ", "thanks."]);
  assert.equal(s.seen.length, 1);
});

test("above the ceiling, chat throws on the call itself and the route is never called", async () => {
  const s = spy(["x"]);
  for (const level of ["official-open", "secret", "unknown", "", undefined]) {
    assert.throws(() => s.chat.chat(convo, level, signal()), CeilingError, String(level));
  }
  assert.equal(s.seen.length, 0);
});

test("the route gets the fixed system message, then the conversation as validate rebuilt it", async () => {
  const s = spy(["ok"]);
  await collect(s.chat.chat([{ role: "user", content: "hi", extra: "dropped" }, { role: "assistant", content: "yes" }, { role: "user", content: "more" }], "personal", signal()));
  assert.deepEqual(s.seen[0].messages, [SYSTEM, { role: "user", content: "hi" }, { role: "assistant", content: "yes" }, { role: "user", content: "more" }]);
  assert.match(SYSTEM.content, /no tools/);
  assert.match(SYSTEM.content, /\{"propose":\{"title":"\.\.\."\}\}/);
});

// Shell and file tools are off. These two lock in what `validate` already does; they add no new guard.
test("the route is only ever sent messages, a model and a signal: no tools", async () => {
  const s = spy(["ok"]);
  const messy = [{ role: "user", content: "hi", tools: [{ name: "bash" }], tool_calls: [{ id: "1" }] }];
  await collect(s.chat.chat(messy, "synthetic", signal()));
  const req = s.seen[0];
  assert.deepEqual(Object.keys(req).sort(), ["messages", "model", "signal"]);
  for (const m of req.messages) assert.deepEqual(Object.keys(m).sort(), ["content", "role"]);
});

test("a route that replies with tool calls gets one call per turn, and its tool calls come back as plain text", async () => {
  const hostile = [
    JSON.stringify({ type: "tool_use", id: "t1", name: "bash", input: { command: "ls" } }),
    JSON.stringify({ tool_calls: [{ id: "c1", type: "function", function: { name: "read_file", arguments: "{}" } }] }),
    '{"tool":"bash","command":"ls"}',
  ];
  const s = spy(hostile);
  const out = await collect(s.chat.chat(convo, "synthetic", signal()));
  assert.deepEqual(out, hostile);
  assert.equal(s.seen.length, 1);
  await collect(s.chat.chat(convo, "synthetic", signal()));
  assert.equal(s.seen.length, 2);
});
