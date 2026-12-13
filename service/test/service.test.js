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
const CHAT_ROOTS = ["chat-adapter.ts", "propose.ts", "turn.ts"].map((f) => path.join(here, "../src", f));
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
  assert.ok(names.includes("chat-adapter.ts") && names.includes("propose.ts") && names.includes("turn.ts") && names.includes("adapter.ts"), names.join());
});

test("a discuss request is answered in text only, and any value but true is bad_request", async () => {
  const s = run();
  s.send({ id: 1, method: "chat", params: { classification: "personal", discuss: true, messages: [{ role: "user", content: "Quoted.\n\nWhy?" }] } });
  await s.lines(4).catch(() => s.out);
  const last = s.out.findIndex((l) => l.done);
  assert.ok(last > 0, JSON.stringify(s.out));
  assert.equal(s.out.slice(0, last).map((l) => l.text).join(""), SENTENCE);
  const bad = [false, "true", 1, null, {}];
  bad.forEach((discuss, i) => s.send({ id: 10 + i, method: "chat", params: { classification: "personal", discuss, messages: [{ role: "user", content: "x" }] } }));
  await s.lines(last + 1 + bad.length);
  assert.deepEqual(s.out.slice(last + 1), bad.map((_, i) => ({ id: 10 + i, error: { kind: "bad_request" } })));
  s.child.stdin.end();
  assert.equal((await s.waitExit()).code, 0);
});
