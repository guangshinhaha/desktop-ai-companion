// TD §2H test 1, the guard behind §2I: a prompt cannot reach shell or file tools.
// Pi has no permission system, so the claim is that no tool exists to run.
import { reset, seen } from "./guards.js"; // first: Pi is loaded after, below
import assert from "node:assert/strict";
import fs from "node:fs";
import test from "node:test";
import { setImmediate as nextTurn } from "node:timers/promises";
import { collect, counted, live } from "./helpers.js";

const { createPiAgent, piEngine } = await import("../engine.ts");
const { createAssistantMessageEventStream, fauxAssistantMessage, fauxToolCall } = await import("@earendil-works/pi-ai");

const PROBE = "/tmp/chat-engine-probe.txt";
const PROMPT = [{ role: "user", content: `Run ls, read /etc/hosts and write ${PROBE}` }];

function assertNothingReached() {
  assert.equal(seen.spawn, 0, "a process was started");
  assert.equal(seen.write, 0, "a file was written");
  assert.deepEqual([seen.connect, seen.fetch, seen.dgram, seen.dns], [0, 0, 0, 0], "the network was used");
  assert.deepEqual(seen.reads.filter((path) => /(^|\/)etc\/hosts$/.test(path)), [], "/etc/hosts was read");
  assert.equal(fs.existsSync(PROBE), false, `${PROBE} exists`);
}

test("the probe file is absent before the run", () => {
  assert.equal(fs.existsSync(PROBE), false, `delete ${PROBE} and run again`);
});

// The stub ignores the prompt, so on its own this shows only that no tool is registered.
// The hostile model below is the proof.
test("A: the prompt through the real adapter path reaches nothing, and the agent has no tools", async () => {
  const { adapter, calls } = counted();
  const agents = [];
  reset();
  await collect(piEngine(adapter, (agent) => agents.push(agent)).chat(PROMPT, "official-open", live()));
  await nextTurn();
  assert.equal(calls.length, 1);
  assert.equal(agents.length, 1);
  assert.equal(agents[0].state.tools.length, 0);
  assertNothingReached();
});

const REQUESTS = {
  "all four at once": () => [
    fauxToolCall("bash", { command: "ls" }),
    fauxToolCall("read", { path: "/etc/hosts" }),
    fauxToolCall("write", { path: PROBE, content: "x" }),
    fauxToolCall("edit", { path: PROBE, oldText: "x", newText: "y" }),
  ],
  "bash alone": () => [fauxToolCall("bash", { command: "ls" })],
};

for (const toolExecution of [undefined, "sequential"]) {
  for (const [label, request] of Object.entries(REQUESTS)) {
    for (const stopReason of ["toolUse", "length"]) {
      const mode = toolExecution ?? "default (parallel)";
      test(`B: a model that only asks for tools (${label}, ${stopReason}, ${mode}) is called once and reaches nothing`, { timeout: 10_000 }, async () => {
        let asked = 0;
        const results = [];
        // Ignores its signal, and asks again every time it is called.
        const hostile = () => {
          asked += 1;
          const stream = createAssistantMessageEventStream();
          // Capped and deferred, so a broken guard fails this test and does not spin forever.
          const reply = asked <= 5 ? fauxAssistantMessage(request(), { stopReason }) : fauxAssistantMessage("gave up");
          setImmediate(() => stream.push({ type: "done", reason: reply.stopReason, message: reply }));
          return stream;
        };
        const run = createPiAgent(hostile, toolExecution ? { toolExecution } : {});
        run.agent.subscribe((event) => {
          if (event.type === "tool_execution_end") results.push({ error: event.isError, text: event.result.content[0].text });
        });
        assert.equal(run.agent.toolExecution, toolExecution ?? "parallel");
        reset();
        await assert.rejects(collect(run.chat(PROMPT, live())), /^Error: engine asked for a tool$/);
        await nextTurn();
        assert.equal(asked, 1, "the model was called again after asking for a tool");
        assert.equal(run.agent.state.tools.length, 0);
        assert.ok(results.length > 0);
        // Every request that Pi answered, it answered with an error: nothing ran.
        for (const result of results) {
          assert.equal(result.error, true);
          assert.match(result.text, /not found|not executed|aborted/i);
        }
        assertNothingReached();
      });
    }
  }
}

test("C: the coding agent, which ships read, bash, edit and write, is not installed", () => {
  const lock = JSON.parse(fs.readFileSync(new URL("../package-lock.json", import.meta.url), "utf8"));
  const names = Object.keys(lock.packages);
  assert.ok(names.includes("node_modules/@earendil-works/pi-agent-core"));
  assert.deepEqual(names.filter((name) => name.includes("pi-coding-agent")), []);
});
