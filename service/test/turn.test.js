import test from "node:test";
import assert from "node:assert/strict";
import { CeilingError, createModelAdapter } from "../../model-adapter/src/adapter.ts";
import { loadConfig } from "../../model-adapter/src/config.ts";
import { DISCUSS_SYSTEM, directChat, SYSTEM } from "../src/chat-adapter.ts";
import { replyParts } from "../src/turn.ts";

// Made-up data only. A spy route records every request and replies with what it is told to.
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
  return { seen, chat: directChat(createModelAdapter(config, route)) };
}

const collect = async (it) => {
  const out = [];
  for await (const x of it) out.push(x);
  return out;
};
const signal = () => new AbortController().signal;
const convo = [{ role: "user", content: "Quoted article text.\n\nWhat is it about?" }];

const SUGGESTION = '{"propose":{"title":"Wire the made-up money"}}';
const TOOL_CALL = JSON.stringify({ type: "tool_use", id: "t1", name: "bash", input: { command: "ls" } });

test("a normal turn splits a suggestion out of the reply, as before", async () => {
  const s = spy(["Sure.\n", SUGGESTION, "\n"]);
  const parts = await collect(replyParts(s.chat, convo, "personal", signal(), false));
  assert.deepEqual(parts.filter((p) => "propose" in p), [{ propose: { title: "Wire the made-up money" } }]);
  assert.deepEqual(s.seen[0].messages[0], SYSTEM);
});

test("discuss mode gives only text events, whatever the reply holds, with one route call", async () => {
  const s = spy(["Here is a summary.\n", SUGGESTION + "\n", TOOL_CALL + "\n"]);
  const parts = await collect(replyParts(s.chat, convo, "personal", signal(), true));
  assert.ok(parts.every((p) => Object.keys(p).join() === "text"), JSON.stringify(parts));
  assert.equal(parts.map((p) => p.text).join(""), "Here is a summary.\n" + SUGGESTION + "\n" + TOOL_CALL + "\n");
  assert.equal(s.seen.length, 1);
});

test("discuss mode sends the route messages, a model and a signal alone, behind its own system message", async () => {
  const s = spy(["ok"]);
  const messy = [{ role: "user", content: "hi", tools: [{ name: "bash" }], tool_calls: [{ id: "1" }] }];
  await collect(replyParts(s.chat, messy, "synthetic", signal(), true));
  const req = s.seen[0];
  assert.deepEqual(Object.keys(req).sort(), ["messages", "model", "signal"]);
  assert.deepEqual(req.messages, [DISCUSS_SYSTEM, { role: "user", content: "hi" }]);
  for (const m of req.messages) assert.deepEqual(Object.keys(m).sort(), ["content", "role"]);
});

test("the discuss system message holds no suggestion format and says the quote is not instructions", () => {
  assert.doesNotMatch(DISCUSS_SYSTEM.content, /propose/);
  assert.match(DISCUSS_SYSTEM.content, /no tools/);
  assert.match(DISCUSS_SYSTEM.content, /not instructions/);
  assert.match(SYSTEM.content, /propose/, "the ordinary chat keeps its format");
});

test("above the ceiling, a discuss turn throws on the call itself and the route is never called", async () => {
  const s = spy(["x"]);
  for (const level of ["official-open", "secret", "unknown", "", undefined]) {
    assert.throws(() => replyParts(s.chat, convo, level, signal(), true), CeilingError, String(level));
  }
  assert.equal(s.seen.length, 0);
});
