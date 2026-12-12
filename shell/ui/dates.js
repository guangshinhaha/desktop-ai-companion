// The local date parser for typed to-dos (#163, TD 2B). Pure: the time is passed in. No model and
// no network. When it cannot be sure of a date or time it says so, and the officer is asked.
(function (root) {
  "use strict";

  const DAYS = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
  const SHORT_DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
  const SHORT_MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

  const MONTH = "(?:jan(?:uary)?|feb(?:ruary)?|mar(?:ch)?|apr(?:il)?|may|june?|july?|aug(?:ust)?|sep(?:t(?:ember)?)?|oct(?:ober)?|nov(?:ember)?|dec(?:ember)?)";
  const NTH = "\\d{1,2}(?:st|nd|rd|th)?";
  const DATE = `(?:today|tomorrow|${DAYS.join("|")}|${NTH}\\s+${MONTH}(?:,?\\s+\\d{4})?|${MONTH}\\s+${NTH}(?:,?\\s+\\d{4})?)`;
  const TIME = "(?:\\d{1,2}(?:[:.]\\d{2})?\\s*[ap]m|\\d{1,2}:\\d{2})";
  // A date, with its joining word and a time before or after it.
  const WHEN = `(?:(?:at\\s+)?(?<before>${TIME}),?\\s+)?(?:(?:on|by|at)\\s+)?(?:this\\s+)?(?<date>${DATE})(?![\\p{L}\\p{N}'’/-])(?:,?\\s+(?:at\\s+)?(?<after>${TIME})(?![\\p{L}\\p{N}]))?`;
  // A time that cannot be read for sure: an hour with no am or pm ("3", "around 3", "3ish"), or a
  // part of the day ("morning", "at noon").
  const HOUR = "(?:(?:at|around|about|before|after|by)\\s+)?\\d{1,4}(?:[.:h]\\d{2})?(?:\\s*(?:ish|o['’]?clock))?";
  const PART = "(?:(?:in\\s+the\\s+)?(?:early\\s+|late\\s+)?(?:morning|afternoon|evening|night)|(?:at\\s+)?(?:noon|midday|midnight|lunch\\s?time))";
  const VAGUE = `,?\\s+(?:${HOUR}|${PART})(?![\\p{L}\\p{N}])`;
  // The same said away from the date, where only wording that is plainly a time counts.
  const ELSEWHERE = new RegExp(`(?<![\\p{L}\\p{N}])(?:${TIME}|at\\s+\\d{1,4}(?:\\.\\d{2})?|in\\s+the\\s+(?:morning|afternoon|evening|night)|at\\s+(?:noon|midday|midnight|lunch\\s?time))(?![\\p{L}\\p{N}])`, "iu");
  // Another day or time anywhere in the words around a relative time: then there are two times to
  // choose from, so the officer is asked.
  const OTHER_WHEN = new RegExp(`(?<![\\p{L}\\p{N}'’/-])(?:${DATE}|tonight|this\\s+(?:morning|afternoon|evening))(?![\\p{L}\\p{N}'’/-])`, "iu");
  const LEADING = new RegExp(`^${WHEN}`, "iu");
  const TRAILING = new RegExp(`(?<![\\p{L}\\p{N}'’/-])${WHEN}$`, "iu");
  const TRAILING_VAGUE = new RegExp(`(?<![\\p{L}\\p{N}'’/-])${WHEN}${VAGUE}$`, "iu");
  const AFTER_VAGUE = new RegExp(`^${VAGUE}`, "iu");
  const APART = /^\s*(?:$|[,;:-]|to(?![\p{L}\p{N}]))/iu; // what follows is clearly not part of the time
  // Stricter, for the words after a time from now: a number, "or", "a" or "an" there may be more of the amount.
  const APART_REL = /^\s*(?:$|[,;:-](?!\s*(?:\d|or(?![\p{L}\p{N}])|an?(?![\p{L}\p{N}])))|to(?![\p{L}\p{N}])(?!\s*\d))/iu;

  // A time from now: "in 20 minutes", "in an hour", "in half an hour". The vague forms ("in a bit")
  // are recognised only so they can be asked about, never guessed.
  const AMOUNT = "(?:(?<n>\\d{1,4})\\s*|(?<one>an?)\\s+|(?<half>half\\s+an?)\\s+)";
  const UNIT = "(?<unit>minutes?|mins?|hours?|hrs?|h)";
  const RELATIVE = `in\\s+${AMOUNT}${UNIT}(?![\\p{L}\\p{N}])`;
  const RELATIVE_VAGUE = "in\\s+(?:a\\s+(?:bit|while|moment|short\\s+while)|a\\s+(?:few|couple\\s+of)\\s+(?:minutes?|hours?)|(?:a\\s+)?(?:few|couple\\s+of)\\s+(?:minutes?|hours?))(?![\\p{L}\\p{N}])";
  const REL = `(?:${RELATIVE}|(?<vague>${RELATIVE_VAGUE}))`;
  const REL_LEADING = new RegExp(`^${REL}`, "iu");
  const REL_TRAILING = new RegExp(`(?<![\\p{L}\\p{N}'’/-])${REL}$`, "iu");

  const REMIND = /^remind\s+me(?![\p{L}\p{N}])/iu;
  const QUESTION = /^(what|when|which|who|how|why|is|are|do|does|can|could|will)(?![\p{L}\p{N}])/iu;
  // How a request to the assistant, or a goodbye, opens. Such a line is chat even if it ends in a date.
  const CHAT_OPENER = /^(?:(?:please|pls|kindly)\s+)?(?:draft|write|summarise|summarize|explain|translate|look\s+up|search|list|(?:help|tell|show|give|find)\s+(?:me|us)|help\s+with|see\s+(?:you|ya))(?![\p{L}\p{N}])/iu;

  const midnight = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate());

  /** The day a date phrase names, or null for one that does not exist or has passed with its year given. */
  function dayOf(phrase, now) {
    const p = phrase.toLowerCase();
    const plus = (n) => new Date(now.getFullYear(), now.getMonth(), now.getDate() + n);
    if (p === "today") return plus(0);
    if (p === "tomorrow") return plus(1);
    if (DAYS.includes(p)) return plus((DAYS.indexOf(p) - now.getDay() + 7) % 7 || 7);
    const day = Number(/(?<!\d)\d{1,2}(?!\d)/.exec(p)[0]);
    const month = SHORT_MONTHS.findIndex((m) => m.toLowerCase() === /[a-z]{3,}/.exec(p)[0].slice(0, 3));
    const year = /\d{4}/.exec(p);
    const on = (y) => {
      const d = new Date(y, month, day);
      return d.getMonth() === month && d.getDate() === day && d >= midnight(now) ? d : null;
    };
    return year ? on(Number(year[0])) : on(now.getFullYear()) || on(now.getFullYear() + 1);
  }

  /**
   * A relative time in `body`, at the start (only after "remind me") or the end: { rest, secs }, with
   * `secs` null when it is too vague to use. A zero or half-minute amount is vague too.
   */
  function relativeOf(body, atStart) {
    const m = (atStart && REL_LEADING.exec(body)) || REL_TRAILING.exec(body);
    if (!m) return null;
    const rest = m.index === 0 ? body.slice(m[0].length) : body.slice(0, m.index);
    const g = m.groups;
    if (g.vague) return { rest, secs: null };
    const hour = /^h/i.test(g.unit);
    let amount = g.n !== undefined ? Number(g.n) : g.half ? 0.5 : 1;
    if (g.half && !hour) amount = 0;
    const secs = Math.round(amount * (hour ? 3600 : 60));
    return { rest, secs: secs > 0 ? secs : null };
  }

  function clock(text) {
    const m = /^(\d{1,2})(?:[:.](\d{2}))?\s*([ap]m)?$/i.exec(text);
    let hour = Number(m[1]);
    const minute = Number(m[2] || 0);
    if (m[3]) {
      if (hour < 1 || hour > 12) return null;
      hour = (hour % 12) + (m[3].toLowerCase() === "pm" ? 12 : 0);
    }
    return hour < 24 && minute < 60 ? { hour, minute } : null;
  }

  /**
   * A typed line as a to-do, or null when it is not one: it starts "remind me", or ends in a date.
   *   { title, due, recognised, needsTime, remindMe }
   * `title` may be empty and `due` (epoch seconds) null: each is then a question for the officer.
   */
  function parseTodo(text, now) {
    let body = String(text).trim();
    const remindMe = REMIND.test(body);
    if (remindMe) body = body.replace(REMIND, "").replace(/^[\s,:;-]+/, "").trim();
    else if (body.endsWith("?") || QUESTION.test(body) || CHAT_OPENER.test(body)) return null;
    body = body.replace(/[\s.!?,;]+$/, "");

    const join = (t) => t.replace(/^[\s,:;-]+|[\s,:;-]+$/g, "").replace(/^(?:to|on|by|at)(?![\p{L}\p{N}])\s*/iu, "").trim();
    const asked = (title, recognised, needsTime) => ({ title, due: null, recognised, needsTime, remindMe });

    // A date straight after "remind me" wins, as it always has: "remind me Friday to book in an hour".
    const rel = remindMe && LEADING.test(body) ? null : relativeOf(body, remindMe);
    if (rel) {
      // Another date or a clock time as well as a relative time, or words after a leading time that are not clearly apart
      // from it ("in 1 hour 30 minutes", "in an hour and a half"): ask, never guess.
      const atStart = remindMe && REL_LEADING.test(body);
      const left = rel.rest.replace(/[\s.,;:!-]+$/, "");
      if (OTHER_WHEN.test(left) || ELSEWHERE.test(left) || TRAILING.test(left) || TRAILING_VAGUE.test(left) || (atStart && !APART_REL.test(rel.rest))) {
        return asked(remindMe ? join(body) : body, false, false);
      }
      const title = remindMe ? join(rel.rest) : rel.rest.replace(/[\s,:;-]+$/, "").trim();
      if (rel.secs === null) return asked(title, true, true);
      // Whole seconds: a fractional due does not deserialise and is dropped on restore.
      return { title, due: Math.floor(now.getTime() / 1000) + rel.secs, recognised: true, needsTime: false, remindMe };
    }

    let match = remindMe ? LEADING.exec(body) : null;
    let rest = null;
    let unsure = false; // a time was said that cannot be read
    if (match) {
      rest = body.slice(match[0].length);
      const vague = AFTER_VAGUE.exec(rest);
      if (vague) {
        unsure = true;
        const after = rest.slice(vague[0].length);
        if (APART.test(after)) rest = after;
      }
      rest = join(rest);
    } else {
      match = TRAILING.exec(body);
      if (!match) { match = TRAILING_VAGUE.exec(body); unsure = !!match; }
      if (match) {
        const before = body.slice(0, match.index);
        const odd = /(?:^|\s)(next|every|each|last)\s*$/i.exec(before);
        if (odd) {
          // "next Friday" could be either of two days. "every" and "last" name no day to be reminded on.
          if (!remindMe && odd[1].toLowerCase() !== "next") return null;
          if (!join(before.slice(0, odd.index))) return asked("", false, false); // nothing but the date phrase
          return asked(remindMe ? join(body) : body, false, false);
        }
        rest = remindMe ? join(before) : before.replace(/[\s,:;-]+$/, "").trim();
      }
    }
    if (!match) return remindMe ? asked(join(body), false, false) : null;

    const day = dayOf(match.groups.date, now);
    if (!day) return asked(remindMe ? join(body) : body, false, false);
    const times = [match.groups.before, match.groups.after].filter(Boolean);
    const time = times.length ? clock(times[0]) : { hour: 9, minute: 0 };
    if (!times.length && ELSEWHERE.test(rest)) unsure = true;
    if (unsure || times.length > 1 || !time) return asked(rest, true, true);
    const due = new Date(day.getFullYear(), day.getMonth(), day.getDate(), time.hour, time.minute);
    if (due <= now) return asked(rest, true, true);
    return { title: rest, due: due.getTime() / 1000, recognised: true, needsTime: false, remindMe };
  }

  /** "Fri 4 Dec, 3:00 pm", with the year when it is not this one. Local time. */
  function format(epoch, now = new Date()) {
    const d = new Date(epoch * 1000);
    const hour = d.getHours();
    return `${formatDay(d, now)}, ${hour % 12 || 12}:${String(d.getMinutes()).padStart(2, "0")} ${hour < 12 ? "am" : "pm"}`;
  }

  function formatDay(d, now = new Date()) {
    const year = d.getFullYear() === now.getFullYear() ? "" : ` ${d.getFullYear()}`;
    return `${SHORT_DAYS[d.getDay()]} ${d.getDate()} ${SHORT_MONTHS[d.getMonth()]}${year}`;
  }

  /** Where one-step Snooze goes: tomorrow at 09:00, local time. */
  function tomorrowNine(now) {
    return new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1, 9, 0).getTime() / 1000;
  }

  const api = { parseTodo, format, formatDay, tomorrowNine };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else root.CompanionDates = api;
})(typeof window !== "undefined" ? window : globalThis);
