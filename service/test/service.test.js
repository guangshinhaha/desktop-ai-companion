import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const MAIN = path.join(here, "../src/main.ts");
const SENTENCE = "This is a mock reply. No model is connected.";
const DEADLINE = 5000;

/** Spawn the service the way the shell does (no shell, a cleared environment). Made-up data only. */
function run(args = []) {
  const child = spawn(process.execPath, [MAIN, ...args], { env: {}, stdio: ["pipe", "pipe", "pipe"] });
  const out = [];
  let buf = "";
  child.stdout.setEncoding("utf8");
  child.stdout.on("data", (d) => {
    buf += d;
    let i;
    while ((i = buf.indexOf("\n")) >= 0) { out.push(JSON.parse(buf.slice(0, i))); buf = buf.slice(i + 1); }
  });
  const exited = new Promise((resolve) => child.once("exit", (code, signal) => resolve({ code, signal })));
  const waitExit = () => Promise.race([exited, new Promise((_, rej) => setTimeout(() => rej(new Error("did not exit")), DEADLINE).unref())]);
  const send = (obj) => child.stdin.write(JSON.stringify(obj) + "\n");
  /** Wait until `n` lines have arrived. */
  const lines = async (n) => {
    const t0 = Date.now();
    while (out.length < n) {
      if (Date.now() - t0 > DEADLINE) throw new Error(`only ${out.length} lines: ${JSON.stringify(out)}`);
      await new Promise((r) => setTimeout(r, 5));
    }
    return out;
  };
  return { child, out, send, lines, waitExit };
}

const chat = (id, classification, content = "hello") => ({ id, method: "chat", params: { ...(classification === undefined ? {} : { classification }), messages: [{ role: "user", content }] } });

test("a synthetic chat streams the mock sentence, then done", async () => {
  const s = run();
  s.send(chat(1, "synthetic"));
  const out = await s.lines(4).catch(() => s.out);
  const last = out.findIndex((l) => l.done);
  assert.ok(last > 0, JSON.stringify(out));
  assert.deepEqual(out[last], { id: 1, done: true });
  assert.equal(out.slice(0, last).map((l) => l.text).join(""), SENTENCE);
  assert.ok(out.slice(0, last).every((l) => l.id === 1 && typeof l.text === "string"));
  s.send(chat(2, "personal"));
  await s.lines(last + 1 + 2);
  s.child.stdin.end();
  assert.deepEqual(await s.waitExit(), { code: 0, signal: null });
});

test("above the ceiling, unknown or missing classification is refused with no text line", async () => {
  const s = run();
  s.send(chat(1, "official-open"));
  s.send(chat(2, undefined));
  s.send(chat(3, "secret"));
  s.send(chat(4, 7));
  await s.lines(4);
  assert.deepEqual(s.out, [1, 2, 3, 4].map((id) => ({ id, error: { kind: "above_ceiling" } })));
  s.child.stdin.end();
  assert.equal((await s.waitExit()).code, 0);
});

test("the ceiling is checked before anything else in the request", async () => {
  const s = run();
  s.send({ id: 1, method: "chat", params: { classification: "official-open", messages: "nope", model: 5 } });
  await s.lines(1);
  assert.deepEqual(s.out[0], { id: 1, error: { kind: "above_ceiling" } });
  s.send({ id: 2, method: "chat", params: { classification: "synthetic", messages: [] } });
  s.send({ id: 3, method: "chat", params: { classification: "synthetic", model: "other", messages: [{ role: "user", content: "x" }] } });
  s.send({ id: 4, method: "chat", params: "not an object" });
  await s.lines(4);
  assert.deepEqual(s.out.slice(1), [2, 3, 4].map((id) => id === 4 ? { id, error: { kind: "above_ceiling" } } : { id, error: { kind: "bad_request" } }));
  s.child.stdin.end();
  assert.equal((await s.waitExit()).code, 0);
});

test("a recovery request and any other method are refused: not on this route", async () => {
  const s = run();
  s.send({ id: 1, method: "recover", params: { kind: "recover", classification: "synthetic" } });
  s.send({ id: 2, method: "other" });
  s.send({ id: 3 });
  await s.lines(3);
  assert.deepEqual(s.out, [1, 2, 3].map((id) => ({ id, error: { kind: "not_on_this_route" } })));
  s.child.stdin.end();
  assert.equal((await s.waitExit()).code, 0);
});

test("invalid UTF-8 inside a valid JSON string is refused, then the process exits 1", async () => {
  const s = run();
  const json = Buffer.from(JSON.stringify(chat(1, "synthetic", "aXb")), "utf8");
  const at = json.indexOf("aXb") + 1;
  const bad = Buffer.concat([json.subarray(0, at), Buffer.from([0xff]), json.subarray(at + 1), Buffer.from("\n")]);
  // The byte sits inside the string, so JSON.parse on a lossy decode would accept it: only a strict decode refuses.
  assert.doesNotThrow(() => JSON.parse(new TextDecoder().decode(bad)));
  s.child.stdin.write(bad);
  assert.deepEqual(await s.waitExit(), { code: 1, signal: null });
  assert.deepEqual(s.out, [{ id: null, error: { kind: "bad_request" } }]);
});

test("invalid JSON, a repeated key and a non-object each end the process with one bad_request line", async () => {
  for (const line of ["{not json", '{"id":1,"id":2,"method":"chat"}', "[1]", '{"id":"x","method":"chat"}', '{"method":"chat"}']) {
    const s = run();
    s.child.stdin.write(line + "\n");
    assert.deepEqual(await s.waitExit(), { code: 1, signal: null }, line);
    assert.deepEqual(s.out, [{ id: null, error: { kind: "bad_request" } }], line);
  }
});

test("a 1,000,001-byte line is refused and the process exits 1", async () => {
  const s = run();
  s.child.stdin.write(Buffer.alloc(1_000_001, 0x61));
  s.child.stdin.write("\n");
  s.child.stdin.on("error", () => {}); // the child may close the pipe first
  assert.deepEqual(await s.waitExit(), { code: 1, signal: null });
  assert.deepEqual(s.out, [{ id: null, error: { kind: "bad_request" } }]);
});

test("a line of exactly 1,000,000 bytes is still read", async () => {
  const s = run();
  const base = JSON.stringify(chat(1, "synthetic", ""));
  const pad = 1_000_000 - Buffer.byteLength(base);
  s.child.stdin.write(JSON.stringify(chat(1, "synthetic", "a".repeat(pad))) + "\n");
  const out = await s.lines(2).catch(() => s.out);
  assert.ok(out.some((l) => l.done), JSON.stringify(out));
  s.child.stdin.end();
  assert.equal((await s.waitExit()).code, 0);
});

test("it exits 0 when stdin ends, and by itself when idle", async () => {
  const a = run();
  a.child.stdin.end();
  assert.deepEqual(await a.waitExit(), { code: 0, signal: null });
  const b = run(["--idle-ms=200"]);
  assert.deepEqual(await b.waitExit(), { code: 0, signal: null });
  assert.deepEqual(b.out, []);
});

test("a request restarts the idle clock", async () => {
  const s = run(["--idle-ms=400"]);
  s.send(chat(1, "synthetic"));
  const t0 = Date.now();
  await s.waitExit();
  assert.ok(Date.now() - t0 >= 300, "idle is counted from the request, not from the start");
  assert.ok(s.out.some((l) => l.done));
});

test("an unknown argument is refused", async () => {
  const s = run(["--listen=8080"]);
  assert.equal((await s.waitExit()).code, 2);
});

test("it logs metadata only, never the request or the reply", async () => {
  const s = run();
  let err = "";
  s.child.stderr.on("data", (d) => { err += d; });
  s.send(chat(1, "synthetic", "made-up-secret-words"));
  await s.lines(1);
  s.child.stdin.end();
  await s.waitExit();
  assert.match(err, /"route":"mock"/);
  assert.match(err, /"classification":"synthetic"/);
  assert.ok(!err.includes("made-up-secret-words"));
  assert.ok(!err.includes("mock reply"));
});

// No socket, no spawning, no threads: follow main.ts's relative imports and read each import specifier.
const FORBIDDEN = new Set(["net", "http", "https", "http2", "dgram", "child_process", "worker_threads", "cluster", "tls", "dns", "inspector"]);

function importsOf(file) {
  const text = fs.readFileSync(file, "utf8");
  const specs = [];
  // import ... from "x" / export ... from "x" / import "x" / import("x"), skipping `import type` (type stripping erases it).
  for (const m of text.matchAll(/(?:^|\n)\s*(import|export)\s+(type\s+)?([^"';]*?\sfrom\s+)?["']([^"']+)["']/g)) {
    if (m[2]) continue;
    specs.push(m[4]);
  }
  for (const m of text.matchAll(/\bimport\(\s*["']([^"']+)["']\s*\)/g)) specs.push(m[1]);
  for (const m of text.matchAll(/\brequire\(\s*["']([^"']+)["']\s*\)/g)) specs.push(m[1]);
  return specs;
}

test("nothing main.ts loads can open a socket, spawn a process or start a thread", () => {
  const seen = new Set();
  const queue = [MAIN];
  while (queue.length) {
    const file = queue.pop();
    if (seen.has(file)) continue;
    seen.add(file);
    for (const spec of importsOf(file)) {
      const bare = spec.replace(/^node:/, "");
      assert.ok(!FORBIDDEN.has(bare), `${path.relative(here, file)} imports ${spec}`);
      if (spec.startsWith(".")) queue.push(path.resolve(path.dirname(file), spec));
    }
  }
  const names = [...seen].map((f) => path.basename(f)).sort();
  for (const want of ["main.ts", "framing.ts", "config.ts", "adapter.ts", "route.ts", "classification.ts", "chat.ts"]) assert.ok(names.includes(want), `walk reached ${want}: ${names}`);
  assert.ok(!names.includes("index.ts") && !names.includes("recover.ts"), "the HTTP entry points are not loaded");
});

// The chat files hold no tools (#170). Start from the two chat files, not from main.ts, so a later route
// (#168) added elsewhere in service/ is not blocked. Every import, type-only or not, must be a relative one
// inside model-adapter/src or service/src; no fetch, eval, require or stream call.
const CHAT_ROOTS = ["chat-adapter.ts", "propose.ts"].map((f) => path.join(here, "../src", f));
const UNDER = [path.resolve(here, "../../model-adapter/src"), path.resolve(here, "../src")];

export function allSpecifiers(text) {
  const specs = [];
  for (const m of text.matchAll(/(?:^|\n)\s*(?:import|export)\s+(?:type\s+)?(?:[^"';]*?\sfrom\s+)?["']([^"']+)["']/g)) specs.push(m[1]);
  for (const m of text.matchAll(/\bimport\(\s*["']([^"']+)["']\s*\)/g)) specs.push(m[1]);
  for (const m of text.matchAll(/\brequire\(\s*["']([^"']+)["']\s*\)/g)) specs.push(m[1]);
  return specs;
}

test("the chat files import only relative files under model-adapter/src and service/src, and call no fetch, eval, require or stream", () => {
  const seen = new Set();
  const queue = [...CHAT_ROOTS];
  while (queue.length) {
    const file = queue.pop();
    if (seen.has(file)) continue;
    seen.add(file);
    assert.ok(UNDER.some((d) => file.startsWith(d + path.sep)), `${file} is outside model-adapter/src and service/src`);
    const text = fs.readFileSync(file, "utf8");
    const rel = path.relative(here, file);
    assert.ok(!/\b(fetch|eval|getBuiltinModule|createRequire|require)\b/.test(text), `${rel} uses a banned call`);
    // The adapter is the one place that calls a route; the chat files must go through it.
    if (file.startsWith(UNDER[1] + path.sep)) assert.ok(!/\.stream\(/.test(text), `${rel} calls a route directly`);
    for (const spec of allSpecifiers(text)) {
      assert.ok(spec.startsWith("."), `${rel} imports ${spec}`);
      queue.push(path.resolve(path.dirname(file), spec));
    }
  }
  const names = [...seen].map((f) => path.basename(f));
  assert.ok(names.includes("chat-adapter.ts") && names.includes("propose.ts") && names.includes("adapter.ts"), names.join());
});

// ---- the own-key route (#168): this file plays the shell's side of the relay ----

const ROUTE_A = { provider: "anthropic", model: "model-a" };
const ROUTE_O = { provider: "openai", model: "model-o" };
const withRoute = (id, route, classification = "synthetic", content = "hello") => ({ id, method: "chat", params: { classification, route, messages: [{ role: "user", content }] } });
const A_OK = [
  'data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hi "}}',
  'data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"there"}}',
  'data: {"type":"message_stop"}',
];
const O_OK = [
  'data: {"choices":[{"delta":{"content":"Hi "}}]}',
  'data: {"choices":[{"delta":{"content":"there"},"finish_reason":"stop"}]}',
  "data: [DONE]",
];
const answer = (s, id, lines, { status = 200, end = true } = {}) => {
  s.send({ id, call: { status } });
  for (const data of lines) s.send({ id, call: { data } });
  s.send({ id, call: end ? { end: true } : { failed: true } });
};
const texts = (out, id) => out.filter((l) => l.id === id && "text" in l).map((l) => l.text).join("");

test("own key: both providers send one call frame, then stream the relayed text and finish", async () => {
  for (const [route, lines, shape] of [[ROUTE_A, A_OK, "anthropic"], [ROUTE_O, O_OK, "openai"]]) {
    const s = run();
    s.send(withRoute(1, route));
    await s.lines(1);
    const call = s.out[0];
    assert.equal(call.id, 1);
    assert.deepEqual(Object.keys(call), ["id", "call"]);
    assert.equal(call.call.body.model, route.model);
    assert.equal(call.call.body.stream, true);
    assert.equal("max_tokens" in call.call.body, shape === "anthropic");
    assert.ok(JSON.stringify(call).indexOf("key") < 0 && !/https?:/.test(JSON.stringify(call)), "no key and no URL in a call frame");
    answer(s, 1, lines);
    const out = await s.lines(s.out.findIndex((l) => l.done) + 1 || 4).catch(() => s.out);
    await new Promise((r) => setTimeout(r, 50));
    assert.equal(texts(s.out, 1), "Hi there", shape);
    assert.deepEqual(s.out.at(-1), { id: 1, done: true });
    s.child.stdin.end();
    assert.equal((await s.waitExit()).code, 0);
    void out;
  }
});

test("own key: a level above the gate is refused before any call frame, and recovery stays off this route", async () => {
  const s = run();
  s.send(withRoute(1, ROUTE_A, "official-open"));
  s.send(withRoute(2, ROUTE_O, "no-such-level"));
  s.send({ id: 3, method: "recover", params: { route: ROUTE_A } });
  await s.lines(3);
  assert.deepEqual(s.out, [
    { id: 1, error: { kind: "above_ceiling" } },
    { id: 2, error: { kind: "above_ceiling" } },
    { id: 3, error: { kind: "not_on_this_route" } },
  ]);
  s.child.stdin.end();
  assert.equal((await s.waitExit()).code, 0);
});

test("own key: a route that is not well formed is bad_request with no call frame", async () => {
  const s = run();
  const bad = [{ provider: "other", model: "m" }, { provider: "openai" }, { provider: "openai", model: "" }, { provider: "openai", model: "m", base_url: "x" }, "x", null, []];
  bad.forEach((r, i) => s.send(withRoute(i + 1, r)));
  await s.lines(bad.length);
  assert.deepEqual(s.out, bad.map((_, i) => ({ id: i + 1, error: { kind: "bad_request" } })));
  s.child.stdin.end();
  assert.equal((await s.waitExit()).code, 0);
});

test("own key: trailing relay lines after a finished or a failed turn are dropped, and the next chat works", async () => {
  const s = run();
  s.send(withRoute(1, ROUTE_A));
  await s.lines(1);
  // The reply is complete at message_stop; the shell is still sending lines and `end`.
  answer(s, 1, [...A_OK, 'data: {"type":"ping"}', "event: more"]);
  s.send(withRoute(2, ROUTE_O));
  await s.lines(s.out.length + 1).catch(() => {});
  while (!s.out.some((l) => l.id === 2 && l.call)) await new Promise((r) => setTimeout(r, 5));
  assert.equal(texts(s.out, 1), "Hi there");
  // Turn 2 fails: the provider answered 401, and the shell's trailing `failed` frame arrives late.
  s.send({ id: 2, call: { status: 401 } });
  s.send({ id: 2, call: { failed: true } });
  s.send({ id: 2, call: { data: "late" } });
  s.send(chat(3, "synthetic"));
  while (!s.out.some((l) => l.id === 3 && l.done)) await new Promise((r) => setTimeout(r, 5));
  assert.deepEqual(s.out.filter((l) => l.id === 2), [{ id: 2, call: { body: s.out.find((l) => l.id === 2).call.body } }, { id: 2, error: { kind: "route_failed" } }]);
  assert.equal(texts(s.out, 3), SENTENCE);
  s.child.stdin.end();
  assert.deepEqual(await s.waitExit(), { code: 0, signal: null });
});

test("own key: a truncated reply, a failed relay and a non-200 status each end the turn with route_failed", async () => {
  const s = run();
  s.send(withRoute(1, ROUTE_A));
  await s.lines(1);
  answer(s, 1, A_OK.slice(0, 1)); // ends before message_stop
  s.send(withRoute(2, ROUTE_O));
  while (!s.out.some((l) => l.id === 2 && l.call)) await new Promise((r) => setTimeout(r, 5));
  answer(s, 2, O_OK.slice(0, 1), { end: false });
  s.send(withRoute(3, ROUTE_O));
  while (!s.out.some((l) => l.id === 3 && l.call)) await new Promise((r) => setTimeout(r, 5));
  answer(s, 3, [], { status: 500 });
  s.send(chat(4, "synthetic"));
  while (!s.out.some((l) => l.id === 4 && l.done)) await new Promise((r) => setTimeout(r, 5));
  for (const id of [1, 2, 3]) assert.deepEqual(s.out.filter((l) => l.id === id).at(-1), { id, error: { kind: "route_failed" } }, String(id));
  s.child.stdin.end();
  assert.equal((await s.waitExit()).code, 0);
});

test("own key: a relay frame that is out of place ends the process, as a bad line does", async () => {
  const s = run();
  s.send(withRoute(1, ROUTE_A));
  await s.lines(1);
  s.send({ id: 7, call: { status: 200 } }); // not this turn's id
  assert.deepEqual(await s.waitExit(), { code: 1, signal: null });
  assert.deepEqual(s.out.at(-1), { id: null, error: { kind: "bad_request" } });
  const t = run();
  t.send({ id: 5, call: { status: 200 } }); // no turn has run: nothing to drop it for
  assert.deepEqual(await t.waitExit(), { code: 1, signal: null });
  const u = run();
  u.send(withRoute(1, ROUTE_A));
  await u.lines(1);
  u.send({ id: 1, call: { status: 200 } });
  u.send({ id: 1, call: { oops: true } });
  assert.deepEqual(await u.waitExit(), { code: 1, signal: null });
});

test("own key: stdin ending during an open call fails the turn, logs it, and exits 0", async () => {
  const s = run();
  let err = "";
  s.child.stderr.on("data", (d) => { err += d; });
  s.send(withRoute(1, ROUTE_A, "personal", "made-up-secret-words"));
  await s.lines(1);
  s.child.stdin.end();
  assert.deepEqual(await s.waitExit(), { code: 0, signal: null });
  assert.deepEqual(s.out.at(-1), { id: 1, error: { kind: "route_failed" } });
  assert.match(err, /"route":"own-key"/);
  assert.match(err, /"model":"model-a"/);
  assert.ok(!err.includes("made-up-secret-words"));
});

test("own key: the idle clock waits for a turn that is still open", async () => {
  const s = run(["--idle-ms=150"]);
  s.send(withRoute(1, ROUTE_A));
  await s.lines(1);
  await new Promise((r) => setTimeout(r, 400));
  assert.equal(s.child.exitCode, null, "still alive while the call is open");
  answer(s, 1, A_OK);
  await s.waitExit(); // now idle
  assert.equal(texts(s.out, 1), "Hi there");
});

test("own key: a request with no route still gets the mock", async () => {
  const s = run();
  s.send(chat(1, "personal"));
  while (!s.out.some((l) => l.done)) await new Promise((r) => setTimeout(r, 5));
  assert.equal(texts(s.out, 1), SENTENCE);
  assert.ok(!s.out.some((l) => l.call));
  s.child.stdin.end();
  await s.waitExit();
});
