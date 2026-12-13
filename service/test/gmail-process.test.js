// The real process, spoken to the way the shell speaks to it, with a scripted fake shell. Made-up data only.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { CONN, msg, params } from "./fixtures/gmail.js";

const MAIN = path.join(path.dirname(fileURLToPath(import.meta.url)), "../src/main.ts");
const MARKER_ACCESS = "ya29.MARKER-ACCESS-TOKEN-7731";
const MARKER_REFRESH = "1//MARKER-REFRESH-TOKEN-9942";
const SUBJECT = "Quarterly budget MARKER-SUBJECT-5521";
const THREADS = {
  t1: [msg({ id: "m1", at: 2_000_000, subject: SUBJECT, text: "Please send me the budget MARKER-BODY-1." })],
  t2: [msg({ id: "m2", at: 2_100_000, thread: "t2", text: "I will call you on Friday.", from: "Me <me@example.com>" })],
  t3: [msg({ id: "m3", at: 2_200_000, thread: "t3", text: "boss@agency.gov.sg please look" })],
  t4: [msg({ id: "m4", at: 2_300_000, thread: "t4", text: "Restricted plans" })],
};

function start() {
  const child = spawn(process.execPath, [MAIN, "--idle-ms=20000"], { env: {}, stdio: ["pipe", "pipe", "pipe"] });
  const out = [];
  const sent = [];
  let err = "";
  let buf = "";
  child.stderr.on("data", (d) => (err += d));
  const exited = new Promise((r) => child.once("exit", (code) => r(code)));
  const waiters = [];
  child.stdout.setEncoding("utf8");
  child.stdout.on("data", (d) => {
    buf += d;
    let i;
    while ((i = buf.indexOf("\n")) >= 0) {
      const line = JSON.parse(buf.slice(0, i));
      buf = buf.slice(i + 1);
      out.push(line);
      waiters.splice(0).forEach((w) => w());
    }
  });
  const send = (o) => { const s = JSON.stringify(o); sent.push(s); child.stdin.write(s + "\n"); };
  const until = async (pred) => {
    const t0 = Date.now();
    while (!pred()) {
      if (Date.now() - t0 > 5000) throw new Error("timed out: " + JSON.stringify(out));
      await new Promise((r) => { waiters.push(r); setTimeout(r, 20); });
    }
  };
  /** Plays the shell for one request until `done` or an error line. */
  async function play(request, { model = "go", stopDuring = false, end = "kept" } = {}) {
    const from = out.length;
    send(request);
    const seen = [];
    let at = from;
    for (;;) {
      await until(() => out.length > at);
      const l = out[at++];
      seen.push(l);
      if (l.error || l.done) return seen;
      if (!l.ask) continue;
      const { seq } = l.ask;
      if (l.ask.line) {
        const q = l.ask.line;
        if (q.hash) send({ answer: seq, reply: { ok: true, hashes: q.hash.map((a) => Buffer.from(a.toLowerCase()).toString("hex")) } });
        else if (q.path === "gmail/v1/users/me/threads") send({ answer: seq, reply: { ok: true, status: 200, body: JSON.stringify({ threads: Object.keys(THREADS).map((id) => ({ id })) }) } });
        else send({ answer: seq, reply: { ok: true, status: 200, body: JSON.stringify({ messages: THREADS[q.path.split("/").pop()] }) } });
      } else if (l.ask.model === "begin") {
        if (model === "go") { send({ answer: seq, go: true }); if (stopDuring) send({ stop: true }); }
        else send({ answer: seq, refused: model, resumes_at: 1234 });
      } else if (l.ask.model === "end") {
        send(end === "kept" ? { answer: seq, kept: true } : { answer: seq, refused: "stopped" });
      }
    }
  }
  return { child, out, sent, play, send, until, exited, errText: () => err };
}

const request = (id, over = {}) => ({ id, method: "gmail_sync", params: params(over) });

test("a preview run: the protocol order, no model slot, and no token or stray text anywhere", async () => {
  const p = start();
  const seen = await p.play(request(1, { confirmed: false }));
  assert.deepEqual(seen.map((l) => Object.keys(l).sort().join()).slice(-2), ["id,result", "done,id"]);
  assert.ok(seen.every((l) => l.id === 1));
  const asks = seen.filter((l) => l.ask).map((l) => l.ask);
  assert.deepEqual(asks.map((a) => a.seq), asks.map((_, i) => i + 1), "seq counts up from 1");
  assert.ok(!asks.some((a) => a.model), "no model call before the user confirms");
  assert.equal(asks[0].line.path, "gmail/v1/users/me/threads");
  assert.ok(asks.filter((a) => a.line?.path).every((a) => a.line.method === "GET" && a.line.connection === CONN));
  const result = seen.find((l) => l.result).result;
  assert.equal(result.preview.kept, 2);
  assert.deepEqual(result.preview.dropped, { address: 1, marking: 1, bulk: 0, window: 0 });
  assert.equal(result.proposals.length, 0);
  // The service never receives a token, so none can come out. Mail text appears only in the preview.
  const everything = p.out.map((l) => JSON.stringify(l)).join("\n") + p.errText();
  assert.ok(!everything.includes(MARKER_ACCESS) && !everything.includes(MARKER_REFRESH));
  assert.ok(!p.sent.join("\n").includes("MARKER-ACCESS") && !p.sent.join("\n").includes("MARKER-REFRESH"));
  assert.ok(!p.errText().includes("MARKER-BODY") && !p.errText().includes("MARKER-SUBJECT") && !p.errText().includes("example.com"));
  p.child.stdin.end();
  assert.equal(await p.exited, 0);
});

test("a confirmed run: begin then end for each call; the mock route's reply is not JSON, so nothing is made", async () => {
  const p = start();
  const seen = await p.play(request(2));
  const models = seen.filter((l) => l.ask?.model).map((l) => l.ask.model);
  assert.deepEqual(models, ["begin", "end", "begin", "end"], "two candidate threads, two calls");
  const result = seen.find((l) => l.result).result;
  assert.equal(result.proposals.length, 0);
  assert.equal(result.counts.model_calls, 2);
  assert.equal(result.counts.rejected, 2);
  assert.equal(result.stopped, null);
  // Nothing from the mail except the result's own fields reaches stdout or stderr.
  const text = JSON.stringify(seen.filter((l) => !l.ask));
  assert.ok(!text.includes("MARKER-BODY"));
  p.child.stdin.end();
  assert.equal(await p.exited, 0);
  assert.ok(!p.errText().includes("MARKER-BODY") && !p.errText().includes("MARKER-SUBJECT"));
  assert.match(p.errText(), /"outcome":"ok"/);
});

test("a refused begin ends the run with the shell's word; a reply not kept is dropped", async () => {
  const p = start();
  const a = await p.play(request(3), { model: "capped" });
  const ra = a.find((l) => l.result).result;
  assert.equal(ra.stopped, "capped");
  assert.equal(ra.resumes_at, 1234);
  assert.equal(a.filter((l) => l.ask?.model === "end").length, 0, "no end after a refused begin");
  const b = await p.play(request(4), { end: "refused" });
  const rb = b.find((l) => l.result).result;
  assert.equal(rb.stopped, "stopped");
  assert.equal(rb.counts.model_calls, 0);
  assert.equal(rb.counts.rejected, 0);
  p.child.stdin.end();
  assert.equal(await p.exited, 0);
});

test("a stop line during a call is taken, the end is still sent, and the process goes on", async () => {
  const p = start();
  const seen = await p.play(request(5), { stopDuring: true });
  assert.ok(seen.filter((l) => l.ask?.model === "end").length >= 1);
  assert.ok(seen.some((l) => l.done));
  // A stray stop and a stray answer, with nothing running, change nothing.
  p.send({ stop: true });
  p.send({ answer: 99, reply: {} });
  const chat = { id: 6, method: "chat", params: { classification: "synthetic", messages: [{ role: "user", content: "hello" }] } };
  const c = await p.play(chat);
  assert.ok(c.some((l) => l.text) && c.at(-1).done === true);
  p.child.stdin.end();
  assert.equal(await p.exited, 0);
});

test("bad params: one bad_request error line, and the process keeps running", async () => {
  const p = start();
  for (const bad of [{ ...params(), extra: 1 }, { ...params(), limit: "5" }, null, []]) {
    const seen = await p.play({ id: 7, method: "gmail_sync", params: bad });
    assert.deepEqual(seen, [{ id: 7, error: { kind: "bad_request" } }]);
  }
  const ok = await p.play({ id: 8, method: "chat", params: { classification: "synthetic", messages: [{ role: "user", content: "hi" }] } });
  assert.equal(ok.at(-1).done, true);
  p.child.stdin.end();
  assert.equal(await p.exited, 0);
});

test("a second request while a sync runs is a framing error and the process exits 1", async () => {
  const p = start();
  p.send(request(9));
  await p.until(() => p.out.some((l) => l.ask));
  p.send({ id: 10, method: "chat", params: { classification: "synthetic", messages: [{ role: "user", content: "hi" }] } });
  await p.until(() => p.out.some((l) => l.error));
  assert.deepEqual(p.out.find((l) => l.error), { id: null, error: { kind: "bad_request" } });
  assert.equal(await p.exited, 1);
});

test("stdin ending mid-run ends the process without a hang", async () => {
  const p = start();
  p.send(request(11));
  await p.until(() => p.out.some((l) => l.ask));
  p.child.stdin.end();
  const code = await Promise.race([p.exited, new Promise((_, rej) => setTimeout(() => rej(new Error("hung")), 5000))]);
  assert.ok(code === 0 || code === 1);
});

// #312 item 4: every background model call goes through the shell's gate. In this process that means one
// place makes it (`complete`, in main.ts), one place calls that (inside `slot`, in gmail.ts), and nothing
// else in the mail code reaches the adapter.
test("the only model call in the mail path is made inside the gate's slot", () => {
  const src = (f) => fs.readFileSync(path.join(path.dirname(MAIN), f), "utf8");
  const gmail = src("gmail.ts");
  const calls = [...gmail.matchAll(/io\.complete\(/g)];
  assert.equal(calls.length, 1);
  assert.ok(/io\.slot\(\(signal\) => io\.complete\(text, signal\)\)/.test(gmail), "complete() is called only as the slot's body");
  for (const f of ["gmail.ts", "gmail-filters.ts"]) assert.ok(!/adapter|\.chat\(/.test(src(f)), `${f} reaches the adapter itself`);
  const main = src("main.ts");
  assert.equal([...main.matchAll(/adapter\.chat\(/g)].length, 1, "main.ts has one adapter.chat in complete()");
  assert.ok(!/chatAdapter\.chat/.test(main.slice(main.indexOf("function gmailIo"))), "the mail path does not use the chat engine");
});
