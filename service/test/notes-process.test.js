// The real process running `notes_sync`, spoken to the way the shell speaks to it, with a scripted fake shell.
// Made-up notes only.
import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { spawn } from "node:child_process";
import { fileURLToPath } from "node:url";
import { CONN, note, params } from "./fixtures/notes.js";

const MAIN = path.join(path.dirname(fileURLToPath(import.meta.url)), "../src/main.ts");
const NOTES = [
  note({ id: "n1", at: 2_000_000, title: "Planning MARKER-TITLE-5521", text: "Priya will send the budget by Friday MARKER-BODY-1." }),
  note({ id: "n2", at: 2_100_000, title: "Retro", attendees: [{ name: "Lee", email: "lee@agency.gov.sg" }] }),
  note({ id: "n3", at: 2_200_000, title: "Offsite", text: "Restricted plans for the offsite." }),
];

function start() {
  const child = spawn(process.execPath, [MAIN, "--idle-ms=20000"], { env: {}, stdio: ["pipe", "pipe", "pipe"] });
  const out = [];
  let err = "";
  let buf = "";
  child.stderr.on("data", (d) => (err += d));
  const exited = new Promise((r) => child.once("exit", (code) => r(code)));
  child.stdout.setEncoding("utf8");
  child.stdout.on("data", (d) => {
    buf += d;
    let i;
    while ((i = buf.indexOf("\n")) >= 0) { out.push(JSON.parse(buf.slice(0, i))); buf = buf.slice(i + 1); }
  });
  const send = (o) => child.stdin.write(JSON.stringify(o) + "\n");
  const until = async (pred) => {
    const t0 = Date.now();
    while (!pred()) {
      if (Date.now() - t0 > 5000) throw new Error("timed out: " + JSON.stringify(out));
      await new Promise((r) => setTimeout(r, 20));
    }
  };
  async function play(request, { model = "go", end = "kept" } = {}) {
    let at = out.length;
    send(request);
    const seen = [];
    for (;;) {
      await until(() => out.length > at);
      const l = out[at++];
      seen.push(l);
      if (l.error || l.done) return seen;
      if (!l.ask) continue;
      const { seq } = l.ask;
      const q = l.ask.line;
      if (q?.notes === "list") send({ answer: seq, reply: { ok: true, notes: NOTES.filter((n) => n.at >= q.after_ms).map((n) => ({ id: n.id, at: n.at })) } });
      else if (q?.notes === "get") send({ answer: seq, reply: { ok: true, note: NOTES.find((n) => n.id === q.id) } });
      else if (l.ask.model === "begin") send(model === "go" ? { answer: seq, go: true } : { answer: seq, refused: model, resumes_at: 1234 });
      else if (l.ask.model === "end") send(end === "kept" ? { answer: seq, kept: true } : { answer: seq, refused: "stopped" });
    }
  }
  return { child, out, play, send, exited, errText: () => err };
}

const request = (id, over = {}) => ({ id, method: "notes_sync", params: params(over) });

test("a preview run: no model slot, the filters ran, and no address or note text reaches stderr", async () => {
  const p = start();
  const seen = await p.play(request(1, { confirmed: false }));
  assert.deepEqual(seen.map((l) => Object.keys(l).sort().join()).slice(-2), ["id,result", "done,id"]);
  const asks = seen.filter((l) => l.ask).map((l) => l.ask);
  assert.ok(!asks.some((a) => a.model), "no model call before the user confirms");
  assert.ok(asks.filter((a) => a.line).every((a) => a.line.connection === CONN && ["list", "get"].includes(a.line.notes)));
  const result = seen.find((l) => l.result).result;
  assert.equal(result.preview.kept, 1);
  assert.deepEqual(result.preview.dropped, { address: 1, marking: 1, window: 0 });
  assert.equal(result.proposals.length, 0);
  const text = JSON.stringify(result);
  assert.ok(!text.includes("lee@agency.gov.sg") && !text.includes("priya@example.com"));
  assert.ok(!p.errText().includes("MARKER-") && !p.errText().includes("example.com") && !p.errText().includes("gov.sg"));
  p.child.stdin.end();
  assert.equal(await p.exited, 0);
});

test("a confirmed run: begin then end for the one note that passed; the mock's reply is not JSON, so nothing is made", async () => {
  const p = start();
  const seen = await p.play(request(2));
  assert.deepEqual(seen.filter((l) => l.ask?.model).map((l) => l.ask.model), ["begin", "end"]);
  const result = seen.find((l) => l.result).result;
  assert.equal(result.proposals.length, 0);
  assert.equal(result.counts.model_calls, 1);
  assert.equal(result.counts.rejected, 1);
  assert.ok(!JSON.stringify(seen.filter((l) => !l.ask)).includes("MARKER-BODY"));
  p.child.stdin.end();
  assert.equal(await p.exited, 0);
  assert.ok(!p.errText().includes("MARKER-"));
  assert.match(p.errText(), /"outcome":"ok"/);
});

test("a refused begin ends the run with the shell's word; a reply not kept is dropped", async () => {
  const p = start();
  const a = await p.play(request(3), { model: "capped" });
  assert.equal(a.find((l) => l.result).result.stopped, "capped");
  assert.equal(a.filter((l) => l.ask?.model === "end").length, 0);
  const b = await p.play(request(4), { end: "refused" });
  assert.equal(b.find((l) => l.result).result.stopped, "stopped");
  p.child.stdin.end();
  assert.equal(await p.exited, 0);
});

test("bad params: one bad_request error line, and the process keeps running", async () => {
  const p = start();
  for (const bad of [{ ...params(), extra: 1 }, { ...params(), limit: "5" }, null, []]) {
    assert.deepEqual(await p.play({ id: 7, method: "notes_sync", params: bad }), [{ id: 7, error: { kind: "bad_request" } }]);
  }
  p.child.stdin.end();
  assert.equal(await p.exited, 0);
});

test("the only model call in the notes path is made inside the gate's slot", () => {
  const src = (f) => fs.readFileSync(path.join(path.dirname(MAIN), f), "utf8");
  const notes = src("notes.ts");
  assert.equal([...notes.matchAll(/io\.complete\(/g)].length, 1);
  assert.ok(/io\.slot\(\(signal\) => io\.complete\(text, signal\)\)/.test(notes));
  assert.ok(!/adapter|\.chat\(/.test(notes), "notes.ts reaches the adapter itself");
});
