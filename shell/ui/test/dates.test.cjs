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

test("a time that cannot be read is asked for, never turned into 09:00", () => {
  for (const [t, title] of [
    ["remind me tomorrow 3 to call mum", "call mum"],
    ["remind me tomorrow, 3, to call mum", "call mum"],
    ["remind me tomorrow 1500 to call mum", "call mum"],
    ["remind me tomorrow 3ish to call mum", "call mum"],
    ["remind me tomorrow around 3 to call mum", "call mum"],
    ["remind me tomorrow morning to call mum", "call mum"],
    ["remind me Friday in the afternoon to call mum", "call mum"],
    ["remind me tomorrow at noon to call mum", "call mum"],
    ["remind me to call mum tomorrow morning", "call mum"],
    ["remind me to call mum tomorrow 3", "call mum"],
    ["call mum tomorrow at 3", "call mum"],
    ["call mum tomorrow 3", "call mum"],
    ["call mum Friday evening", "call mum"],
    // Not clearly apart from the rest, so the words stay in the title for the officer to see.
    ["remind me tomorrow 3 forms are due", "3 forms are due"],
    ["remind me Friday morning briefing prep", "morning briefing prep"],
    // A time said away from the date is not dropped for 09:00 either.
    ["remind me tomorrow to call mum at 3", "call mum at 3"],
    ["remind me tomorrow to call mum at 3pm", "call mum at 3pm"],
    ["remind me tomorrow to call mum in the evening", "call mum in the evening"],
    ["call mum at 3 on Friday", "call mum at 3"],
  ]) {
    const p = parse(t);
    assert.ok(p, `${t}: a to-do`);
    assert.deepEqual([p.title, p.due, p.recognised, p.needsTime], [title, null, true, true], t);
  }
  assert.deepEqual([parse("tomorrow morning").title, parse("tomorrow at 3").title], ["", ""]);
});

test("a number that is plainly not a time leaves 09:00 alone", () => {
  is("remind me Friday 3rd floor booking", "3rd floor booking", [2026, 12, 4, 9, 0]);
  is("remind me tomorrow to buy 3 made-up pens", "buy 3 made-up pens", [2026, 12, 4, 9, 0]);
  is("review made-up chapter 3 tomorrow", "review made-up chapter 3", [2026, 12, 4, 9, 0]);
});

test("a request to chat that ends in a date is not a to-do", () => {
  for (const t of [
    "look up the weather for tomorrow", "help me plan tomorrow", "see you tomorrow", "tell me about today",
    "please show me the plan for Friday", "give us ideas for 5 Dec", "find me a slot tomorrow at 3",
    "search the notes from today", "list what I owe on Friday", "help with the agenda for Friday",
  ]) assert.equal(parse(t), null, t);
  // Only as an opener to the assistant: "tell" or "help" someone else is still a to-do.
  for (const t of ["tell Sam about the made-up meeting tomorrow", "help Sam move the made-up desk Friday"]) assert.ok(parse(t), t);
  assert.ok(parse("remind me tomorrow to look up the weather"), "'remind me' is always a to-do");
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

test("a time from now (#288): whole seconds from the clock, with or without 'remind me'", () => {
  const secs = Math.floor(NOW.getTime() / 1000);
  const NOW_MS = new Date(2026, 11, 3, 10, 0, 7, 456); // milliseconds must not leak into due
  for (const [text, title, ahead] of [
    ["remind me to test in 2 minutes", "test", 120],
    ["remind me in 2 minutes to test", "test", 120],
    ["Remind me in 5 mins, to test.", "test", 300],
    ["test reminder in 2 minutes", "test reminder", 120],
    ["call the made-up vendor in 20 minutes", "call the made-up vendor", 1200],
    ["remind me to test in 1 minute", "test", 60],
    ["remind me to test in a minute", "test", 60],
    ["remind me to test in 3 hours", "test", 10800],
    ["remind me to test in 2 hrs", "test", 7200],
    ["remind me to test in an hour", "test", 3600],
    ["remind me to test in half an hour", "test", 1800],
    ["remind me in an hour", "", 3600],
  ]) {
    for (const [now, base] of [[NOW, secs], [NOW_MS, Math.floor(NOW_MS.getTime() / 1000)]]) {
      const p = parse(text, now);
      assert.ok(p, text);
      assert.deepEqual([p.title, p.due, p.recognised, p.needsTime], [title, base + ahead, true, false], text);
      assert.ok(Number.isInteger(p.due), `${text}: whole seconds`);
    }
  }
});

test("a bare time from now is a due time with no title (the answer to 'When?')", () => {
  const p = parse("in 20 minutes");
  assert.deepEqual([p.title, p.due, p.recognised, p.needsTime], ["", Math.floor(NOW.getTime() / 1000) + 1200, true, false]);
});

test("a vague or zero time from now asks and does not guess", () => {
  for (const text of ["remind me to test in a bit", "remind me to test in a while", "remind me in a few minutes to test",
    "test reminder in a couple of hours", "remind me to test in 0 minutes", "remind me to test in half a minute"]) {
    const p = parse(text);
    assert.ok(p, text);
    assert.deepEqual([p.due, p.recognised, p.needsTime], [null, true, true], text);
    assert.ok(p.title === "test" || p.title === "test reminder", `${text}: title ${p.title}`);
  }
});

test("a leading time with words not clearly apart from it asks, never guesses (#288 review)", () => {
  for (const text of ["remind me in 1 hour 30 minutes to test", "remind me in an hour and a half to test",
    "remind me in 2 hours and 15 minutes to test", "remind me in an hour or two to test", "remind me in 2 hours' time to test",
    "remind me in 1 hour, 30 minutes to test", "remind me in 2 hours to 3 hours to test"]) {
    const p = parse(text);
    assert.ok(p, text);
    assert.deepEqual([p.due, p.recognised, p.needsTime], [null, false, false], text);
  }
});

test("a date with a vague time keeps the words after it as the title (#288 review)", () => {
  const cases = [["remind me tomorrow morning, a call with Ben", "a call with Ben"],
    ["remind me tomorrow morning, 2 copies to print", "2 copies to print"],
    ["remind me tomorrow afternoon - 3 things to buy", "3 things to buy"],
    ["remind me tomorrow at 3, an urgent call", "an urgent call"],
    ["remind me tomorrow at 3 to 5 people", "5 people"]];
  for (const [text, title] of cases) {
    const p = parse(text);
    assert.ok(p, text);
    assert.equal(p.title, title, text);
  }
});

test("a date and a relative time together: a date after 'remind me' wins, any other mix asks (#288 review)", () => {
  const fri9 = new Date(2026, 11, 4, 9, 0).getTime() / 1000;
  const fri15 = new Date(2026, 11, 4, 15, 0).getTime() / 1000;
  for (const [text, title, due] of [
    ["remind me tomorrow 9am to check the oven in 20 minutes", "check the oven in 20 minutes", fri9],
    ["remind me Friday to book a car in half an hour", "book a car in half an hour", fri9],
    ["remind me tomorrow 3pm to check in a bit", "check in a bit", fri15],
  ]) {
    const p = parse(text);
    assert.deepEqual([p.title, p.due], [title, due], text);
  }
  for (const text of ["test reminder tomorrow in 2 hours", "remind me to test tomorrow in 2 hours", "remind me in 20 minutes to call on Friday"]) {
    const p = parse(text);
    assert.ok(p, text);
    assert.equal(p.due, null, text);
  }
});

test("words after 'in' that are not a time from now are left alone", () => {
  assert.equal(parse("meet me in the hall"), null);
  const p = parse("remind me to water the plants in the office");
  assert.deepEqual([p.due, p.recognised], [null, false]);
});

test("another day or a clock time with a trailing relative time asks, never guesses (#288 review round 2)", () => {
  for (const text of ["remind me at 5pm to leave in 10 minutes", "remind me at 3pm that the meeting starts in 10 minutes",
    "remind me next Friday to book a car in half an hour", "remind me tonight to leave in an hour",
    "remind me to call Ben tomorrow about the car in 2 hours", "test reminder tomorrow in 2 hours"]) {
    const p = parse(text);
    assert.ok(p, text);
    assert.equal(p.due, null, text);
    assert.equal(p.recognised, false, text);
  }
});
