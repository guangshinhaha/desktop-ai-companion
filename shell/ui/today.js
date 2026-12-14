// Today and the task list in the canvas (#163, TD 2D). The order is fixed by code; no model ranks
// it. The list is read when the canvas opens and after a change, never on a timer. Titles are
// personal data: they are drawn as text nodes and kept in memory only.
(function (root) {
  "use strict";

  const D = typeof module !== "undefined" && module.exports ? require("./dates.js") : root.CompanionDates;
  const V = typeof module !== "undefined" && module.exports ? require("./dashboard.js") : root.CompanionDashboard;

  const EMPTY = 'Nothing due today. Type "remind me Friday to …" to add one.';
  const WORK = { not_started: "Not started", working: "Working", waiting_approval: "Waiting for your approval", ready: "Ready", failed: "Failed" };
  const LIVE = ["open", "snoozed", "proposed"];

  // A snoozed item with no due date is due when its snooze passes, so it does not drop out of sight.
  const dueOf = (r) => (r.due_at !== null ? r.due_at : r.woke ? r.snooze_until : null);
  const byDue = (a, b) => (dueOf(a) ?? Infinity) - (dueOf(b) ?? Infinity) || a.id - b.id;

  /** Today's groups in their fixed order, empty ones left out. */
  function groups(all, now) {
    // An update (#181) is read in the Feed, never in Today: five a day would bury the proposals that need an answer.
    const rows = all.filter((r) => r.kind !== "update");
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
    // Live updates are in the Feed. A closed one stays under Closed, where its Undo is.
    const live = rows.filter((r) => LIVE.includes(r.state) && r.kind !== "update");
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
      // The prototype's main window only (#183): one model call over the open to-dos, on the officer's press.
      ideasAsk: () => invoke("ideas_ask"),
      // The prototype's main window only (#184): one model call with the officer's words; saved views draw from local data.
      dashboardAsk: (request) => invoke("dashboard_ask", { request }),
      dashboardsList: () => invoke("dashboards_list"),
      dashboardShow: (id) => invoke("dashboard_show", { id }),
      dashboardDelete: (id) => invoke("dashboard_delete", { id }),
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
      connect: (label, mail, calendar, tasks) => invoke("connection_add", { label, mail, calendar, tasks }),
      tasksLists: (id) => invoke("tasks_lists", { id }),
      tasksLink: (id, list) => invoke("tasks_link", { id, list }),
      tasksUnlink: (id) => invoke("tasks_unlink", { id }),
      tasksSender: (id) => invoke("tasks_sender", { id }),
      tasksRefresh: (id, manual) => invoke("tasks_refresh", { id, manual }),
      edit: (id, title, dueAt) => invoke("item_edit", { id, title, dueAt }),
      // Google Tasks approvals (#178), the main window only. The page sends a row's id and the officer's answer, never a value to send.
      tasksChanges: () => invoke("tasks_changes"),
      tasksDecide: (id, approve) => invoke("tasks_decide", { id, approve }),
      tasksResolve: (id, mine) => invoke("tasks_resolve", { id, mine }),
      taskDelete: (item, both) => invoke("task_delete", { item, both }),
      calendarRefresh: (id, manual) => invoke("calendar_refresh", { id, manual }),
      calendarMeetings: () => invoke("calendar_meetings"),
      mailRefresh: (id) => invoke("gmail_refresh", { id }),
      mailConfirm: (id) => invoke("gmail_confirm", { id }),
      mailCancel: (id) => invoke("gmail_cancel", { id }),
      notesConnect: (address) => invoke("notes_connect", { address, label: "personal" }),
      notesRefresh: (id) => invoke("notes_refresh", { id }),
      notesConfirm: (id) => invoke("notes_confirm", { id }),
      notesCancel: (id) => invoke("notes_cancel", { id }),
      pause: (paused) => invoke("connections_pause", { paused }),
      disconnect: (id) => invoke("connection_remove", { id }),
      // The Feed (#181). The page sends an id or an address it typed, never a link to open.
      feedGet: () => invoke("feed_get"),
      feedRefresh: () => invoke("feed_refresh"),
      feedAdd: (url) => invoke("feed_source_add", { url }),
      feedRemove: (id) => invoke("feed_source_remove", { id }),
      open: (id) => invoke("item_open", { id }),
      // Scheduled assistant runs (#261), the prototype's main window only. The page sends an id, never a time or text.
      schedules: () => invoke("schedules_list"),
      schedulePause: (id, paused) => invoke("schedule_pause", { id, paused }),
      scheduleDelete: (id) => invoke("schedule_delete", { id }),
    };
  }

  function createToday(doc, api, ui) {
    // ui: { root, now, focus, scrollTo, onView, onRows, onDiscuss, classification } (focus: the item a clicked notification names;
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
    let schedules = null; // scheduled assistant runs (#261), read when Settings shows, main window only
    let connecting = false;
    let confirming = null; // the id whose "Disconnect and delete" is waiting for a second press
    let connectProblem = "";
    let removeNote = "";
    let mailOn = false; // the "read mail" box beside the connect buttons
    let calendarOn = false; // the "read calendar" box beside it (#176)
    let tasksOn = false; // the "sync Google Tasks" box beside it (#177)
    const tasksUi = new Map(); // connection id -> { lists, picking, note, problem } for the Google Tasks controls
    const editing = new Map(); // item id -> { title, date } while its edit form is open (#177)
    const deleting = new Map(); // item id -> { problem } while the "delete in Google too?" ask is open (#178)
    let gchanges = []; // what waits for the officer before it reaches Google, or before a clash is settled (#178)
    let meetings = null; // [{ start, end, title, related: [{ id, title }] }] for the next two days, or null until read
    let calendarNote = ""; // how the last "Check calendar now" ended, in plain words
    let calendarOpened = false; // the page's own refresh when it opens runs once
    let notesAddress = ""; // the address typed for a meeting-notes source (#262)
    let notesConnecting = false;
    const mail = new Map(); // connection id -> { busy, preview: {texts, kept, dropped}, note, problem } (#174)
    let rows = null; // null until the list has been read
    let muted = []; // the series the officer has muted (#164), read with the list
    let view = "today";
    let problem = "";
    let addProblem = ""; // why the last Add was refused: drawn beside the address field, which can be far below the top of the pane
    let feed = null; // { sources, today, limit, excerpts }, read while the Feed shows
    let addressField = null; // the typed feed address, kept across redraws
    let checking = 0; // fetches of the Feed's sources that are waiting or running
    let fetching = null; // the shell's fetch of the sources, while one is running
    const acted = new Map(); // id -> what was just done, kept on its row until the next read
    const busy = new Set();
    const drafts = new Map(); // id -> the draft an assistant task made, shown while its row is open
    let newTask = ""; // what is typed in the "give the assistant a task" box, kept across redraws
    const choosing = new Set(); // idea cards showing their schedule step (#182)
    let asking = false; // a "Look for ideas" press is waiting on the shell (#183)
    let ideasNote = ""; // what the last press came to, in plain words
    let views = null; // the saved dashboard views, read while the Feed shows (#184)
    let making = false; // a "Make a view" press is waiting on the shell
    let viewNote = ""; // what the last press came to, in plain words
    let viewField = null; // the typed request, kept across redraws
    let shown = null; // { id, data } the saved view being shown, drawn from local data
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
        await loadSchedules();
      }
      if (view === "feed") {
        await loadFeed();
        await loadViews();
      }
      if (view === "today" || view === "tasks") await loadChanges();
      if (mine !== reads) return; // a later read is on its way
      rows = read;
      if (mutedRead !== null) muted = mutedRead;
      // In the Feed a card's result and its Undo outlast a background read, so a fetch that ends, or a read that
      // began before the press, cannot take them back. They go when the view changes or on Undo.
      if (view !== "feed") acted.clear();
      if (!keepProblem) problem = "";
      if (read === null) problem = "Could not read your list. Close the canvas and open it again.";
      draw();
    }

    /** Google Tasks changes that wait for an answer. Only the main window has them; a read that fails keeps what was shown. */
    async function loadChanges() {
      if (!mainWindow() || typeof api.tasksChanges !== "function") return;
      try { gchanges = (await api.tasksChanges()) || []; } catch (e) { /* the cards stay as they were */ }
    }

    async function loadMuted() {
      try { muted = (await api.muted()) || []; } catch (e) { /* the line stays as it was */ }
    }

    async function loadFeed() {
      try { feed = await api.feedGet(); } catch (e) { /* the Feed shows what it last had */ }
    }

    async function loadViews() {
      if (typeof api.dashboardsList !== "function") return;
      try { views = (await api.dashboardsList()) || []; } catch (e) { /* the list stays as it was */ }
    }

    async function loadNotify() {
      try { notify = await api.notifyGet(); } catch (e) { /* the controls stay as they were */ }
      notifyRead = true;
      try { permission = String((await api.notifyStatus()) || ""); } catch (e) { permission = ""; }
    }

    async function loadSchedules() {
      if (!mainWindow() || typeof api.schedules !== "function") return;
      try { schedules = (await api.schedules()) || []; } catch (e) { /* the list stays as it was */ }
    }

    /** One tap: pause or resume, or delete. The shell changes it; the list is read again either way. */
    async function changeSchedule(s, what) {
      const key = `schedule:${s.id}`;
      if (busy.has(key)) return;
      busy.add(key);
      try {
        if (what === "delete") await api.scheduleDelete(s.id);
        else await api.schedulePause(s.id, what === "pause");
        problem = "";
      } catch (e) {
        problem = "Could not change that schedule. The settings show where things stand.";
      }
      busy.delete(key);
      await refresh(true);
    }

    function scheduleSection() {
      if (!mainWindow() || schedules === null) return [];
      const list = el("ul");
      list.replaceChildren(...schedules.map((s) => {
        const facts = [s.when, "set by you"];
        if (s.paused) facts.push("Paused");
        else if (typeof s.next_at === "number") facts.push(`Next ${D.format(s.next_at, now())}`);
        if (s.last && typeof s.last.at === "number") {
          const how = s.last.outcome === "ready" ? "draft ready" : s.last.outcome === "failed" ? "did not finish" : s.last.outcome === "skipped" ? "skipped" : s.last.outcome === "waiting" ? "waiting for your approval" : "running";
          facts.push(`Last ${D.format(s.last.at, now())}, ${how}${s.last.late ? ", ran late" : ""}`);
        }
        const words = el("div", "", { class: "words" });
        words.replaceChildren(el("p", s.title, { class: "title" }), el("p", facts.join(" · "), { class: "facts" }));
        const steps = el("div", "", { class: "steps" });
        steps.replaceChildren(
          button(s.paused ? "Resume" : "Pause", () => changeSchedule(s, s.paused ? "resume" : "pause"), { "aria-label": `${s.paused ? "Resume" : "Pause"}: ${s.title}` }),
          button("Delete", () => changeSchedule(s, "delete"), { "aria-label": `Delete: ${s.title}` }),
        );
        const li = el("li", "", { "data-state": s.paused ? "paused" : "scheduled" });
        li.replaceChildren(words, steps);
        return li;
      }));
      return [
        el("h2", "Scheduled runs"),
        ...(schedules.length ? [list] : [el("p", "Nothing is scheduled. In chat, say something like: every Monday 8am, draft the weekly report", { class: "empty" })]),
      ];
    }

    async function loadConns() {
      if (!mainWindow()) return;
      try { conns = await api.connections(); } catch (e) { conns = null; }
      connsRead = true;
    }

    /** The meetings the shell already holds. Nothing is fetched and no model is asked. */
    async function loadMeetings() {
      if (!mainWindow()) return;
      try { meetings = (await api.calendarMeetings()) || []; } catch (e) { meetings = null; }
    }

    /** When the page opens, each calendar that is on is read once (the shell skips one read within five minutes). */
    async function openCalendars() {
      // No answer from the shell about meetings (an older page, a stub) means there is no calendar to open.
      if (!mainWindow() || calendarOpened || meetings === null) return;
      calendarOpened = true;
      await loadConns();
      const on = conns && !conns.paused ? conns.connections.filter((c) => c.calendar && c.enabled) : [];
      for (const c of on) {
        try { await api.calendarRefresh(c.id, false); } catch (e) { /* the meetings already kept stay */ }
      }
      if (on.length) { await loadMeetings(); draw(); }
    }

    async function checkCalendar(c) {
      if (busy.has(`calendar:${c.id}`)) return;
      busy.add(`calendar:${c.id}`);
      calendarNote = "Checking the calendar…";
      draw();
      try {
        const r = await api.calendarRefresh(c.id, true);
        if (r && r.status === "skipped") calendarNote = "Checked a moment ago.";
        else {
          const dropped = r && r.dropped_address ? `, ${r.dropped_address} left out for work or school addresses` : "";
          const cut = r && r.cut_off ? ". The calendar has more than one check reads" : "";
          calendarNote = `${(r && r.kept) || 0} meeting${r && r.kept === 1 ? "" : "s"} in the next two days${dropped}${cut}.`;
        }
        await loadConns();
      } catch (e) {
        calendarNote = e && typeof e.message === "string" ? e.message : "Could not check the calendar right now.";
      } finally {
        busy.delete(`calendar:${c.id}`);
      }
      await loadMeetings();
      draw();
    }

    function dropText(d) {
      const parts = [["address", "work or school addresses"], ["marking", "classification markings"], ["bulk", "bulk mail"]]
        .filter(([k]) => d && d[k] > 0)
        .map(([k, w]) => `${d[k]} dropped for ${w}`);
      return parts.length ? parts.join(", ") : "Nothing was dropped by the filters";
    }

    function mailDone(id, r) {
      const m = mail.get(id) || {};
      if (r.status === "preview") {
        mail.set(id, { preview: { texts: r.texts || [], kept: r.kept || 0, dropped: r.dropped || {} } });
        return;
      }
      if (r.status === "skipped") { mail.set(id, { note: "Checked a moment ago." }); return; }
      let note = r.noted === undefined
        ? `${r.created} to-do${r.created === 1 ? "" : "s"} suggested from your notes. ${dropText(r.dropped)}.`
        : `${r.created} follow-up${r.created === 1 ? "" : "s"} suggested, ${r.noted} reply note${r.noted === 1 ? "" : "s"}. ${dropText(r.dropped)}.`;
      const w = r.waiting;
      if (w && w.why === "capped") note += ` Today's background model calls are used. Extraction waits until ${w.resumes_at ? D.format(w.resumes_at, now()) : "tomorrow"}.`;
      else if (w && w.why === "stopped") note += " Background work is stopped, so extraction waited.";
      else if (w && String(w.why).startsWith("source:")) note += " The notes could not be read. Try again.";
      else if (w) note += " Google could not be reached, or the sign-in ended. Try again, or sign in again.";
      mail.set(id, { note, problem: m.problem && "" });
    }

    async function mailRun(c, call) {
      if ((mail.get(c.id) || {}).busy) return;
      mail.set(c.id, { busy: true });
      draw();
      try {
        mailDone(c.id, await call(c.id));
      } catch (e) {
        mail.set(c.id, { problem: e && typeof e.message === "string" ? e.message : "Could not check mail right now." });
      }
      await loadConns();
      await refresh(true);
    }

    const checkMail = (c) => mailRun(c, c.notes ? api.notesRefresh : api.mailRefresh);
    const confirmMail = (c) => mailRun(c, c.notes ? api.notesConfirm : api.mailConfirm);
    async function cancelMail(c) {
      try { await (c.notes ? api.notesCancel : api.mailCancel)(c.id); } catch (e) { /* nothing was sent either way */ }
      mail.delete(c.id);
      draw();
    }

    function mailPanel(c) {
      const m = mail.get(c.id);
      if (!m) return [];
      if (m.busy) return [el("p", c.notes ? "Checking notes…" : "Checking mail…", { class: "facts", role: "status" })];
      if (m.problem) return [el("p", m.problem, { class: "problem", role: "alert" })];
      if (m.preview) {
        const box = el("div", "", { class: "preview", role: "group", "aria-label": c.notes ? "Notes to be sent to the model" : "Mail to be sent to the model" });
        const kids = [
          el("p", "Before anything goes to a model, read what would be sent.", { class: "title" }),
          el("p", `${m.preview.kept} ${c.notes ? "note" : "conversation"}${m.preview.kept === 1 ? "" : "s"} passed the filters. ${dropText(m.preview.dropped)}.`, { class: "facts" }),
          ...m.preview.texts.map((t) => el("pre", t, { class: "mail-text" })),
          el("p", m.preview.texts.length ? "Only this text is sent. Nothing leaves until you confirm." : "Nothing to send yet.", { class: "facts" }),
        ];
        const steps = el("div", "", { class: "steps" });
        steps.replaceChildren(
          ...(m.preview.texts.length ? [button("Send these and start", () => confirmMail(c), { "aria-label": `Send these and start: ${c.address}` })] : []),
          button("Cancel", () => cancelMail(c), { "aria-label": `Cancel: ${c.notes ? "notes" : "mail"} preview for ${c.address}` }),
        );
        box.replaceChildren(...kids, steps);
        return [box];
      }
      return m.note ? [el("p", m.note, { class: "facts", role: "status" })] : [];
    }

    async function connect(label) {
      if (connecting) return;
      connecting = true;
      connectProblem = "";
      removeNote = "";
      draw();
      try {
        await api.connect(label, mailOn, calendarOn, tasksOn);
      } catch (e) {
        connectProblem = e && typeof e.message === "string" ? e.message : "Could not connect that account.";
      }
      connecting = false;
      await loadConns();
      draw();
    }

    async function connectNotes() {
      if (notesConnecting) return;
      notesConnecting = true;
      connectProblem = "";
      removeNote = "";
      draw();
      try {
        await api.notesConnect(notesAddress.trim());
        notesAddress = "";
      } catch (e) {
        connectProblem = e && typeof e.message === "string" ? e.message : "Could not connect those notes.";
      }
      notesConnecting = false;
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
      if (!focusPending || focus === null || rows === null || view === "settings" || view === "feed") return false;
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
        if (action === "undo" || action === "accept") {
          acted.delete(r.id);
          await refresh();
        }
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

    // Google Tasks (#177). The page learns only the list's name and whether it takes new to-dos: never an id of a task.
    const tasksState = (c) => tasksUi.get(c.id) || {};
    function tasksSet(c, patch) { tasksUi.set(c.id, { ...tasksState(c), ...patch }); draw(); }

    async function tasksChoose(c) {
      tasksSet(c, { busy: true, problem: "", note: "" });
      try {
        tasksSet(c, { busy: false, lists: (await api.tasksLists(c.id)) || [], picking: true });
      } catch (e) {
        tasksSet(c, { busy: false, problem: e && typeof e.message === "string" ? e.message : "Could not read your lists." });
      }
    }

    async function tasksPick(c, list) {
      if (!list) return;
      tasksSet(c, { busy: true, problem: "" });
      try {
        await api.tasksLink(c.id, list);
        tasksUi.delete(c.id);
        await loadConns();
        draw();
      } catch (e) {
        tasksSet(c, { busy: false, problem: e && typeof e.message === "string" ? e.message : "Could not link that list." });
      }
    }

    async function tasksCheck(c) {
      if (tasksState(c).busy) return;
      tasksSet(c, { busy: true, problem: "", note: "Checking Google Tasks…" });
      try {
        const r = await api.tasksRefresh(c.id, true);
        const n = (r && r.status === "done") ? r : {};
        const parts = [];
        if (n.pulled_new) parts.push(`${n.pulled_new} new from Google`);
        if (n.pulled_changed) parts.push(`${n.pulled_changed} changed here`);
        if (n.pushed_new) parts.push(`${n.pushed_new} sent to Google`);
        if (n.pushed_changed) parts.push(`${n.pushed_changed} changed in Google`);
        if (n.gone) parts.push(`${n.gone} gone from Google`);
        if (n.conflicts) parts.push(`${n.conflicts} changed in both places, left as they are`);
        if (n.ambiguous) parts.push(`${n.ambiguous} to-do could not be matched, left alone`);
        if (n.failed) parts.push(`${n.failed} will be tried again`);
        tasksSet(c, { busy: false, note: parts.length ? `${parts.join(", ")}.` : "Everything is in step." });
        await refresh(true);
      } catch (e) {
        tasksSet(c, { busy: false, note: "", problem: e && typeof e.message === "string" ? e.message : "Could not check Google Tasks right now." });
      }
    }

    async function tasksUnlinkList(c) {
      tasksSet(c, { busy: true, problem: "" });
      try {
        await api.tasksUnlink(c.id);
      } catch (e) { /* the settings read again below */ }
      tasksUi.delete(c.id);
      await loadConns();
      await refresh(true);
    }

    async function tasksSend(c) {
      try { await api.tasksSender(c.id); } catch (e) { /* read again below */ }
      await loadConns();
      draw();
    }

    function tasksPanel(c) {
      if (!c.tasks || !c.enabled || conns.paused) return [];
      const u = tasksState(c);
      const out = [];
      if (u.picking && u.lists) {
        const select = el("select", "", { "aria-label": `Google Tasks list for ${c.address}` });
        select.replaceChildren(el("option", u.lists.length ? "Pick a list…" : "This account has no lists", { value: "" }), ...u.lists.map((l) => el("option", l.title, { value: l.id })));
        out.push(el("div", "", { class: "setting" }));
        out[0].replaceChildren(select, button("Link this list", () => tasksPick(c, select.value), { "aria-label": `Link this list: ${c.address}` }), button("Cancel", () => tasksSet(c, { picking: false, lists: null }), { "aria-label": `Cancel: pick a list for ${c.address}` }));
      }
      if (u.note) out.push(el("p", u.note, { class: "facts", role: "status" }));
      if (u.problem) out.push(el("p", u.problem, { class: "problem", role: "alert" }));
      return out;
    }

    function connectionRow(c) {
      const status = conns.paused ? "Paused" : c.enabled ? "On" : "Off: work accounts stay off";
      const facts = [c.label === "work" ? "Work" : "Personal", c.access, c.last_sync === null ? "Not synced yet" : `Last synced ${D.format(c.last_sync, now())}`, status];
      if (c.tasks_link) facts.push(`Google Tasks list: ${c.tasks_link.list}${c.tasks_link.sends_new ? " (new to-dos go here)" : ""}`);
      else if (c.tasks) facts.push("No Tasks list linked");
      if (c.tasks_link && c.tasks_link.waiting) facts.push(`${c.tasks_link.waiting} to-do could not be matched in Google and is waiting for you`);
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
        const kids = [];
        if (c.mail && c.enabled && !conns.paused) kids.push(button("Check mail now", () => checkMail(c), { "aria-label": `Check mail now: ${c.address}` }));
        if (c.calendar && c.enabled && !conns.paused) kids.push(button("Check calendar now", () => checkCalendar(c), { "aria-label": `Check calendar now: ${c.address}` }));
        if (c.tasks && c.enabled && !conns.paused) {
          const u = tasksState(c);
          if (!c.tasks_link) {
            if (!u.picking) kids.push(button("Choose a Tasks list", () => tasksChoose(c), { "aria-label": `Choose a Google Tasks list: ${c.address}`, ...(u.busy ? { disabled: "disabled" } : {}) }));
          } else {
            kids.push(button("Check tasks now", () => tasksCheck(c), { "aria-label": `Check tasks now: ${c.address}`, ...(u.busy ? { disabled: "disabled" } : {}) }));
            if (!c.tasks_link.sends_new) kids.push(button("Send new to-dos here", () => tasksSend(c), { "aria-label": `Send new to-dos here: ${c.address}` }));
            kids.push(button("Unlink the list", () => tasksUnlinkList(c), { "aria-label": `Unlink the Tasks list: ${c.address}` }));
          }
        }
        if (c.notes && c.enabled && !conns.paused) kids.push(button("Check notes now", () => checkMail(c), { "aria-label": `Check notes now: ${c.address}` }));
        kids.push(button("Disconnect", () => { confirming = c.id; draw(); }, { "aria-label": `Disconnect: ${c.address}` }));
        steps.replaceChildren(...kids);
      }
      const panel = [...mailPanel(c), ...tasksPanel(c)];
      const li = el("li", "", { "data-state": c.enabled && !conns.paused ? "on" : "off", ...(panel.length ? { class: "has-panel" } : {}) });
      li.replaceChildren(words, steps, ...panel);
      return li;
    }

    // What the stop switch and the daily cap on background model calls mean right now (#175).
    function limits() {
      const b = conns && conns.background;
      if (!b) return null;
      let text = `Background model calls today: ${b.used} of ${b.cap}.`;
      if (b.stopped) text = "Background work is stopped. Nothing syncs and no model call is made until you resume.";
      else if (b.waiting) text = `Today's ${b.cap} background model calls are used. Extraction waits until ${D.format(b.resumes_at, now())}.`;
      return el("p", text, { class: "facts", role: "status", "data-role": "limits" });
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
      const mailBox = el("input", "", { type: "checkbox", id: "connect-mail" });
      mailBox.checked = mailOn;
      mailBox.addEventListener("change", () => { mailOn = mailBox.checked; });
      const mailRow = el("div", "", { class: "setting" });
      mailRow.replaceChildren(mailBox, el("label", "Also read this account's mail for follow-ups (read-only, nothing is sent or changed)", { for: "connect-mail" }));
      body.push(mailRow);
      const calBox = el("input", "", { type: "checkbox", id: "connect-calendar" });
      calBox.checked = calendarOn;
      calBox.addEventListener("change", () => { calendarOn = calBox.checked; });
      const calRow = el("div", "", { class: "setting" });
      calRow.replaceChildren(calBox, el("label", "Also read this account's calendar for the next two days (read-only, no model is asked)", { for: "connect-calendar" }));
      body.push(calRow);
      const taskBox = el("input", "", { type: "checkbox", id: "connect-tasks" });
      taskBox.checked = tasksOn;
      taskBox.addEventListener("change", () => { tasksOn = taskBox.checked; });
      const taskRow = el("div", "", { class: "setting" });
      taskRow.replaceChildren(taskBox, el("label", "Also sync this account's Google Tasks both ways (a delete always asks)", { for: "connect-tasks" }));
      body.push(taskRow);
      if (calendarNote) body.push(el("p", calendarNote, { class: "facts", role: "status" }));
      const row = el("div", "", { class: "setting" });
      const kids = [
        button("Connect a personal account", () => connect("personal"), connecting ? { disabled: "disabled" } : {}),
        button("Connect a work account", () => connect("work"), connecting ? { disabled: "disabled" } : {}),
      ];
      if (conns.connections.length) kids.push(button(conns.paused ? "Resume all" : "Pause all", () => pause(!conns.paused)));
      row.replaceChildren(...kids);
      body.push(row);
      // A meeting-notes source raises proposed to-dos like mail does. Made-up notes only for now (decision 0023).
      const addr = el("input", "", { type: "email", id: "notes-address", placeholder: "Your own email address", autocomplete: "off", spellcheck: "false" });
      addr.value = notesAddress;
      addr.addEventListener("input", () => { notesAddress = addr.value; });
      const notesRow = el("div", "", { class: "setting" });
      notesRow.replaceChildren(
        el("label", "Meeting notes (made-up notes for now)", { for: "notes-address" }),
        addr,
        button("Connect meeting notes", connectNotes, notesConnecting ? { disabled: "disabled" } : {}),
      );
      body.push(notesRow);
      const lim = limits();
      if (lim) body.push(lim);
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
      return [...connections(), ...notifications(), ...scheduleSection(), el("h2", "Muted reminders"), ...(muted.length ? [list] : [el("p", "Nothing is muted", { class: "empty" })])];
    }

    // What waits for the officer's answer (#178). The cards say what would be sent in plain words; a yes sends the
    // values the shell stored with the row, so the page never names a value, a task or a list.
    const fieldWord = (field, v) => (field === "done" ? (v ? "done" : "not done") : v === null || v === undefined || v === "" ? "no day" : String(v));
    const FIELD_NAME = { title: "title", due: "day", done: "completion" };

    function changeText(c) {
      const d = c.detail || {};
      if (c.kind === "delete") return "Delete this in Google Tasks. It cannot be brought back from here.";
      if (c.kind === "create") return `Add this to Google Tasks${d.due ? `, due ${d.due}` : ""}.`;
      const parts = [];
      if (typeof d.title === "string") parts.push(`title to “${d.title}”`);
      if (Object.prototype.hasOwnProperty.call(d, "due")) parts.push(`day to ${fieldWord("due", d.due)}`);
      if (typeof d.done === "boolean") parts.push(`completion to ${fieldWord("done", d.done)}`);
      return `A rule or the assistant wants to change ${parts.join(" and ")} in Google Tasks.`;
    }

    async function answer(c, run) {
      const key = `change:${c.id}`;
      if (busy.has(key)) return;
      busy.add(key);
      try {
        await run();
        problem = "";
      } catch (e) {
        problem = e && typeof e.message === "string" && e.message ? e.message : "Could not send that to Google Tasks. It is still waiting.";
      } finally {
        busy.delete(key);
      }
      await refresh(true);
    }

    function changeCard(c) {
      const words = el("div", "", { class: "words" });
      const steps = el("div", "", { class: "steps" });
      const label = (what) => `${what}: ${c.title}`;
      const step = (text, press) => button(text, press, { "aria-label": label(text) });
      if (c.kind === "conflict") {
        const d = c.detail || {};
        const name = FIELD_NAME[c.field] || c.field;
        words.replaceChildren(
          el("p", c.title, { class: "title" }),
          el("p", `The ${name} changed here and in Google Tasks.`, { class: "facts" }),
          el("p", `Here: ${fieldWord(c.field, d.mine)}`, { class: "facts", "data-role": "mine" }),
          el("p", `Google's: ${fieldWord(c.field, d.theirs)}`, { class: "facts", "data-role": "theirs" }),
        );
        steps.replaceChildren(step("Keep here", () => answer(c, () => api.tasksResolve(c.id, true))), step("Keep Google's", () => answer(c, () => api.tasksResolve(c.id, false))));
      } else {
        words.replaceChildren(el("p", c.kind === "create" ? (c.detail && c.detail.title) || c.title : c.title, { class: "title" }), el("p", changeText(c), { class: "facts" }));
        const yes = c.kind === "delete" ? "Delete in Google" : c.kind === "create" ? "Add to Google" : "Send to Google";
        steps.replaceChildren(step(yes, () => answer(c, () => api.tasksDecide(c.id, true))), step(c.kind === "delete" ? "Keep it" : "Don't send", () => answer(c, () => api.tasksDecide(c.id, false))));
      }
      const li = el("li", "", { "data-kind": "google-change", "data-change": c.kind });
      li.replaceChildren(words, steps);
      return li;
    }

    function changesBlock() {
      if (!mainWindow() || !gchanges.length) return [];
      const list = el("ul", "", { "data-role": "google-changes" });
      list.replaceChildren(...gchanges.map(changeCard));
      return [el("h2", "Waiting for your answer"), el("p", "Nothing here has reached Google Tasks yet.", { class: "facts" }), list];
    }

    async function deleteItem(r, both) {
      const key = `delete:${r.id}`;
      if (busy.has(key)) return;
      busy.add(key);
      try {
        await api.taskDelete(r.id, both);
        deleting.delete(r.id);
        problem = "";
      } catch (e) {
        const f = deleting.get(r.id);
        if (f) f.problem = e && typeof e.message === "string" && e.message ? e.message : "Could not delete that. The list shows where things stand.";
      } finally {
        busy.delete(key);
      }
      await refresh(true);
    }

    function deleteAsk(r) {
      const f = deleting.get(r.id);
      const ask = el("div", "", { class: "setting delete-ask", role: "group", "aria-label": `Delete: ${r.title}` });
      const steps = el("div", "", { class: "steps" });
      steps.replaceChildren(
        button("Delete in both places", () => deleteItem(r, true), { "aria-label": `Delete in both places: ${r.title}` }),
        button("Delete here only", () => deleteItem(r, false), { "aria-label": `Delete here only: ${r.title}` }),
        button("Cancel", () => { deleting.delete(r.id); draw(); }, { "aria-label": `Cancel: delete ${r.title}` }),
      );
      ask.replaceChildren(
        el("p", "This to-do is also in Google Tasks. Delete it in both places, or only here?", { class: "ask-text" }),
        steps,
        ...(f && f.problem ? [el("p", f.problem, { class: "problem", role: "alert" })] : []),
      );
      return ask;
    }

    // Editing a to-do's words or day (#177). The time of day stays as it was; a day alone is 09:00.
    const pad = (n) => String(n).padStart(2, "0");
    const dayText = (t) => { const d = new Date(t * 1000); return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`; };

    async function saveEdit(r) {
      const f = editing.get(r.id);
      if (!f || busy.has(`edit:${r.id}`)) return;
      const title = f.title.trim();
      if (!title) { f.problem = "A to-do needs a title."; draw(); return; }
      let dueAt = null;
      if (f.date && f.date !== (r.due_at === null ? "" : dayText(r.due_at))) {
        const [y, m, d] = f.date.split("-").map(Number);
        const keep = r.due_at === null ? null : new Date(r.due_at * 1000);
        dueAt = Math.floor(new Date(y, m - 1, d, keep ? keep.getHours() : 9, keep ? keep.getMinutes() : 0).getTime() / 1000);
      }
      busy.add(`edit:${r.id}`);
      try {
        await api.edit(r.id, title === r.title ? null : title, dueAt);
        editing.delete(r.id);
        problem = "";
        await refresh();
      } catch (e) {
        f.problem = "Could not save that. The list shows where things stand.";
        draw();
      } finally {
        busy.delete(`edit:${r.id}`);
      }
    }

    function editForm(r) {
      const f = editing.get(r.id);
      const title = el("input", "", { type: "text", "aria-label": `Title: ${r.title}`, maxlength: "500" });
      title.value = f.title;
      title.addEventListener("input", () => { f.title = title.value; });
      const date = el("input", "", { type: "date", "aria-label": `Day: ${r.title}` });
      date.value = f.date;
      date.addEventListener("input", () => { f.date = date.value; });
      title.addEventListener("keydown", (e) => { if (e.key === "Enter" && !e.isComposing) { f.title = title.value; saveEdit(r); } });
      const form = el("div", "", { class: "setting edit" });
      form.replaceChildren(title, date, button("Save", () => saveEdit(r), { "aria-label": `Save: ${r.title}` }), button("Cancel", () => { editing.delete(r.id); draw(); }, { "aria-label": `Cancel: edit ${r.title}` }), ...(f.problem ? [el("p", f.problem, { class: "problem", role: "alert" })] : []));
      return form;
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
        if (r.note) facts.push(r.note);
      }
      const step = (label, action) => button(label, () => act(r, action), { "aria-label": `${label}: ${r.title}` });
      let steps;
      if (just) steps = [step("Undo", "undo")];
      else if (state === "open") steps = [step("Done", "done"), step("Snooze", "snooze"), step("Dismiss", "dismiss")];
      else if (state === "proposed" && r.kind === "idea" && r.action === "set_schedule") steps = ideaSteps(r, step);
      else if (state === "proposed") steps = [step("Accept", "accept"), step("Dismiss", "dismiss")];
      else if (state === "snoozed") steps = [step("Done", "done"), step("Dismiss", "dismiss"), step("Undo snooze", "undo")];
      // An accepted "make it repeat" card has already made its series, so it has no Undo (#311); an expired one has nothing to undo.
      else if (state === "expired" || (state === "done" && r.kind === "idea" && r.action === "set_schedule")) steps = [];
      else steps = [step("Undo", "undo")];
      // An assistant task waits for the officer: Start is the only way it runs. Ready and failed ones are final.
      if (!just && r.owner === "assistant" && state === "open") {
        if (r.work === "not_started") steps.unshift(button("Start", () => startTask(r), { "aria-label": `Start: ${r.title}` }));
        else if (r.work === "ready") steps.unshift(button(drafts.has(r.id) ? "Hide draft" : "Read draft", () => toggleDraft(r), { "aria-label": `Draft: ${r.title}` }));
      }
      const words = el("div", "", { class: "words" });
      words.replaceChildren(el("p", r.title, { class: "title" }), el("p", facts.join(" · "), { class: "facts" }), ...(drafts.has(r.id) ? [el("p", drafts.get(r.id), { class: "draft" })] : []));
      // Only a to-do of yours can start repeating; a repeating item is already a series.
      if (!just && r.kind === "todo" && r.owner === "me" && (state === "open" || state === "snoozed")) steps.push(repeatControl(r));
      // Only a to-do of yours can be edited, and only while it is open.
      const canEdit = !just && r.kind === "todo" && r.owner === "me" && (state === "open" || state === "snoozed");
      if (canEdit && !editing.has(r.id)) steps.push(button("Edit", () => { editing.set(r.id, { title: r.title, date: r.due_at === null ? "" : dayText(r.due_at) }); draw(); }, { "aria-label": `Edit: ${r.title}` }));
      // A to-do that is also a Google task can be deleted there too, after a three-way ask (#178).
      const canDelete = !just && r.google === true && (state === "open" || state === "snoozed");
      if (canDelete && !deleting.has(r.id)) steps.push(button("Delete…", () => { deleting.set(r.id, {}); draw(); }, { "aria-label": `Delete: ${r.title}` }));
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
      li.replaceChildren(words, controls, ...(canEdit && editing.has(r.id) ? [editForm(r)] : []), ...(canDelete && deleting.has(r.id) ? [deleteAsk(r)] : []));
      return li;
    }

    /** An update's own card (#181): title, source, excerpt, the whole link as text, and four steps. */
    function updateCard(r) {
      const just = acted.get(r.id);
      const step = (label, press) => button(label, press, { "aria-label": `${label}: ${r.title}` });
      const words = el("div", "", { class: "words" });
      const steps = el("div", "", { class: "steps" });
      if (just) {
        words.replaceChildren(
          el("p", r.title, { class: "title" }),
          el("p", just.state === "snoozed" ? `Snoozed until ${D.format(just.until, now())}` : just.state === "done" ? "Opened" : "Dismissed", { class: "facts" }),
        );
        steps.replaceChildren(step("Undo", () => act(r, "undo")));
      } else {
        const excerpt = feed && feed.excerpts ? feed.excerpts[String(r.id)] : "";
        const kids = [el("p", r.title, { class: "title" }), el("p", r.why, { class: "facts" })];
        if (excerpt) kids.push(el("p", excerpt, { class: "excerpt" }));
        if (r.link) kids.push(el("p", r.link, { class: "link" }));
        words.replaceChildren(...kids);
        steps.replaceChildren(
          step("Open", () => openCard(r)),
          step("Snooze", () => act(r, "snooze")),
          step("Dismiss", () => act(r, "dismiss")),
          step("Discuss", () => { if (ui.onDiscuss) ui.onDiscuss({ id: r.id, title: r.title }); }),
        );
      }
      const li = el("li", "", { "data-state": just ? just.state : r.state, "data-kind": "update" });
      li.replaceChildren(words, steps);
      return li;
    }

    /** Opens the article in the browser by its id. The shell reads the link from its own store. */
    async function openCard(r) {
      if (busy.has(r.id)) return;
      busy.add(r.id);
      try {
        await api.open(r.id);
        problem = "";
        acted.set(r.id, { state: "done", until: null });
        draw();
      } catch (e) {
        problem = "Could not open that link. The card is where it was.";
        await refresh(true);
      } finally {
        busy.delete(r.id);
      }
    }

    async function addSource() {
      const url = addressField ? addressField.value.trim() : "";
      if (!url || busy.has("source:add")) return;
      busy.add("source:add");
      addProblem = "";
      try {
        await api.feedAdd(url);
        problem = "";
        if (addressField) addressField.value = "";
        await refresh();
      } catch (e) {
        // The shell's reason is plain words about the address, never about anything read.
        addProblem = typeof e === "string" && e ? e : "Could not add that address.";
        draw();
        return;
      } finally {
        busy.delete("source:add");
      }
      // Adding checks the address: a feed that cannot be read is said so now, not when the Feed is next opened.
      // The guard is released first, so a second Add during this fetch is taken; check() queues behind a running one.
      await check();
    }

    async function removeSource(s) {
      const key = `source:${s.id}`;
      if (busy.has(key)) return;
      busy.add(key);
      try {
        await api.feedRemove(s.id);
        problem = "";
        await refresh();
      } catch (e) {
        problem = "Could not remove that source.";
        await refresh(true);
      } finally {
        busy.delete(key);
      }
    }

    function sourcesBlock() {
      const limit = feed && feed.limit ? feed.limit : 5;
      const sources = feed && Array.isArray(feed.sources) ? feed.sources : [];
      const list = el("ul");
      list.replaceChildren(...sources.map((s) => {
        const li = el("li", "", { "data-kind": "source" });
        const words = el("div", "", { class: "words" });
        const kids = [el("p", s.name, { class: "title" }), el("p", s.url, { class: "link" })];
        if (s.problem) kids.push(el("p", s.problem, { class: "problem" }));
        words.replaceChildren(...kids);
        const steps = el("div", "", { class: "steps" });
        steps.replaceChildren(button("Remove", () => removeSource(s), { "aria-label": `Remove: ${s.name}` }));
        li.replaceChildren(words, steps);
        return li;
      }));
      // One field for the page's life: a redraw moves it, so what was typed and the caret stay (draw restores focus).
      if (!addressField) {
        addressField = el("input", "", { type: "text", "aria-label": "Feed address", placeholder: "https://example.com/feed.xml", autocomplete: "off", spellcheck: "false" });
        addressField.addEventListener("keydown", (e) => { if (e.key === "Enter" && !e.isComposing) addSource(); });
      }
      const form = el("div", "", { class: "source-add" });
      form.replaceChildren(addressField, button("Add", addSource));
      const refused = addProblem ? [el("p", addProblem, { class: "problem", role: "alert" })] : [];
      return [
        el("h2", "Sources"),
        ...(sources.length ? [list] : [el("p", "No sources yet. Add the address of a public RSS or Atom feed.", { class: "empty" })]),
        form,
        ...refused,
        el("p", `${limit} a day`, { class: "facts" }),
      ];
    }

    /** Words for what a "Look for ideas" press came to. No title is in them. */
    function ideasWords(r) {
      if (r.waiting && r.waiting.why === "capped") return `Today's background calls are used up, so nothing was sent.${r.waiting.resumes_at ? ` It can look again from ${D.format(r.waiting.resumes_at, now())}.` : ""}`;
      if (r.waiting) return "Background work is paused, so nothing was sent. Press Resume all in Settings to look for ideas.";
      if (r.sent === 0) return "Nothing to look through: none of your open to-dos can be made to repeat.";
      if (r.made > 0) return `Added ${r.made} idea${r.made === 1 ? "" : "s"}. ${r.made === 1 ? "It is" : "They are"} under Proposals.`;
      return `Looked through ${r.sent} to-do${r.sent === 1 ? "" : "s"}: no new ideas.`;
    }

    /** One press, one model call, shown only as the cards it adds. The titles sent go nowhere on this page. */
    async function askIdeas() {
      if (asking) return;
      asking = true;
      ideasNote = "";
      draw();
      try {
        const r = await api.ideasAsk();
        ideasNote = ideasWords(r || {});
        problem = "";
        asking = false;
        await refresh();
      } catch (e) {
        ideasNote = e && typeof e === "object" && typeof e.message === "string" && e.message ? e.message : "Could not look for ideas just now.";
        asking = false;
        draw();
      }
    }

    function ideasBlock() {
      if (typeof api.ideasAsk !== "function") return [];
      const note = asking ? "Looking through your to-dos…" : ideasNote;
      return [
        el("h2", "Ideas"),
        el("p", "Ask the assistant to look through your open to-dos for one worth making a repeat. Each press sends their titles to the model once, and it can only propose.", { class: "facts" }),
        button(asking ? "Looking…" : "Look for ideas", askIdeas, asking ? { disabled: "", "aria-disabled": "true" } : {}),
        ...(note ? [el("p", note, { class: "facts", role: "status" })] : []),
      ];
    }

    /** Words for what a "Make a view" press came to. The request is not in them. */
    function viewWords(r) {
      if (r.waiting && r.waiting.why === "capped") return `Today's background calls are used up, so nothing was sent.${r.waiting.resumes_at ? ` It can try again from ${D.format(r.waiting.resumes_at, now())}.` : ""}`;
      if (r.waiting) return "Background work is paused, so nothing was sent. Press Resume all in Settings to make a view.";
      if (r.rejected) return "The model's answer was not a view this app can draw, so nothing was saved. Try saying it another way.";
      return "Saved the view. Press Show to see it.";
    }

    /** One press, one model call, sent only your words. A reply that is not a view of known parts is dropped. */
    async function makeView() {
      if (making) return;
      const request = viewField && typeof viewField.value === "string" ? viewField.value.trim() : "";
      if (!request) {
        viewNote = "Describe the view you want first.";
        draw();
        return;
      }
      making = true;
      viewNote = "";
      draw();
      try {
        const r = await api.dashboardAsk(request);
        viewNote = viewWords(r || {});
        if (r && r.saved) viewField.value = "";
        making = false;
        await loadViews();
        draw();
      } catch (e) {
        viewNote = e && typeof e === "object" && typeof e.message === "string" && e.message ? e.message : "Could not make a view just now.";
        making = false;
        draw();
      }
    }

    /** Shows a saved view: drawn by the shell from local data, so no model is asked. */
    async function showView(v) {
      try {
        shown = { id: v.id, data: await api.dashboardShow(v.id) };
        viewNote = "";
      } catch (e) {
        shown = null;
        viewNote = e && typeof e === "object" && typeof e.message === "string" && e.message ? e.message : "Could not draw that view.";
      }
      draw();
    }

    async function forgetView(v) {
      try {
        await api.dashboardDelete(v.id);
        if (shown && shown.id === v.id) shown = null;
        viewNote = "";
      } catch (e) {
        viewNote = "Could not delete that view.";
      }
      await loadViews();
      draw();
    }

    function viewsBlock() {
      if (typeof api.dashboardAsk !== "function") return [];
      const field = el("input", "", { type: "text", placeholder: "What should the view show?", "aria-label": "Describe a view of your items", maxlength: "300", autocomplete: "off", spellcheck: "false" });
      if (viewField && typeof viewField.value === "string") field.value = viewField.value;
      viewField = field;
      field.addEventListener("keydown", (e) => { if (e && e.key === "Enter") makeView(); });
      const form = el("div", "", { class: "source-add" });
      form.replaceChildren(field, button(making ? "Making…" : "Make a view", makeView, making ? { disabled: "", "aria-disabled": "true" } : {}));
      const list = el("ul");
      list.replaceChildren(
        ...(views || []).map((v) => {
          const words = el("div", "", { class: "words" });
          words.replaceChildren(el("p", v.title, { class: "title" }), el("p", `Saved ${D.format(v.created_at, now())}`, { class: "facts" }));
          const steps = el("div", "", { class: "steps" });
          steps.replaceChildren(button("Show", () => showView(v), { "aria-label": `Show: ${v.title}` }), button("Delete", () => forgetView(v), { "aria-label": `Delete: ${v.title}` }));
          const li = el("li", "", { "data-role": "saved-view" });
          li.replaceChildren(words, steps);
          return li;
        }),
      );
      return [
        el("h2", "Views"),
        el("p", "Say what you want to see. Each press sends only your words to the model once, and it can only describe a view from a fixed set of parts. Your items are never sent. A saved view is drawn from this device with no model.", { class: "facts" }),
        form,
        ...(making ? [el("p", "Making your view…", { class: "facts", role: "status" })] : viewNote ? [el("p", viewNote, { class: "facts", role: "status" })] : []),
        ...(views && views.length ? [list] : []),
        ...(shown && shown.data ? [V.view(doc, shown.data, (t) => D.format(t, now()))] : []),
      ];
    }

    function feedView() {
      const body = [];
      body.push(...muted.map(mutedLine));
      body.push(...groups(rows, now()).flatMap(group));
      body.push(...ideasBlock());
      body.push(...viewsBlock());
      const cards = rows.filter((r) => r.kind === "update" && (acted.has(r.id) || r.state === "open" || r.state === "proposed")).sort((a, b) => b.id - a.id);
      const list = el("ul");
      list.replaceChildren(...cards.map(updateCard));
      body.push(el("h2", "Updates"));
      if (checking > 0 && !cards.length) body.push(el("p", "Checking your sources…", { class: "empty", role: "status" }));
      else if (!cards.length) body.push(el("p", "Nothing new from your sources.", { class: "empty" }));
      else body.push(list);
      body.push(...sourcesBlock());
      return body;
    }

    /** The next two days' meetings, each with the open items that involve someone at it (#176). */
    function meetingsBlock() {
      if (!mainWindow() || !meetings || !meetings.length) return [];
      const list = el("ul", "", { "data-role": "meetings" });
      list.replaceChildren(...meetings.map((m) => {
        const words = el("div", "", { class: "words" });
        const kids = [el("p", m.title, { class: "title" }), el("p", D.format(m.start, now()), { class: "facts" })];
        for (const r of m.related || []) kids.push(el("p", `Open: ${r.title}`, { class: "facts", "data-role": "related" }));
        words.replaceChildren(...kids);
        const li = el("li", "", { "data-kind": "meeting" });
        li.replaceChildren(words);
        return li;
      }));
      return [el("h2", "Meetings"), list];
    }

    function group(g) {
      const list = el("ul");
      list.replaceChildren(...g.rows.map(item));
      return [el("h2", g.title), list];
    }

    /** Switch to a view: draw it now, then read the list again. What a tab press does. */
    function show(name) {
      addProblem = "";
      view = name;
      acted.clear();
      draw();
      if (name === "feed") openFeed();
      else refresh();
    }

    /**
     * Asks the shell to fetch the sources not read today, then reads the list again. Never on a timer. The shell
     * runs one fetch at a time, and the page is its only caller, so a check that finds the page's own fetch still
     * going waits for it to end and then fetches again: a source added meanwhile is still fetched. If the shell
     * says it is busy anyway, nothing ran, and that is said.
     */
    async function check() {
      checking += 1;
      draw();
      try {
        while (fetching) await fetching.catch(() => {});
        const mine = api.feedRefresh();
        fetching = mine;
        let result;
        try {
          result = await mine;
        } finally {
          if (fetching === mine) fetching = null;
        }
        if (result && result.busy) problem = "Could not check your sources just now. Try again in a moment.";
      } catch (e) {
        problem = "Could not check your sources. What is stored is shown.";
      }
      checking -= 1;
      if (view === "feed") await refresh(!!problem);
    }

    /** The Feed was opened (#181): draw what is stored, then check. A failure leaves what is stored on screen. */
    async function openFeed() {
      await refresh();
      if (view === "feed") await check();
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
      else if (view === "feed") {
        if (rows !== null) body.push(...feedView());
      } else if (rows !== null) {
        body.push(...muted.map(mutedLine));
        const shown = view === "today" ? groups(rows, now()) : sections(rows).filter((s) => s.title !== "Closed" || s.rows.length);
        if (view === "today" && !shown.length) body.push(el("p", EMPTY, { class: "empty" }));
        body.push(...changesBlock());
        if (view === "today") body.push(...meetingsBlock());
        if (view === "tasks") body.push(taskForm());
        body.push(...shown.flatMap(group));
      }
      // Taking the address field out of the page drops its focus, so put the focus and caret back.
      const field = addressField && doc.activeElement === addressField ? { from: addressField.selectionStart, to: addressField.selectionEnd } : null;
      ui.root.replaceChildren(...tabs, ...body);
      if (field && view === "feed") {
        addressField.focus();
        try { addressField.setSelectionRange(field.from, field.to); } catch (e) { /* a field type without a caret */ }
      }
      if (arrived && ui.scrollTo) ui.scrollTo(focus);
    }

    api.expand();
    draw();
    refresh();
    loadMeetings().then(() => { if (meetings && meetings.length) draw(); }).then(openCalendars);
    return {
      refresh: () => refresh(),
      show,
      /** A notification was clicked while the canvas was open. */
      focusItem: async (id) => {
        focus = id;
        focusPending = true;
        if (view === "settings" || view === "feed") view = "today";
        await refresh();
      },
    };
  }

  const out = { createToday, todayApi, groups, sections, progress, focusFromHash, toTime, fromTime };
  if (typeof module !== "undefined" && module.exports) module.exports = out;
  else root.CompanionToday = out;
})(typeof window !== "undefined" ? window : globalThis);
