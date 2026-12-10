import test from "node:test";
import assert from "node:assert/strict";
import { splitProposals } from "../src/propose.ts";

// Made-up replies only.
async function* feed(chunks, failAfter) {
  for (const c of chunks) yield c;
  if (failAfter) throw new Error("route failed");
}
const run = async (chunks, failAfter) => {
  const out = [];
  for await (const e of splitProposals(feed(chunks, failAfter))) out.push(e);
  return out;
};
const text = (events) => events.filter((e) => "text" in e).map((e) => e.text).join("");
const proposals = (events) => events.filter((e) => "propose" in e).map((e) => e.propose);
const P = (title) => JSON.stringify({ propose: { title } });

test("plain text streams chunk by chunk with nothing held", async () => {
  const seen = [];
  let second = false;
  async function* src() {
    yield "Hello ";
    second = true;
    yield "there.";
  }
  for await (const e of splitProposals(src())) seen.push([e, second]);
  assert.deepEqual(seen, [[{ text: "Hello " }, false], [{ text: "there." }, true]]);
});

test("a line that starts like a proposal but is not one goes out as text the moment it differs", async () => {
  let second = false;
  async function* src() {
    yield '\n{"pr';
    second = true;
    yield "ice";
  }
  const out = [];
  for await (const e of splitProposals(src())) out.push([e, second]);
  assert.deepEqual(out[0], [{ text: "\n" }, false]);
  assert.equal(text(out.map((x) => x[0])), '\n{"price');
  assert.deepEqual(proposals(out.map((x) => x[0])), []);
});

test("a proposal line split across three chunks becomes one proposal and no text", async () => {
  const line = P("Book the venue");
  const events = await run(["Sure.\n", line.slice(0, 5), line.slice(5, 20), line.slice(20) + "\n"]);
  assert.equal(text(events), "Sure.\n");
  assert.deepEqual(proposals(events), [{ title: "Book the venue" }]);
});

test("a proposal at the very start, or at the end with no newline, is found", async () => {
  assert.deepEqual(proposals(await run([P("A") + "\nMore text."])), [{ title: "A" }]);
  assert.deepEqual(proposals(await run(["Done.\n" + P("B")])), [{ title: "B" }]);
});

test("an invalid proposal line is dropped: an extra key, a title that is not a string, broken JSON", async () => {
  for (const bad of [
    '{"propose":{"title":"x"},"extra":1}',
    '{"propose":{"title":"x","action":"open_task"}}',
    '{"propose":{"title":3}}',
    '{"propose":{"title":["x"]}}',
    '{"propose":"x"}',
    '{"propose":[]}',
    '{"propose":{"title":"x"}',
  ]) {
    const events = await run(["Reply.\n" + bad + "\nAfter."]);
    assert.deepEqual(proposals(events), [], bad);
    assert.equal(text(events), "Reply.\nAfter.", bad);
  }
});

test("a second proposal is dropped", async () => {
  const events = await run([P("First") + "\n" + P("Second") + "\n"]);
  assert.deepEqual(proposals(events), [{ title: "First" }]);
  assert.equal(text(events), "");
});

test("a proposal mid-line, indented or inside a code fence stays as text and is never parsed", async () => {
  const cases = [
    "Here you go: " + P("Mid") + "\n",
    "  " + P("Indented") + "\n",
    "```\n" + P("Fenced") + "\n```\n",
  ];
  for (const c of cases) {
    const events = await run([c]);
    assert.deepEqual(proposals(events), [], c);
    assert.equal(text(events), c);
  }
  // After the fence closes, a proposal line counts again.
  assert.deepEqual(proposals(await run(["```\nx\n```\n" + P("After") + "\n"])), [{ title: "After" }]);
});

test("a route that fails while a proposal line is held gives an error and no proposal", async () => {
  const line = P("Half");
  const events = [];
  await assert.rejects(async () => {
    for await (const e of splitProposals(feed(["Ok.\n", line.slice(0, 15)], true))) events.push(e);
  }, /route failed/);
  assert.deepEqual(proposals(events), []);
  assert.equal(text(events), "Ok.\n");
});

test("a {tool: ...} line passes through as text", async () => {
  const c = '{"tool":"bash","command":"ls"}\n';
  const events = await run([c]);
  assert.equal(text(events), c);
  assert.deepEqual(proposals(events), []);
});
