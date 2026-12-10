import test from "node:test";
import assert from "node:assert/strict";
import { configFromEnv, loadConfig } from "../src/config.ts";
import { knownLevel, withinCeiling } from "../src/classification.ts";

const ok = { route: { kind: "stub" }, ceiling: "restricted", models: ["m"] };

test("config loads and rejects bad shapes", () => {
  assert.equal(loadConfig(ok).gate.ceiling, "restricted");
  assert.throws(() => loadConfig({ ...ok, ceiling: "nope" }));
  assert.throws(() => loadConfig({ ...ok, ceiling: undefined }));
  assert.throws(() => loadConfig({ ...ok, models: [] }));
  assert.throws(() => loadConfig({ ...ok, route: { kind: "http" } }));
  assert.throws(() => loadConfig({ ...ok, levels: ["a", "a"], ceiling: "a" }));
  assert.throws(() => loadConfig(null));
});

test("no ceiling is assumed: missing or broken env config refuses to start", () => {
  assert.throws(() => configFromEnv({}));
  assert.throws(() => configFromEnv({ COMPANION_MODEL_CONFIG: "{" }));
  assert.equal(configFromEnv({ COMPANION_MODEL_CONFIG: JSON.stringify(ok) }).models[0], "m");
});

test("withinCeiling orders levels and treats unknown as above", () => {
  const c = loadConfig(ok);
  assert.equal(withinCeiling(c.gate, "official-open"), true);
  assert.equal(withinCeiling(c.gate, "restricted"), true);
  assert.equal(withinCeiling(c.gate, "confidential"), false);
  assert.equal(withinCeiling(c.gate, "__proto__"), false);
  assert.equal(withinCeiling(c.gate, "constructor"), false);
  assert.equal(withinCeiling(c.gate, undefined), false);
});

const mockSet = { route: { kind: "mock" }, accept: ["personal", "synthetic"], models: ["mock"] };

test("a set gate accepts personal and synthetic and nothing else", () => {
  const g = loadConfig(mockSet).gate;
  assert.equal(g.kind, "set");
  assert.equal(withinCeiling(g, "personal"), true);
  assert.equal(withinCeiling(g, "synthetic"), true);
  for (const bad of ["official-open", "official-closed", "secret", "unknown", "", "__proto__", undefined, null, 1, {}, ["synthetic"]]) {
    assert.equal(withinCeiling(g, bad), false, String(bad));
  }
  assert.equal(knownLevel(g, "synthetic"), true);
  assert.equal(knownLevel(g, "official-open"), false);
  assert.equal(knownLevel(loadConfig(ok).gate, "official-open"), true);
});

test("an officer (ladder) config refuses personal and synthetic", () => {
  const c = loadConfig(ok);
  assert.equal(c.gate.kind, "ladder");
  assert.equal(withinCeiling(c.gate, "personal"), false);
  assert.equal(withinCeiling(c.gate, "synthetic"), false);
  assert.throws(() => loadConfig({ ...ok, levels: ["personal", "official-open"], ceiling: "official-open" }));
  assert.throws(() => loadConfig({ ...ok, levels: ["synthetic", "official-open"], ceiling: "official-open" }));
});

test("loadConfig rejects mixed or unsafe gate shapes", () => {
  assert.throws(() => loadConfig({ ...mockSet, levels: ["a"] }), /accept/);
  assert.throws(() => loadConfig({ ...mockSet, ceiling: "synthetic" }));
  assert.throws(() => loadConfig({ ...mockSet, accept: ["personal", "official-open"] }));
  assert.throws(() => loadConfig({ ...mockSet, accept: [] }));
  assert.throws(() => loadConfig({ ...mockSet, accept: ["personal", "personal"] }));
  assert.throws(() => loadConfig({ ...mockSet, accept: "personal" }));
  assert.throws(() => loadConfig({ ...ok, route: { kind: "mock" } }), /mock/);
  assert.throws(() => loadConfig({ ...mockSet, route: { kind: "stub" } }), /mock/);
});

test("configFromEnv (the officer HTTP path) refuses a set gate and the mock route", () => {
  assert.throws(() => configFromEnv({ COMPANION_MODEL_CONFIG: JSON.stringify({ route: { kind: "mock" }, accept: ["personal"], models: ["m"] }) }));
  assert.throws(() => configFromEnv({ COMPANION_MODEL_CONFIG: JSON.stringify({ ...ok, accept: ["personal"] }) }));
  assert.throws(() => configFromEnv({ COMPANION_MODEL_CONFIG: JSON.stringify({ ...ok, route: { kind: "mock" } }) }));
  assert.equal(configFromEnv({ COMPANION_MODEL_CONFIG: JSON.stringify(ok) }).gate.kind, "ladder");
});

// #87: nothing the caller holds, or does to the loaded config, may move the ceiling.
test("#87: the loaded ladder cannot be changed through the raw input or the config", () => {
  const raw = { route: { kind: "stub" }, levels: ["official-open", "official-closed", "restricted"], ceiling: "official-closed", models: ["m"] };
  const cfg = loadConfig(raw);
  const answers = () => ["official-open", "official-closed", "restricted"].map((l) => withinCeiling(cfg.gate, l));
  const before = answers();
  assert.deepEqual(before, [true, true, false]);
  raw.levels.reverse();
  raw.models.push("evil");
  raw.ceiling = "restricted";
  assert.deepEqual(answers(), before);
  assert.deepEqual([...cfg.models], ["m"]);
  const tryIt = (f) => { try { f(); } catch { /* strict mode throws; either way nothing may change */ } };
  tryIt(() => { cfg.ceiling = "restricted"; });
  tryIt(() => { cfg.gate.ceiling = "restricted"; });
  tryIt(() => { cfg.gate = { kind: "set", accept: ["personal"] }; });
  tryIt(() => cfg.gate.levels.push("restricted2"));
  tryIt(() => cfg.models.push("evil"));
  tryIt(() => { cfg.gate.levels[0] = "restricted"; });
  assert.deepEqual(answers(), before);
  assert.equal(withinCeiling(cfg.gate, "restricted2"), false);
  assert.ok(Object.isFrozen(cfg) && Object.isFrozen(cfg.gate) && Object.isFrozen(cfg.gate.levels) && Object.isFrozen(cfg.models));
});

test("#87: the loaded set cannot be changed either", () => {
  const raw = { route: { kind: "mock" }, accept: ["synthetic"], models: ["mock"] };
  const cfg = loadConfig(raw);
  raw.accept.push("personal");
  const tryIt = (f) => { try { f(); } catch { /* see above */ } };
  tryIt(() => cfg.gate.accept.push("personal"));
  tryIt(() => { cfg.gate.accept = ["personal"]; });
  assert.equal(withinCeiling(cfg.gate, "personal"), false);
  assert.equal(withinCeiling(cfg.gate, "synthetic"), true);
  assert.ok(Object.isFrozen(cfg.gate) && Object.isFrozen(cfg.gate.accept));
});

test("a list with its own iterator is copied by index and the copy is what is checked", () => {
  const accept = ["synthetic"];
  Object.defineProperty(accept, Symbol.iterator, { value: function* () { yield "secret"; } });
  const cfg = loadConfig({ route: { kind: "mock" }, accept, models: ["m"] });
  assert.deepEqual(cfg.gate.accept.slice(), ["synthetic"]);
});
