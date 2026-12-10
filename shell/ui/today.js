// Today and the task list in the canvas (#163, TD 2D). The order is fixed by code; no model ranks
// it. The list is read when the canvas opens and after a change, never on a timer. Titles are
// personal data: they are drawn as text nodes and kept in memory only.
(function (root) {
  "use strict";

  const D = typeof module !== "undefined" && module.exports ? require("./dates.js") : root.CompanionDates;

  const EMPTY = 'Nothing due today. Type "remind me Friday to …" to add one.';
  const WORK = { not_started: "Not started", working: "Working", waiting_approval: "Waiting for your approval", ready: "Ready", failed: "Failed" };
  const LIVE = ["open", "snoozed", "proposed"];

  // A snoozed item with no due date is due when its snooze passes, so it does not drop out of sight.
  const dueOf = (r) => (r.due_at !== null ? r.due_at : r.woke ? r.snooze_until : null);
  const byDue = (a, b) => (dueOf(a) ?? Infinity) - (dueOf(b) ?? Infinity) || a.id - b.id;

  /** Today's groups in their fixed order, empty ones left out. */
  function groups(rows, now) {
    const t = now.getTime() / 1000;
    const end = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1).getTime() / 1000;
    const unknown = (r) => r.state === "open" && (r.kind === "unfinished" || r.kind === "needs_check");
    const dated = (r) => r.state === "open" && !unknown(r) && dueOf(r) !== null;
    // An item woken with no due date is back for today, not late.
    const late = (r) => dated(r) && r.due_at !== null && r.due_at < t;
    return [
      { title: "Unknown outcomes", rows: rows.filter(unknown) },
      { title: "Overdue", rows: rows.filter(late) },
      { title: "Due today", rows: rows.filter((r) => dated(r) && !late(r) && dueOf(r) < end) },
      { title: "Proposals", rows: rows.filter((r) => r.state === "proposed") },
    ].filter((g) => g.rows.length).map((g) => ({ title: g.title, rows: [...g.rows].sort(byDue) }));
  }

  /** The task list: yours, the assistant's, and what is closed (newest first). */
  function sections(rows) {
    const live = rows.filter((r) => LIVE.includes(r.state));
    return [
      { title: "Yours", rows: live.filter((r) => r.owner === "me").sort(byDue) },
      { title: "The assistant's", rows: live.filter((r) => r.owner === "assistant").sort(byDue) },
      { title: "Closed", rows: rows.filter((r) => !LIVE.includes(r.state)).sort((a, b) => b.id - a.id) },
    ];
  }

  /** The page's calls into Rust. */
  function todayApi(invoke) {
    return {
      expand: () => invoke("expand_canvas"),
      list: () => invoke("items_list"),
      act: (id, action, until) => invoke("item_act", { id, action, until }),
      repeat: (id, every) => invoke("todo_repeat", { id, every }),
      muted: () => invoke("rules_muted"),
      unmute: (rule, subject) => invoke("rule_unmute", { rule, subject }),
    };
  }

  function createToday(doc, api, ui) {
    // ui: { root, now }
    const now = ui.now || (() => new Date());
    let rows = null; // null until the list has been read
    let muted = []; // the series the officer has muted (#164), read with the list
    let view = "today";
    let problem = "";
    const acted = new Map(); // id -> what was just done, kept on its row until the next read
    const busy = new Set();
    let reads = 0;

    function el(tag, text, attrs) {
      const e = doc.createElement(tag);
      if (text) e.textContent = text;
      for (const [k, v] of Object.entries(attrs || {})) e.setAttribute(k, v);
      return e;
    }

    function button(label, press, attrs) {
      const b = el("button", label, { type: "button", ...attrs });
      b.addEventListener("click", press);
      return b;
    }

    async function refresh(keepProblem) {
      const mine = ++reads;
      let read;
      try { read = (await api.list()) || []; } catch (e) { read = null; }
      let mutedRead = null;
      try { mutedRead = (await api.muted()) || []; } catch (e) { mutedRead = null; }
      if (mine !== reads) return; // a later read is on its way
      rows = read;
      if (mutedRead !== null) muted = mutedRead;
      acted.clear();
      if (!keepProblem) problem = "";
      if (read === null) problem = "Could not read your list. Close the canvas and open it again.";
      draw();
    }

    async function loadMuted() {
      try { muted = (await api.muted()) || []; } catch (e) { /* the line stays as it was */ }
    }

    async function repeat(r, every) {
      if (!every || busy.has(r.id)) return;
      busy.add(r.id);
      try {
        await api.repeat(r.id, every);
        problem = "";
        await refresh();
      } catch (e) {
        problem = "Could not make that repeat. The list shows where things stand.";
        await refresh(true);
      } finally {
        busy.delete(r.id);
      }
    }

    async function unmute(m) {
      const key = `unmute:${m.rule}:${m.subject}`;
      if (busy.has(key)) return;
      busy.add(key);
      try {
        await api.unmute(m.rule, m.subject);
        problem = "";
        await refresh();
      } catch (e) {
        problem = "Could not unmute that. The list shows where things stand.";
        await refresh(true);
      } finally {
        busy.delete(key);
      }
    }

    async function act(r, action) {
      if (busy.has(r.id)) return;
      busy.add(r.id);
      const until = action === "snooze" ? D.tomorrowNine(now()) : null;
      try {
        const result = await api.act(r.id, action, until);
        problem = "";
        // Undo and accept move the row elsewhere. The others stay put, so Undo is where the press was.
        if (action === "undo" || action === "accept") await refresh();
        else {
          acted.set(r.id, { state: result.state, until });
          // A dismissal can be the second in a row. The list is not read again, so ask on its own,
          // and the row keeps its Undo.
          if (r.kind === "task_due" && action === "dismiss") await loadMuted();
          draw();
        }
      } catch (e) {
        problem = "Could not do that. The list shows where things stand.";
        await refresh(true);
      } finally {
        busy.delete(r.id);
      }
    }

    function repeatControl(r) {
      const select = el("select", "", { "aria-label": `Repeat: ${r.title}` });
      select.replaceChildren(el("option", "Repeat…", { value: "" }), el("option", "Every week", { value: "weekly" }), el("option", "Every month", { value: "monthly" }));
      select.addEventListener("change", () => repeat(r, select.value));
      return select;
    }

    function mutedLine(m) {
      const line = el("div", "", { class: "muted-line" });
      line.replaceChildren(
        el("p", `Muted: ${m.title}`, { class: "title" }),
        button("Undo", () => unmute(m), { "aria-label": `Undo: muted ${m.title}` }),
      );
      return line;
    }

    function settings() {
      const list = el("ul");
      list.replaceChildren(...muted.map((m) => {
        const li = el("li", "", { "data-state": "muted" });
        const words = el("div", "", { class: "words" });
        words.replaceChildren(el("p", m.title, { class: "title" }), el("p", m.every === "monthly" ? "Repeats every month" : "Repeats every week", { class: "facts" }));
        const steps = el("div", "", { class: "steps" });
        steps.replaceChildren(button("Unmute", () => unmute(m), { "aria-label": `Unmute: ${m.title}` }));
        li.replaceChildren(words, steps);
        return li;
      }));
      return [el("h2", "Muted reminders"), ...(muted.length ? [list] : [el("p", "Nothing is muted", { class: "empty" })])];
    }

    function item(r) {
      const just = acted.get(r.id);
      const state = just ? just.state : r.state;
      const facts = [];
      if (just) {
        facts.push(state === "snoozed" ? `Snoozed until ${D.format(just.until, now())}` : state === "done" ? "Done" : "Dismissed");
      } else {
        if (r.due_at !== null) facts.push(`Due ${D.format(r.due_at, now())}`);
        if (state === "snoozed") facts.push(`Snoozed until ${D.format(r.snooze_until, now())}`);
        if (r.work) facts.push(WORK[r.work] || r.work);
        facts.push(r.closed_why || r.why);
      }
      const step = (label, action) => button(label, () => act(r, action), { "aria-label": `${label}: ${r.title}` });
      let steps;
      if (just) steps = [step("Undo", "undo")];
      else if (state === "open") steps = [step("Done", "done"), step("Snooze", "snooze"), step("Dismiss", "dismiss")];
      else if (state === "proposed") steps = [step("Accept", "accept"), step("Dismiss", "dismiss")];
      else if (state === "snoozed") steps = [step("Done", "done"), step("Dismiss", "dismiss"), step("Undo snooze", "undo")];
      else steps = state === "expired" ? [] : [step("Undo", "undo")];
      const words = el("div", "", { class: "words" });
      words.replaceChildren(el("p", r.title, { class: "title" }), el("p", facts.join(" · "), { class: "facts" }));
      // Only a to-do of yours can start repeating; a repeating item is already a series.
      if (!just && r.kind === "todo" && r.owner === "me" && (state === "open" || state === "snoozed")) steps.push(repeatControl(r));
      const controls = el("div", "", { class: "steps" });
      controls.replaceChildren(...steps);
      const li = el("li", "", { "data-state": state });
      li.replaceChildren(words, controls);
      return li;
    }

    function group(g) {
      const list = el("ul");
      list.replaceChildren(...g.rows.map(item));
      return [el("h2", g.title), list];
    }

    function draw() {
      const tab = (name, label) => button(label, () => { view = name; draw(); refresh(); }, { "aria-pressed": String(view === name) });
      const tabs = el("div", "", { class: "tabs" });
      tabs.replaceChildren(tab("today", "Today"), tab("tasks", "Tasks"), tab("settings", "Settings"));
      const body = [];
      if (problem) body.push(el("p", problem, { class: "problem", role: "alert" }));
      if (view === "settings") body.push(...settings());
      else if (rows !== null) {
        body.push(...muted.map(mutedLine));
        const shown = view === "today" ? groups(rows, now()) : sections(rows).filter((s) => s.title !== "Closed" || s.rows.length);
        if (view === "today" && !shown.length) body.push(el("p", EMPTY, { class: "empty" }));
        body.push(...shown.flatMap(group));
      }
      ui.root.replaceChildren(tabs, ...body);
    }

    api.expand();
    draw();
    refresh();
    return { refresh: () => refresh() };
  }

  const out = { createToday, todayApi, groups, sections };
  if (typeof module !== "undefined" && module.exports) module.exports = out;
  else root.CompanionToday = out;
})(typeof window !== "undefined" ? window : globalThis);
