// A stand-in for the background process, for the shell's tests of the mail follow-up sync (#174) and the idea ask (#183). It speaks
// the same lines as service/src/main.ts (`gmail_sync` in, `ask` lines out, `answer` lines back, then `result`
// and `done`) but does whatever the test's script says, so a test can make it ask for a model slot and hold it,
// or hand back a hostile result. The test writes a copy of this file with CFG filled in. Made-up data only.
import fs from "node:fs";
import readline from "node:readline";

const CFG = /*CFG*/ {};
const log = (o) => fs.appendFileSync(CFG.log, JSON.stringify(o) + "\n");
const send = (o) => process.stdout.write(JSON.stringify(o) + "\n");
let seq = 0;
let pending = null;
let id = null;
let stopSeen = false;
let calls = 0;
const waiting = [];

const rl = readline.createInterface({ input: process.stdin });
rl.on("line", (l) => {
  const v = JSON.parse(l);
  log({ in: v });
  if (v.method === "gmail_sync" || v.method === "ideas" || v.method === "dashboard") {
    id = v.id;
    run().catch((e) => { log({ crashed: String(e) }); process.exit(1); });
    return;
  }
  if (v.stop) { stopSeen = true; return; }
  if (typeof v.answer === "number") { const w = waiting.shift(); if (w) w(v); }
});

const answer = () => new Promise((r) => waiting.push(r));
const ask = async (a) => { const s = ++seq; send({ id, ask: { seq: s, ...a } }); return answer(); };
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

async function run() {
  // One entry of `runs` per request, in order; without `runs` the whole config is the one run.
  const mine = (CFG.runs || [CFG])[calls++] || CFG.runs[CFG.runs.length - 1];
  stopSeen = false;
  for (const step of mine.steps || []) {
    if (step.line) log({ reply: await ask({ line: step.line }) });
    if (step.model) {
      const begin = await ask({ model: "begin" });
      if (begin.go) {
        // Hold the slot, as a real call would, and note a stop that arrives meanwhile.
        const t0 = Date.now();
        while (Date.now() - t0 < (step.hold_ms || 0) && !stopSeen) await pause(20);
        const end = await ask({ model: "end" });
        log({ end: end });
      } else {
        log({ refused: begin });
      }
    }
  }
  send({ id, result: mine.result });
  send({ id, done: true });
}
