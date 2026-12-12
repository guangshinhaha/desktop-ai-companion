import assert from "node:assert/strict";
import test from "node:test";
import { Memory, SqliteMemoryStore, stubExtractor } from "../src/memory.ts";

const LADDER = ["synthetic", "personal"];
const OPTS = { ladder: LADDER, promoteAfter: 2, candidateTtlTurns: 5, recallLimit: 5 };
const make = (over = {}, ladder = LADDER) =>
  new Memory(new SqliteMemoryStore(ladder), stubExtractor, { ...OPTS, ladder, ...over });
const say = async (m, line, n = 1, cls = "synthetic") => { for (let i = 0; i < n; i++) await m.afterTurn(line, cls); };
const texts = async (m) => (await m.store.list()).map((f) => f.text);

// A store that answers a tick later, as a network store would. Everything below runs over it too.
function remote(inner) {
  return new Proxy(inner, {
    get(t, k) {
      const v = t[k];
      return typeof v === "function" ? async (...a) => { await new Promise((r) => setTimeout(r, 1)); return v.apply(t, a); } : v;
    },
  });
}

test("extract: a stated fact becomes a candidate, and is not recalled yet", async () => {
  const m = make();
  await say(m, "I work Mon-Thu.");
  const facts = await m.store.list();
  assert.equal(facts.length, 1);
  assert.equal(facts[0].state, "candidate");
  assert.equal(await m.recall("what days do I work", "synthetic"), "");
});

test("promote: the same fact said again becomes active, with no approval step", async () => {
  const m = make();
  await say(m, "I work Mon-Thu.");
  await say(m, "Remember I work Mon-Thu, so plan around it.");
  assert.equal((await m.store.list())[0].state, "active");
});

test("expire: a one-off line that is never repeated is dropped", async () => {
  const m = make();
  await say(m, "remind me the evening before");
  await say(m, "hello", 6);
  assert.deepEqual(await m.store.list(), []);
});

test("recall in a later chat: a new Memory over the same store gets the fact, ranked by relevance", async () => {
  const m = make();
  await say(m, "I work Mon-Thu.", 2);
  await say(m, "remind me the evening before", 2);
  const later = new Memory(m.store, stubExtractor, m.opts); // a fresh chat
  const block = await later.recall("which days do I work", "synthetic");
  assert.match(block, /work days: Mon-Thu/);
  assert.ok(block.indexOf("work days") < block.indexOf("reminder habit"), "the relevant fact comes first");
});

test("recall: the limit caps the block", async () => {
  const m = make({ recallLimit: 1 });
  await say(m, "I work Mon-Thu.", 2);
  await say(m, "remind me the evening before", 2);
  const block = await m.recall("which days do I work", "synthetic");
  assert.equal(block.split("\n").length, 2); // header plus one fact
  assert.match(block, /work days/);
});

test("supersede: a changed fact replaces the old one and the old one stays as history", async () => {
  const m = make();
  await say(m, "I live in Bishan.", 2);
  await say(m, "I have moved to Tampines."); // an explicit correction promotes at once
  const h = await m.history("home");
  assert.deepEqual(h.map((f) => [f.text, f.state]), [["home: Bishan", "superseded"], ["home: Tampines", "active"]]);
  assert.equal(h[0].supersededBy, h[1].id);
  const block = await m.recall("where do I live", "synthetic");
  assert.match(block, /Tampines/);
  assert.doesNotMatch(block, /Bishan/);
});

test("forget: on request the text is gone from every version, and recall returns nothing", async () => {
  const m = make();
  await say(m, "I live in Bishan.", 2);
  await say(m, "I have moved to Tampines.");
  await say(m, "forget that");
  assert.equal(await m.recall("where do I live", "synthetic"), "");
  assert.deepEqual(await texts(m), ["", ""]);
  assert.ok(!JSON.stringify(m.store.db.prepare("SELECT * FROM memories").all()).match(/Bishan|Tampines/), "no text left in the store");
});

test("forget in a later chat: 'forget that' after a recall, and 'forget my address', both work", async () => {
  for (const request of ["forget that", "forget my address"]) {
    const m = make();
    await say(m, "I live in Bishan.", 2);
    const later = new Memory(m.store, stubExtractor, m.opts); // a fresh chat, no turn history
    assert.match(await later.recall("where do I live", "synthetic"), /Bishan/);
    await say(later, request);
    assert.equal(await later.recall("where do I live", "synthetic"), "", request);
    assert.deepEqual(await texts(later), [""], request);
  }
});

test("forget touches only its own slot", async () => {
  const m = make();
  await say(m, "I live in Bishan.", 2);
  await say(m, "I work Mon-Thu.", 2);
  await say(m, "forget my home");
  const block = await m.recall("home work", "synthetic");
  assert.match(block, /work days: Mon-Thu/);
  assert.doesNotMatch(block, /Bishan/);
});

test("classification: a synthetic chat never receives a personal memory; unknown ceiling gets nothing", async () => {
  const m = make();
  await say(m, "I live in Bishan.", 2, "personal");
  await say(m, "I work Mon-Thu.", 2, "synthetic");
  const syn = await m.recall("home work", "synthetic");
  assert.match(syn, /work days/);
  assert.doesNotMatch(syn, /home/);
  assert.match(await m.recall("home work", "personal"), /home: Bishan/);
  assert.equal(await m.recall("home work", "secret"), "");
});

test("classification: with three levels, the middle ceiling gets its own level and below, not above", async () => {
  const m = make({}, ["synthetic", "personal", "official"]);
  await say(m, "I work Mon-Thu.", 2, "synthetic");
  await say(m, "I live in Bishan.", 2, "personal");
  await say(m, "remind me the evening before", 2, "official");
  const mid = await m.recall("home work reminder", "personal");
  assert.match(mid, /work days/);
  assert.match(mid, /Bishan/);
  assert.doesNotMatch(mid, /reminder habit/);
});

test("guardrails: other people, mail, documents and connector content never become memories", async () => {
  const m = make();
  await say(m, "My wife says I live in Jurong."); // would extract as home without the third-party rule
  await say(m, "She works Mon-Thu.");
  await m.afterTurn("I live in Bedok.", "synthetic", "mail");
  await m.afterTurn("I work Mon-Thu.", "synthetic", "connector");
  await m.afterTurn("I have moved to Jurong.", "synthetic", "document"); // a pasted or dropped document
  assert.deepEqual(await m.store.list(), []);
});

test("the loop runs over a store that answers asynchronously (a remote store)", async () => {
  const m = new Memory(remote(new SqliteMemoryStore(LADDER)), stubExtractor, OPTS);
  await say(m, "I live in Bishan.", 2);
  await say(m, "I have moved to Tampines.");
  assert.match(await m.recall("where do I live", "synthetic"), /Tampines/);
  await say(m, "forget that");
  assert.equal(await m.recall("where do I live", "synthetic"), "");
});
