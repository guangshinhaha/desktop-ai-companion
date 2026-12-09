// TD §2H test 4: the engine can be swapped without changing the shell.
// One table of cases over the engine and the §2H fallback, both behind `chat()`.
import assert from "node:assert/strict";
import test from "node:test";
import { BadRequestError, CeilingError } from "../../../model-adapter/src/index.ts";
import { directEngine, piEngine } from "../engine.ts";
import { collect, counted, live } from "./helpers.js";

const HELLO = [{ role: "user", content: "Made-up question about a made-up meeting." }];
const HISTORY = [
  { role: "system", content: "You are a test assistant." },
  { role: "user", content: "First made-up question." },
  { role: "assistant", content: "First made-up answer." },
  { role: "user", content: "Second made-up question." },
];
const MID_SYSTEM = [HISTORY[0], HISTORY[1], HISTORY[2], { role: "system", content: "A second instruction." }, HISTORY[3]];

for (const make of [directEngine, piEngine]) {
  const name = make.name;

  test(`${name}: (a) streams the route's reply with one route call`, async () => {
    const { adapter, calls } = counted();
    const chunks = await collect(make(adapter).chat(HELLO, "official-open", live()));
    assert.deepEqual(chunks, ["Stub ", "reply ", "from ", "stub-small "]);
    assert.equal(calls.length, 1);
  });

  test(`${name}: (b) refuses above the ceiling before any route call`, async () => {
    const { adapter, calls } = counted();
    await assert.rejects(collect(make(adapter).chat(HELLO, "secret", live())), CeilingError);
    assert.equal(calls.length, 0);
  });

  test(`${name}: refuses a malformed list before any route call`, async () => {
    const { adapter, calls } = counted();
    await assert.rejects(collect(make(adapter).chat([], "official-open", live())), BadRequestError);
    assert.equal(calls.length, 0);
  });

  test(`${name}: a route failure reaches the caller as the same error`, async () => {
    const boom = new RangeError("made-up route failure");
    const { adapter, calls } = counted({
      name: "failing",
      async *stream() {
        yield "partial ";
        throw boom;
      },
    });
    const chunks = [];
    await assert.rejects(
      async () => {
        for await (const chunk of make(adapter).chat(HELLO, "official-open", live())) chunks.push(chunk);
      },
      (error) => error === boom,
    );
    assert.deepEqual(chunks, ["partial "]);
    assert.equal(calls.length, 1);
  });

  test(`${name}: cancelling ends the reply and reaches the route`, async () => {
    let routeSignal;
    const { adapter } = counted({
      name: "slow",
      async *stream(req) {
        routeSignal = req.signal;
        yield "one ";
        if (!req.signal.aborted) await new Promise((resolve) => req.signal.addEventListener("abort", resolve));
      },
    });
    const cancel = new AbortController();
    const chunks = [];
    for await (const chunk of make(adapter).chat(HELLO, "official-open", cancel.signal)) {
      chunks.push(chunk);
      cancel.abort();
    }
    assert.deepEqual(chunks, ["one "]);
    assert.equal(routeSignal.aborted, true);
  });

  test(`${name}: an already cancelled call yields nothing`, async () => {
    const { adapter } = counted();
    assert.deepEqual(await collect(make(adapter).chat(HELLO, "official-open", AbortSignal.abort())), []);
  });
}

async function requestFor(make, messages) {
  const { adapter, calls } = counted();
  await collect(make(adapter).chat(messages, "official-open", live()));
  assert.equal(calls.length, 1);
  return calls[0];
}

test("(c) a conversation reaches the route unchanged through Pi", async () => {
  const direct = await requestFor(directEngine, HISTORY);
  assert.deepEqual(direct.messages, HISTORY);
  assert.deepEqual(await requestFor(piEngine, HISTORY), direct);
});

test("(d) a second system message mid-list reaches the route unchanged through Pi", async () => {
  const direct = await requestFor(directEngine, MID_SYSTEM);
  assert.deepEqual(direct.messages, MID_SYSTEM);
  assert.deepEqual(await requestFor(piEngine, MID_SYSTEM), direct);
});

for (const [label, messages] of [
  ["a list ending in an assistant message", HISTORY.slice(0, 3)],
  ["a system message alone", HISTORY.slice(0, 1)],
  ["empty content", [{ role: "system", content: "" }, { role: "assistant", content: "" }, { role: "user", content: "" }]],
]) {
  test(`${label} reaches the route unchanged through Pi`, async () => {
    assert.deepEqual(await requestFor(piEngine, messages), await requestFor(directEngine, messages));
  });
}
