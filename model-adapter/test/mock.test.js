import test from "node:test";
import assert from "node:assert/strict";
import { createModelAdapter } from "../src/adapter.ts";
import { loadConfig } from "../src/config.ts";
import { mockRoute } from "../src/route.ts";

const SENTENCE = "This is a mock reply. No model is connected.";
const cfg = () => loadConfig({ route: { kind: "mock" }, accept: ["personal", "synthetic"], models: ["mock"] });

test("the mock route streams a sentence that says it is a mock", async () => {
  const adapter = createModelAdapter(cfg(), mockRoute());
  const chunks = [];
  for await (const c of adapter.chat({ classification: "synthetic", messages: [{ role: "user", content: "hi" }] }, new AbortController().signal)) chunks.push(c);
  assert.ok(chunks.length > 1, "streams in more than one chunk");
  assert.equal(chunks.join(""), SENTENCE);
  assert.equal(adapter.routeName, "mock");
});

test("the mock route has no recover and stops when aborted", async () => {
  assert.equal(mockRoute().recover, undefined);
  const ac = new AbortController();
  ac.abort();
  const out = [];
  for await (const c of mockRoute().stream({ model: "mock", messages: [], signal: ac.signal })) out.push(c);
  assert.deepEqual(out, []);
});
