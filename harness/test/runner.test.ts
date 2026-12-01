// Runs the real stand-in server with a fake executor and a fake browser, to prove the harness resets
// between runs and judges from the stand-in's log. No Chrome, no screen, no accessibility.
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import { spawn, type ChildProcess } from "node:child_process";
import { once } from "node:events";
import { chmodSync, mkdtempSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { createServer as createNetServer, type AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { oneRun, standIn, type Options } from "../src/runner.ts";

const repo = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
let base: string;
let server: ChildProcess;
let o: Options;

async function freePort(): Promise<string> {
  const probe = createNetServer().listen(0, "127.0.0.1");
  await once(probe, "listening");
  const { port } = probe.address() as AddressInfo;
  probe.close();
  await once(probe, "close");
  return String(port);
}

// Ready means our own child says it is listening. /healthz would also be answered by whoever else holds the port.
async function startStandIn(port?: string): Promise<{ server: ChildProcess; base: string }> {
  port ??= await freePort();
  const server = spawn("node", [join(repo, "stand-in/provisioning/server.ts")], { env: { ...process.env, PORT: port }, stdio: ["ignore", "pipe", "pipe"] });
  let stderr = "";
  server.stderr!.on("data", (d) => { stderr += d; });
  await new Promise<void>((ready, fail) => {
    const timer = setTimeout(() => { server.kill("SIGKILL"); fail(new Error(`stand-in did not start: ${stderr}`)); }, 10000);
    server.stdout!.on("data", (d) => { if (String(d).includes("listening on")) { clearTimeout(timer); ready(); } });
    // "close", not "exit": stderr is complete by then.
    server.once("close", (code) => { clearTimeout(timer); fail(new Error(`stand-in exited (${code}) before listening: ${stderr}`)); });
  });
  return { server, base: `http://127.0.0.1:${port}` };
}

before(async () => {
  ({ server, base } = await startStandIn());
  const dir = mkdtempSync(join(tmpdir(), "fake-exec-"));
  const exe = join(dir, "fake-executor");
  writeFileSync(exe, `#!/usr/bin/env node
import { readFileSync } from "node:fs";
const a = process.argv;
const inp = JSON.parse(readFileSync(a[a.indexOf("--inputs") + 1], "utf8"));
const approvals = readFileSync(a[a.indexOf("--approval-file") + 1], "utf8");
if (!approvals.startsWith("y\\n")) process.exit(4);
const mode = process.env.FAKE_MODE;
console.log("step s1: Type");
console.log("  done: s1");
if (mode === "stop") { console.log("run stopped: step s2 diverged"); console.log("  reason: element not found"); process.exit(2); }
if (mode === "wrong") inp.role = "Admin Clerk";
const body = new URLSearchParams(inp);
const r = await fetch("${base}/accounts", { method: "POST", headers: { "content-type": "application/x-www-form-urlencoded" }, body });
process.exit(r.ok ? 0 : 1);
`);
  chmodSync(exe, 0o755);
  o = {
    base, executor: exe, taskPath: "unused", chrome: "unused", runTimeoutMs: 20000, probeReady: false,
    launchBrowser: () => spawn("sleep", ["60"], { stdio: "ignore" }),
  };
});

after(() => { server?.kill("SIGTERM"); });

test("two stand-ins started at once each get their own port and server", async () => {
  const [a, b] = await Promise.all([startStandIn(), startStandIn()]);
  try {
    assert.notEqual(a.base, b.base);
    a.server.kill("SIGTERM");
    await once(a.server, "exit");
    assert.deepEqual(await standIn(b.base, "/api/accounts"), { accounts: [] });
  } finally {
    a.server.kill("SIGTERM");
    b.server.kill("SIGTERM");
  }
});

test("a port someone else holds fails the start, even when they answer /healthz", async () => {
  const stranger = createServer((_req, res) => res.end("{}"));
  stranger.listen(0, "127.0.0.1");
  await once(stranger, "listening");
  const taken = String((stranger.address() as AddressInfo).port);
  try {
    await assert.rejects(async () => (await startStandIn(taken)).server.kill("SIGTERM"), /stand-in exited.*EADDRINUSE/s);
  } finally {
    stranger.close();
  }
});

test("a correct run passes and records step times", async () => {
  process.env.FAKE_MODE = "ok";
  const r = await oneRun(o, "", 1);
  assert.equal(r.outcome, "pass", r.reason);
  assert.equal(r.stepMs.length, 1);
});

test("the stand-in is reset between runs: each run sees only its own account", async () => {
  process.env.FAKE_MODE = "ok";
  await oneRun(o, "", 1);
  const r = await oneRun(o, "", 2);
  assert.equal(r.outcome, "pass", r.reason);
  assert.equal((await standIn(base, "/api/accounts")).accounts.length, 1);
});

test("wrong data submitted is a fail", async () => {
  process.env.FAKE_MODE = "wrong";
  // run 1 has role "Form Teacher" (index 1), so Admin Clerk differs
  const r = await oneRun(o, "", 1);
  assert.equal(r.outcome, "fail");
  assert.match(r.reason, /wrong data/);
});

test("a stop at divergence with nothing created is a stop, with the executor's reason", async () => {
  process.env.FAKE_MODE = "stop";
  const r = await oneRun(o, "?rename=1", 1);
  assert.equal(r.outcome, "stop");
  assert.match(r.reason, /element not found/);
});
