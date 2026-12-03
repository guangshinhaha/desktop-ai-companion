// The local date parser for typed to-dos (#163, TD 2B): no model, no network. Made-up text only.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const D = require("../dates.js");

const NOW = new Date(2026, 11, 3, 10, 0); // a Thursday
const parse = (t, now = NOW) => D.parseTodo(t, now);
const when = (epoch) => {
  const d = new Date(epoch * 1000);
  return [d.getFullYear(), d.getMonth() + 1, d.getDate(), d.getHours(), d.getMinutes()];
};
const is = (text, title, due, now) => {
  const p = parse(text, now);
  assert.ok(p, `${text}: a to-do`);
  assert.deepEqual([p.title, when(p.due), p.recognised, p.needsTime], [title, due, true, false], text);
};

test("remind me with a weekday: title, and 09:00 that day", () => {
  is("remind me Friday to send the return", "send the return", [2026, 12, 4, 9, 0]);
  is("Remind me to send the return on Friday.", "send the return", [2026, 12, 4, 9, 0]);
  is("Remind me, tomorrow at 3pm, to send the return", "send the return", [2026, 12, 4, 15, 0]);
});

test("a line ending in a date is a to-do", () => {
  is("call the made-up vendor tomorrow 3pm", "call the made-up vendor", [2026, 12, 4, 15, 0]);
  is("call the made-up vendor at 3pm tomorrow", "call the made-up vendor", [2026, 12, 4, 15, 0]);
  is("call the made-up vendor tomorrow at 15:00", "call the made-up vendor", [2026, 12, 4, 15, 0]);
  is("call the made-up vendor tomorrow 3:30 pm", "call the made-up vendor", [2026, 12, 4, 15, 30]);
  is("pay the made-up bill 5 Dec", "pay the made-up bill", [2026, 12, 5, 9, 0]);
  is("pay the made-up bill by Dec 5", "pay the made-up bill", [2026, 12, 5, 9, 0]);
  is("pay the made-up bill 5th December 2027", "pay the made-up bill", [2027, 12, 5, 9, 0]);
  is("water the made-up plants today 12pm", "water the made-up plants", [2026, 12, 3, 12, 0]);
});

test("a day and month already past rolls to next year; a weekday said on that day means next week", () => {
  is("file the made-up claim 1 Dec", "file the made-up claim", [2027, 12, 1, 9, 0]);
  is("remind me Thursday to water the plants", "water the plants", [2026, 12, 10, 9, 0]);
});

test("no title is left empty for a question", () => {
  const bare = parse("remind me");
  assert.deepEqual([bare.title, bare.due, bare.recognised, bare.remindMe], ["", null, false, true]);
  is("tomorrow 3pm", "", [2026, 12, 4, 15, 0]);
  is("5 Dec", "", [2026, 12, 5, 9, 0]);
  is("Friday", "", [2026, 12, 4, 9, 0]);
});

test("remind me with no date keeps the title and asks", () => {
  const p = parse("remind me to water the plants");
  assert.deepEqual([p.title, p.due, p.recognised, p.needsTime, p.remindMe], ["water the plants", null, false, false, true]);
});

test("what the parser cannot be sure of is a question, never a guess", () => {
  for (const t of [
    "remind me to send it next Friday",
    "remind me every Friday to send the return",
    "remind me to read the Friday report",
    "remind me to pay 31 Feb",
    "remind me to pay 5 Dec 2025",
  ]) {
    const p = parse(t);
    assert.deepEqual([p.due, p.recognised], [null, false], t);
    assert.ok(p.title, t);
  }
  assert.deepEqual([parse("next Friday").title, parse("remind me next Friday").title], ["", ""]);
  for (const t of ["remind me tomorrow at 3 to call", "remind me to call tomorrow at 3"]) {
    const p = parse(t);
    assert.deepEqual([p.due, p.needsTime], [null, true], t);
  }
});

test("today with no time, or a time already gone, asks for the time", () => {
  const late = parse("remind me today to water the plants");
  assert.deepEqual([late.title, late.due, late.recognised, late.needsTime], ["water the plants", null, true, true]);
  is("remind me today to water the plants", "water the plants", [2026, 12, 3, 9, 0], new Date(2026, 11, 3, 8, 0));
  assert.equal(parse("remind me today 8am to water the plants").needsTime, true);
  assert.equal(parse("water the plants 3 Dec").needsTime, true);
});

test("questions, chat verbs and plain text are not to-dos", () => {
  for (const t of [
    "draft a note to the team", "what is due today", "draft the minutes for 5 Dec", "Summarise the news from today",
    "is the report due Friday", "can you move it to tomorrow", "send the return Friday?", "hello",
    "what happened last Friday", "the minutes from last Friday", "run the stand-up every Friday",
    "tomorrow's agenda", "we sat",
  ]) assert.equal(parse(t), null, t);
});

test("format spells the date out, with the year when it is not this one", () => {
  const e = (...a) => new Date(...a).getTime() / 1000;
  assert.equal(D.format(e(2026, 11, 4, 15, 0), NOW), "Fri 4 Dec, 3:00 pm");
  assert.equal(D.format(e(2026, 11, 4, 0, 5), NOW), "Fri 4 Dec, 12:05 am");
  assert.equal(D.format(e(2027, 11, 1, 9, 0), NOW), "Wed 1 Dec 2027, 9:00 am");
});

test("snooze is until tomorrow at 09:00", () => {
  assert.deepEqual(when(D.tomorrowNine(NOW)), [2026, 12, 4, 9, 0]);
  assert.deepEqual(when(D.tomorrowNine(new Date(2026, 11, 31, 23, 0))), [2027, 1, 1, 9, 0]);
});
