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

  /** Today's progress line: how many of the items due today are done. Overdue ones from earlier days are not counted,
   *  because the list gives no closing time and the count would go backwards. */
  function progress(rows, now) {
    const start = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime() / 1000;
    const end = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1).getTime() / 1000;
    const today = rows.filter((r) => r.due_at !== null && r.due_at >= start && r.due_at < end && (r.state === "open" || r.state === "done"));
    return { done: today.filter((r) => r.state === "done").length, total: today.length };
  }

  /** The item a clicked notification names: `#item=42` in the page's address. Anything else is nobody. */
  function focusFromHash(hash) {
    const m = /^#item=([1-9][0-9]{0,15})$/.exec(String(hash || ""));
    return m ? Number(m[1]) : null;
  }

  /** `HH:MM` from minutes after midnight, and back. A time that is not `HH:MM` is `null`. */
  const toTime = (min) => (min === null || min === undefined ? "" : `${String(Math.floor(min / 60)).padStart(2, "0")}:${String(min % 60).padStart(2, "0")}`);
  function fromTime(text) {
    const m = /^([01][0-9]|2[0-3]):([0-5][0-9])$/.exec(String(text || ""));
    return m ? Number(m[1]) * 60 + Number(m[2]) : null;
  }

  /** The page's calls into Rust. */
  function todayApi(invoke) {
    return {
      expand: () => invoke("expand_canvas"),
      list: () => invoke("items_list"),
      act: (id, action, until) => invoke("item_act", { id, action, until }),
      repeat: (id, every) => invoke("todo_repeat", { id, every }),
      ideaRepeat: (id, every) => invoke("idea_repeat", { id, every }),
      muted: () => invoke("rules_muted"),
      unmute: (rule, subject) => invoke("rule_unmute", { rule, subject }),
      notifyGet: () => invoke("notify_settings_get"),
      notifySet: ({ hideNames, quietFrom, quietTo }) => invoke("notify_settings_set", { hideNames, quietFrom, quietTo }),
      notifyStatus: () => invoke("notify_status"),
      taskAdd: (title, classification) => invoke("assistant_task_add", { title, classification }),
      taskStart: (id) => invoke("assistant_task_start", { id }),
      taskOutput: (id) => invoke("assistant_task_output", { id }),
      // The prototype's main window only (#173): the officer page never calls these.
      connections: () => invoke("connections_view"),
      connect: (label) => invoke("connection_add", { label }),
      pause: (paused) => invoke("connections_pause", { paused }),
      disconnect: (id) => invoke("connection_remove", { id }),
    };
  }

  function createToday(doc, api, ui) {
    // ui: { root, now, focus, scrollTo, onView, onRows, classification } (focus: the item a clicked notification names;
    // classification: the level the officer chose, for a task they give the assistant)
    const now = ui.now || (() => new Date());
    let focus = ui.focus || null;
    let focusPending = focus !== null; // the view moves to the item once, then the officer is on their own
    let notifyRead = false;
    let notify = null; // { hide_names, quiet_from, quiet_to }, read when Settings shows
    let permission = "";
    // Connections (#173), read only in the prototype's main window: { paused, connections: [...] }, or null.
    let conns = null;
    let connsRead = false;
    let connecting = false;
    let confirming = null; // the id whose "Disconnect and delete" is waiting for a second press
    let connectProblem = "";
    let removeNote = "";
    let rows = null; // null until the list has been read
    let muted = []; // the series the officer has muted (#164), read with the list
    let view = "today";
    let problem = "";
    const acted = new Map(); // id -> what was just done, kept on its row until the next read
    const busy = new Set();
    const drafts = new Map(); // id -> the draft an assistant task made, shown while its row is open
    let newTask = ""; // what is typed in the "give the assistant a task" box, kept across redraws
    const choosing = new Set(); // idea cards showing their schedule step (#182)
    let reads = 0;

    /** Only the prototype's main page asks (its body says so); the officer canvas page never shows connections. */
    const mainWindow = () => Boolean(doc.body && doc.body.dataset && doc.body.dataset.window === "main");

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
      if (view === "settings") {
        await loadNotify();
        await loadConns();
      }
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

    async function loadNotify() {
      try { notify = await api.notifyGet(); } catch (e) { /* the controls stay as they were */ }
      notifyRead = true;
      try { permission = String((await api.notifyStatus()) || ""); } catch (e) { permission = ""; }
    }

    async function loadConns() {
      if (!mainWindow()) return;
      try { conns = await api.connections(); } catch (e) { conns = null; }
      connsRead = true;
    }

    async function connect(label) {
      if (connecting) return;
      connecting = true;
      connectProblem = "";
      removeNote = "";
      draw();
      try {
        await api.connect(label);
      } catch (e) {
        connectProblem = e && typeof e.message === "string" ? e.message : "Could not connect that account.";
      }
      connecting = false;
      await loadConns();
      draw();
    }

    async function pause(paused) {
      try {
        conns = await api.pause(paused);
        problem = "";
      } catch (e) {
        problem = "Could not save that. The settings show where things stand.";
        await loadConns();
      }
      draw();
    }

    async function disconnect(c) {
      if (busy.has(c.id)) return;
      busy.add(c.id);
      confirming = null;
      removeNote = "";
      draw();
      try {
        const done = await api.disconnect(c.id);
        if (done && done.revoked === false) removeNote = "Could not reach Google. Remove access at myaccount.google.com/connections";
      } catch (e) {
        problem = "Could not disconnect that account. The settings show where things stand.";
      }
      busy.delete(c.id);
      // The items that came from it are gone too, so the list is read again.
      await refresh(true);
    }

    async function saveNotify(change) {
      const next = { hide_names: notify ? notify.hide_names : false, quiet_from: notify ? notify.quiet_from : null, quiet_to: notify ? notify.quiet_to : null, ...change };
      try {
        notify = await api.notifySet({ hideNames: next.hide_names, quietFrom: next.quiet_from, quietTo: next.quiet_to });
        problem = "";
      } catch (e) {
        problem = "Could not save that. The settings show where things stand.";
        await loadNotify();
      }
      draw();
    }

    /** A clicked notification: show its item, in Today if it is there and in Tasks if not. Once. */
    function showFocus() {
      if (!focusPending || focus === null || rows === null || view === "settings") return false;
      focusPending = false;
      const row = rows.find((r) => r.id === focus);
      if (!row) return false;
      const inToday = groups(rows, now()).some((g) => g.rows.some((r) => r.id === focus));
      if (view === "today" && !inToday) view = "tasks";
      return true;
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

    /** The officer confirmed a schedule on an idea card. Only this makes anything repeat. */
    async function ideaRepeat(r, every) {
      if (busy.has(r.id)) return;
      busy.add(r.id);
      try {
        await api.ideaRepeat(r.id, every);
        choosing.delete(r.id);
        problem = "";
        await refresh();
      } catch (e) {
        choosing.delete(r.id);
        problem = "Could not make that repeat. The list shows where things stand.";
        await refresh(true);
      } finally {
        busy.delete(r.id);
      }
    }

    /** An idea card has one button for its action, then Dismiss. The button opens the schedule step. */
    function ideaSteps(r, step) {
      if (choosing.has(r.id)) {
        const pick = (label, every) => button(label, () => ideaRepeat(r, every), { "aria-label": `${label}: ${r.title}` });
        return [pick("Every week", "weekly"), pick("Every month", "monthly"), button("Back", () => { choosing.delete(r.id); draw(); }, { "aria-label": `Back: ${r.title}` })];
      }
      return [button("Make it repeat", () => { choosing.add(r.id); draw(); }, { "aria-label": `Make it repeat: ${r.title}` }), step("Dismiss", "dismiss")];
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

    /** Start: the officer's press, the only thing that makes an assistant task run (#171). */
    async function startTask(r) {
      if (busy.has(r.id)) return;
      busy.add(r.id);
      try {
        await api.taskStart(r.id);
        problem = "";
        await refresh();
      } catch (e) {
        problem = "Could not start that. The list shows where things stand.";
        await refresh(true);
      } finally {
        busy.delete(r.id);
      }
    }

    /** Read the draft an assistant task made, or hide it again. It is kept in the app, so this only reads it. */
    async function toggleDraft(r) {
      if (drafts.has(r.id)) { drafts.delete(r.id); draw(); return; }
      try {
        const text = await api.taskOutput(r.id);
        if (text) { drafts.set(r.id, text); problem = ""; } else problem = "There is no draft to show.";
      } catch (e) {
        problem = "Could not read that draft.";
      }
      draw();
    }

    async function addTask() {
      const title = newTask.trim();
      if (!title) return;
      const level = ui.classification ? ui.classification() : "";
      // Never defaulted: the task is sent to a model, so the officer chooses how sensitive it is.
      if (!level) { problem = "Choose a classification first. Nothing was added."; draw(); return; }
      try {
        await api.taskAdd(title, level);
        newTask = "";
        problem = "";
        await refresh();
      } catch (e) {
        problem = "Could not add that task. The list shows where things stand.";
        await refresh(true);
      }
    }

    function taskForm() {
      const input = el("input", "", { type: "text", id: "assistant-task", "aria-label": "Give the assistant a task", placeholder: "Give the assistant a task, such as drafting a reply" });
      input.value = newTask;
      input.addEventListener("input", () => { newTask = input.value; });
      input.addEventListener("keydown", (e) => { if (e.key === "Enter" && !e.isComposing) { newTask = input.value; addTask(); } });
      const form = el("div", "", { class: "setting" });
      form.replaceChildren(input, button("Add task", () => { newTask = input.value; addTask(); }), el("p", "It waits until you press Start. Nothing leaves this app.", { class: "facts" }));
      return form;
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

    function notifications() {
      const body = [el("h2", "Notifications")];
      if (permission === "off") body.push(el("p", "Notifications are off for Companion in System Settings", { class: "empty", role: "status" }));
      else if (permission === "no bundle") body.push(el("p", "Reminders arrive only when Companion runs from its app bundle", { class: "empty", role: "status" }));
      if (notify === null) return notifyRead ? [...body, el("p", "Could not read the notification settings", { class: "empty" })] : body;
      const hide = el("input", "", { type: "checkbox", role: "switch", id: "hide-names" });
      hide.checked = notify.hide_names;
      hide.addEventListener("change", () => saveNotify({ hide_names: hide.checked }));
      const hideRow = el("div", "", { class: "setting" });
      hideRow.replaceChildren(hide, el("label", "Hide names in notifications", { for: "hide-names" }));
      const time = (id, label, value) => {
        const input = el("input", "", { type: "time", id, "aria-label": label });
        input.value = toTime(value);
        return input;
      };
      const from = time("quiet-from", "Quiet hours start", notify.quiet_from);
      const to = time("quiet-to", "Quiet hours end", notify.quiet_to);
      const quiet = () => {
        const [a, b] = [fromTime(from.value), fromTime(to.value)];
        // Both times, or both empty for no quiet hours. One alone changes nothing.
        if (a !== null && b !== null) saveNotify({ quiet_from: a, quiet_to: b });
        else if (!from.value && !to.value) saveNotify({ quiet_from: null, quiet_to: null });
      };
      from.addEventListener("change", quiet);
      to.addEventListener("change", quiet);
      const quietRow = el("div", "", { class: "setting" });
      quietRow.replaceChildren(el("span", "Quiet hours from"), from, el("span", "to"), to);
      return [...body, hideRow, quietRow, el("p", "Times you set yourself always arrive. Quiet hours only move what the assistant chose.", { class: "facts" })];
    }

    function connectionRow(c) {
      const status = conns.paused ? "Paused" : c.enabled ? "On" : "Off: work accounts stay off";
      const facts = [c.label === "work" ? "Work" : "Personal", c.access, c.last_sync === null ? "Not synced yet" : `Last synced ${D.format(c.last_sync, now())}`, status];
      const words = el("div", "", { class: "words" });
      words.replaceChildren(el("p", c.address, { class: "title" }), el("p", facts.join(" · "), { class: "facts" }));
      const steps = el("div", "", { class: "steps" });
      if (busy.has(c.id)) {
        steps.replaceChildren(el("span", "Disconnecting and deleting what came from this account…", { class: "facts", role: "status" }));
      } else if (confirming === c.id) {
        steps.replaceChildren(
          el("span", "Disconnect and delete what came from this account?", { class: "facts", role: "status" }),
          button("Disconnect and delete", () => disconnect(c), { "aria-label": `Disconnect and delete: ${c.address}` }),
          button("Cancel", () => { confirming = null; draw(); }, { "aria-label": `Cancel: ${c.address}` }),
        );
      } else {
        steps.replaceChildren(button("Disconnect", () => { confirming = c.id; draw(); }, { "aria-label": `Disconnect: ${c.address}` }));
      }
      const li = el("li", "", { "data-state": c.enabled && !conns.paused ? "on" : "off" });
      li.replaceChildren(words, steps);
      return li;
    }

    function connections() {
      if (!mainWindow()) return [];
      const body = [el("h2", "Connections")];
      if (conns === null) return connsRead ? [...body, el("p", "Could not read the connections", { class: "empty" })] : body;
      if (connectProblem) body.push(el("p", connectProblem, { class: "problem", role: "alert" }));
      if (removeNote) body.push(el("p", removeNote, { class: "facts", role: "status" }));
      if (connecting) body.push(el("p", "Finish signing in in your browser.", { class: "facts", role: "status" }));
      if (conns.connections.length) {
        const list = el("ul");
        list.replaceChildren(...conns.connections.map(connectionRow));
        body.push(list);
      } else {
        body.push(el("p", "No accounts connected", { class: "empty" }));
      }
      const row = el("div", "", { class: "setting" });
      const kids = [
        button("Connect a personal account", () => connect("personal"), connecting ? { disabled: "disabled" } : {}),
        button("Connect a work account", () => connect("work"), connecting ? { disabled: "disabled" } : {}),
      ];
      if (conns.connections.length) kids.push(button(conns.paused ? "Resume all" : "Pause all", () => pause(!conns.paused)));
      row.replaceChildren(...kids);
      body.push(row);
      return body;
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
      return [...connections(), ...notifications(), el("h2", "Muted reminders"), ...(muted.length ? [list] : [el("p", "Nothing is muted", { class: "empty" })])];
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
        if (r.work === "failed" && r.work_note) facts.push(r.work_note);
        facts.push(r.closed_why || r.why);
      }
      const step = (label, action) => button(label, () => act(r, action), { "aria-label": `${label}: ${r.title}` });
      let steps;
      if (just) steps = [step("Undo", "undo")];
      else if (state === "open") steps = [step("Done", "done"), step("Snooze", "snooze"), step("Dismiss", "dismiss")];
      else if (state === "proposed" && r.kind === "idea" && r.action === "set_schedule") steps = ideaSteps(r, step);
      else if (state === "proposed") steps = [step("Accept", "accept"), step("Dismiss", "dismiss")];
      else if (state === "snoozed") steps = [step("Done", "done"), step("Dismiss", "dismiss"), step("Undo snooze", "undo")];
      else steps = state === "expired" ? [] : [step("Undo", "undo")];
      // An assistant task waits for the officer: Start is the only way it runs. Ready and failed ones are final.
      if (!just && r.owner === "assistant" && state === "open") {
        if (r.work === "not_started") steps.unshift(button("Start", () => startTask(r), { "aria-label": `Start: ${r.title}` }));
        else if (r.work === "ready") steps.unshift(button(drafts.has(r.id) ? "Hide draft" : "Read draft", () => toggleDraft(r), { "aria-label": `Draft: ${r.title}` }));
      }
      const words = el("div", "", { class: "words" });
      words.replaceChildren(el("p", r.title, { class: "title" }), el("p", facts.join(" · "), { class: "facts" }), ...(drafts.has(r.id) ? [el("p", drafts.get(r.id), { class: "draft" })] : []));
      // Only a to-do of yours can start repeating; a repeating item is already a series.
      if (!just && r.kind === "todo" && r.owner === "me" && (state === "open" || state === "snoozed")) steps.push(repeatControl(r));
      const controls = el("div", "", { class: "steps" });
      controls.replaceChildren(...steps);
      const li = el("li", "", { "data-state": state });
      // The main window's stylesheet draws a dot and the word "Overdue" from this; the popup's has no rule for it.
      if (state === "open" && r.due_at !== null && r.kind !== "unfinished" && r.kind !== "needs_check") {
        const t = now();
        const end = new Date(t.getFullYear(), t.getMonth(), t.getDate() + 1).getTime() / 1000;
        if (r.due_at < t.getTime() / 1000) li.setAttribute("data-due", "overdue");
        else if (r.due_at < end) li.setAttribute("data-due", "today");
      }
      if (r.id === focus) li.setAttribute("data-focus", "true");
      li.replaceChildren(words, controls);
      return li;
    }

    function group(g) {
      const list = el("ul");
      list.replaceChildren(...g.rows.map(item));
      return [el("h2", g.title), list];
    }

    /** Switch to a view: draw it now, then read the list again. What a tab press does. */
    function show(name) {
      view = name;
      draw();
      refresh();
    }

    function draw() {
      const arrived = showFocus();
      // With `ui.onView` (the prototype's sidebar, #258) the page keeps the views and this draws no tab row.
      if (ui.onView) ui.onView(view);
      const tab = (name, label) => button(label, () => show(name), { "aria-pressed": String(view === name) });
      const tabs = [];
      if (!ui.onView) {
        const row = el("div", "", { class: "tabs" });
        row.replaceChildren(tab("today", "Today"), tab("tasks", "Tasks"), tab("settings", "Settings"));
        tabs.push(row);
      }
      // With `ui.onRows` (the main window's panel) the rows are handed over as the list shows them.
      if (ui.onRows && rows !== null) {
        const shown = rows.map((r) => (acted.has(r.id) ? { ...r, state: acted.get(r.id).state } : r));
        ui.onRows(shown, progress(shown, now()));
      }
      const body = [];
      if (problem) body.push(el("p", problem, { class: "problem", role: "alert" }));
      if (view === "settings") body.push(...settings());
      else if (rows !== null) {
        body.push(...muted.map(mutedLine));
        const shown = view === "today" ? groups(rows, now()) : sections(rows).filter((s) => s.title !== "Closed" || s.rows.length);
        if (view === "today" && !shown.length) body.push(el("p", EMPTY, { class: "empty" }));
        if (view === "tasks") body.push(taskForm());
        body.push(...shown.flatMap(group));
      }
      ui.root.replaceChildren(...tabs, ...body);
      if (arrived && ui.scrollTo) ui.scrollTo(focus);
    }

    api.expand();
    draw();
    refresh();
    return {
      refresh: () => refresh(),
      show,
      /** A notification was clicked while the canvas was open. */
      focusItem: async (id) => {
        focus = id;
        focusPending = true;
        if (view === "settings") view = "today";
        await refresh();
      },
    };
  }

  const out = { createToday, todayApi, groups, sections, progress, focusFromHash, toTime, fromTime };
  if (typeof module !== "undefined" && module.exports) module.exports = out;
  else root.CompanionToday = out;
})(typeof window !== "undefined" ? window : globalThis);
