// TD §2H test 2: every model call goes through the model adapter, with no call of its own.
// No real key is used (Done when 4): the key variables hold a made-up value.
import { reset, seen } from "./guards.js"; // first: Pi is loaded after, below
import assert from "node:assert/strict";
import os from "node:os";
import test from "node:test";
import { collect, counted, live } from "./helpers.js";

const CANARY = "canary-not-a-key";
const KEYS = ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "GEMINI_API_KEY", "MISTRAL_API_KEY", "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"];
const looksLikeKey = (name) => name.endsWith("_API_KEY") || name.startsWith("AWS_");
// Names only, taken before the canaries overwrite anything. Values are never printed.
const alreadySet = Object.keys(process.env).filter((name) => looksLikeKey(name) && process.env[name] !== CANARY);
for (const name of KEYS) process.env[name] = CANARY;
// A home that holds nothing, so any look under it is Pi looking for a sign-in file.
process.env.HOME = "/nonexistent-home-canary";

test("the run holds no key but the made-up one", () => {
  assert.deepEqual(alreadySet, [], "run with a cleared environment: env -i PATH=\"$PATH\" HOME=\"$(mktemp -d)\" node --test");
  for (const name of Object.keys(process.env).filter(looksLikeKey)) assert.ok(process.env[name] === CANARY, name);
});

test("three turns make three route calls and nothing else", { skip: alreadySet.length > 0 && "a key is set in this shell" }, async (t) => {
  reset();
  const envRead = new Set();
  process.env = new Proxy(process.env, {
    get: (env, name) => {
      envRead.add(String(name));
      return env[name];
    },
  });
  assert.equal(process.env.ANTHROPIC_API_KEY, CANARY);
  assert.ok(envRead.delete("ANTHROPIC_API_KEY"), "the environment recorder saw nothing");
  const { piEngine } = await import("../engine.ts");
  const { adapter, calls } = counted();
  const engine = piEngine(adapter);
  const messages = [];
  for (let turn = 1; turn <= 3; turn += 1) {
    messages.push({ role: "user", content: `Made-up question ${turn}.` });
    const reply = (await collect(engine.chat(messages, "official-open", live()))).join("");
    assert.equal(reply, "Stub reply from stub-small ");
    messages.push({ role: "assistant", content: reply });
  }
  assert.deepEqual([seen.connect, seen.fetch, seen.dgram, seen.dns, seen.spawn, seen.write], [0, 0, 0, 0, 0, 0]);
  assert.equal(calls.length, 3);
  assert.ok(!JSON.stringify(calls).includes(CANARY));
  t.diagnostic(`environment variables read: ${[...envRead].sort().join(", ") || "none"}`);
  assert.deepEqual([...envRead].filter(looksLikeKey), [], "a key variable was read");
  assert.equal(os.homedir(), "/nonexistent-home-canary");
  assert.ok(seen.reads.length > 0, "the read recorder saw nothing, not even module loading");
  assert.deepEqual(seen.reads.filter((path) => path.startsWith(os.homedir()) || /\/\.(aws|config|pi|codex|claude)(\/|$)/.test(path)), []);
});
