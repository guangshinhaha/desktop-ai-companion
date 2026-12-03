// TD §2H test 3: replies stream, and the engine costs nothing when idle.
import assert from "node:assert/strict";
import test from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import { piEngine } from "../engine.ts";
import { counted, live } from "./helpers.js";

const IDLE_MS = Number(process.env.IDLE_MS ?? 30000);
const HELLO = [{ role: "user", content: "Made-up question." }];

/** Entries of `now` that `before` does not account for. */
function added(before, now) {
  const left = [...before];
  return now.filter((kind) => {
    const at = left.indexOf(kind);
    if (at < 0) return true;
    left.splice(at, 1);
    return false;
  });
}

test("the first chunk arrives while the route is still replying", { timeout: 10_000 }, async () => {
  let release;
  const gate = new Promise((resolve) => (release = resolve));
  let finished = false;
  const { adapter } = counted({
    name: "gated",
    async *stream() {
      yield "one ";
      await gate;
      yield "two ";
      finished = true;
    },
  });
  const reply = piEngine(adapter).chat(HELLO, "official-open", live())[Symbol.asyncIterator]();
  assert.deepEqual(await reply.next(), { value: "one ", done: false });
  assert.equal(finished, false);
  release();
  assert.deepEqual(await reply.next(), { value: "two ", done: false });
  assert.deepEqual(await reply.next(), { value: undefined, done: true });
  assert.equal(finished, true);
});

test(`after a reply, ${IDLE_MS} ms idle opens nothing and uses under 50 ms of CPU`, { timeout: IDLE_MS + 10_000 }, async (t) => {
  await sleep(100); // let the runner's own start-up settle
  const before = process.getActiveResourcesInfo();
  const { adapter } = counted();
  for await (const _ of piEngine(adapter).chat(HELLO, "official-open", live()));
  await sleep(100);
  const cpu = process.cpuUsage();
  const waiting = sleep(IDLE_MS);
  const during = process.getActiveResourcesInfo();
  await waiting;
  const used = process.cpuUsage(cpu);
  const ms = (used.user + used.system) / 1000;
  t.diagnostic(`resources before the reply: ${JSON.stringify(before)}`);
  t.diagnostic(`added while idle: ${JSON.stringify(added(before, during))}`);
  t.diagnostic(`CPU over ${IDLE_MS} ms idle: ${ms.toFixed(1)} ms`);
  assert.deepEqual(added(before, during), ["Timeout"], "something beside the wait's own timer is open");
  assert.deepEqual(added(before, process.getActiveResourcesInfo()), []);
  assert.ok(ms < 50, `used ${ms} ms`);
});
