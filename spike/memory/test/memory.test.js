import assert from "node:assert/strict";
import test from "node:test";
import { Memory, SqliteMemoryStore, stubExtractor } from "../src/memory.ts";

const LADDER = ["synthetic", "personal"];
const make = (over = {}) =>
  new Memory(new SqliteMemoryStore(LADDER), stubExtractor, { ladder: LADDER, promoteAfter: 2, candidateTtlTurns: 5, recallLimit: 5, ...over });

test("extract: a stated fact becomes a candidate, and is not recalled yet", () => {
  const m = make();
  m.afterTurn("I work Mon-Thu.", "synthetic");
  const facts = m.store.list();
  assert.equal(facts.length, 1);
  assert.equal(facts[0].state, "candidate");
  assert.equal(m.recall("what days do I work", "synthetic"), "");
});

test("promote: the same fact said again becomes active, with no approval step", () => {
  const m = make();
  m.afterTurn("I work Mon-Thu.", "synthetic");
  m.afterTurn("Remember I work Mon-Thu, so plan around it.", "synthetic");
  assert.equal(m.store.list()[0].state, "active");
});

test("expire: a one-off line that is never repeated is dropped", () => {
  const m = make();
  m.afterTurn("remind me the evening before", "synthetic");
  for (let i = 0; i < 6; i++) m.afterTurn("hello", "synthetic");
  assert.deepEqual(m.store.list(), []);
});

test("recall in a later chat: a new Memory over the same store gets the fact, ranked by relevance", () => {
  const m = make();
  for (let i = 0; i < 2; i++) m.afterTurn("I work Mon-Thu.", "synthetic");
  for (let i = 0; i < 2; i++) m.afterTurn("remind me the evening before", "synthetic");
  const later = new Memory(m.store, stubExtractor, m.opts); // a fresh chat
  const block = later.recall("which days do I work", "synthetic");
  assert.match(block, /work days: Mon-Thu/);
  assert.ok(block.indexOf("work days") < block.indexOf("reminder habit"), "the relevant fact comes first");
});

test("supersede: a changed fact replaces the old one and the old one stays as history", () => {
  const m = make();
  for (let i = 0; i < 2; i++) m.afterTurn("I live in Bishan.", "synthetic");
  m.afterTurn("I have moved to Tampines.", "synthetic"); // an explicit correction promotes at once
  const h = m.history("home");
  assert.deepEqual(h.map((f) => [f.text, f.state]), [["home: Bishan", "superseded"], ["home: Tampines", "active"]]);
  assert.equal(h[0].supersededBy, h[1].id);
  const block = m.recall("where do I live", "synthetic");
  assert.match(block, /Tampines/);
  assert.doesNotMatch(block, /Bishan/);
});

test("forget: on request the text is gone from every version, and recall returns nothing", () => {
  const m = make();
  for (let i = 0; i < 2; i++) m.afterTurn("I live in Bishan.", "synthetic");
  m.afterTurn("I have moved to Tampines.", "synthetic");
  m.afterTurn("forget that", "synthetic");
  assert.equal(m.recall("where do I live", "synthetic"), "");
  assert.deepEqual(m.store.list().map((f) => f.text), ["", ""]);
  assert.ok(!JSON.stringify(m.store.db.prepare("SELECT * FROM memories").all()).match(/Bishan|Tampines/), "no text left in the store");
});

test("classification: a synthetic chat never receives a personal memory; unknown ceiling gets nothing", () => {
  const m = make();
  for (let i = 0; i < 2; i++) m.afterTurn("I live in Bishan.", "personal");
  for (let i = 0; i < 2; i++) m.afterTurn("I work Mon-Thu.", "synthetic");
  const syn = m.recall("home work", "synthetic");
  assert.match(syn, /work days/);
  assert.doesNotMatch(syn, /home/);
  assert.match(m.recall("home work", "personal"), /home: Bishan/);
  assert.equal(m.recall("home work", "secret"), "");
});

test("guardrails: other people, mail and connector content never become memories", () => {
  const m = make();
  m.afterTurn("My wife lives in Jurong.", "synthetic");
  m.afterTurn("She works Mon-Thu.", "synthetic");
  m.afterTurn("I live in Bedok.", "synthetic", "mail");
  m.afterTurn("I work Mon-Thu.", "synthetic", "connector");
  assert.deepEqual(m.store.list(), []);
});
