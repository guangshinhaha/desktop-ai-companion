// The prototype's quick-capture panel (#255). One input. The page holds nothing that only exists in the page: the line
// and its date are saved to Rust on every change, because blur destroys this web view at any moment, and Rust clears
// the draft itself when an add succeeds. A typed line is read by the local date rules (dates.js): no model, no network.
// It listens for no Tauri event, sets no timer, keeps nothing in the browser and draws text nodes only. A waiting
// approval is shown read-only: the panel never answers it, and the command that answers is not named in this file.
(function (root) {
  "use strict";

  /**
   * `invoke(cmd, args)`: Tauri's command seam. `now()`: the clock. Returns `load`, `key` (a keydown anywhere in the
   * panel) and `typed` (the input's value changed).
   */
  function createQuick(doc, invoke, D, P, now = () => new Date()) {
    const input = doc.getElementById("line");
    const results = doc.getElementById("results");

    let line = "";
    let picked = null; // { due }: a date chosen in the panel. due null is a deliberate "No date".
    let pickedWins = false; // a pick made over a date the line has
    let frozen = null; // the date a reopened line was saved with, as a time, until the line is edited
    let choices = false; // the Day, Time and No date choices are open
    let notice = "";
    let added = null; // the words of the card after an add
    let duplicate = false;
    let busy = false;
    let rows = [];
    let selected = 0;
    let approval = null;
    let touched = false; // the officer has typed since the page opened: a saved draft must never replace it

    const secs = () => now().getTime() / 1000;

    function el(tag, text, attrs = {}) {
      const e = doc.createElement(tag);
      if (text) e.textContent = text;
      for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
      return e;
    }

    // ---- what the line says --------------------------------------------------------------------------------------

    /** The line as a to-do: { parsed, title, due, dated, passed } or null when it is not one. */
    function read() {
      if (!line.trim()) return null;
      const parsed = D.parseTodo(line, now());
      if (!parsed) return null;
      const own = parsed.recognised && !parsed.needsTime ? parsed.due : undefined;
      let due = null;
      let dated = false;
      if (picked && (pickedWins || (own === undefined && frozen === null))) {
        due = picked.due;
        dated = true;
      } else if (frozen !== null) {
        due = frozen;
        dated = true;
      } else if (own !== undefined) {
        due = own;
        dated = true;
      }
      // A time that has gone by must be picked again.
      const passed = due !== null && due <= secs();
      return { parsed, own, title: parsed.title.trim(), due, dated: dated && !passed, passed };
    }

    function save() {
      const r = read();
      const fromPick = !!picked && (pickedWins || !r || (r.own === undefined && frozen === null));
      const body = fromPick
        ? { line, from: "picked", due: picked.due }
        : { line, from: "line", due: r && r.dated ? r.due : null };
      // Not awaited: the calls reach Rust in the order they are made. A refused draft leaves Rust's as it was.
      Promise.resolve(invoke("quick_set", { draft: body })).catch(() => {});
    }

    // ---- drawing ---------------------------------------------------------------------------------------------------

    function approvalCard() {
      const a = approval;
      const card = el("div", "", { class: "card", "data-kind": "approval" });
      const list = el("dl");
      const add = (k, v) => {
        if (!v) return;
        list.append(el("dt", k), el("dd", v));
      };
      add("Approving as", a.officer);
      add("Task", a.task);
      add("App", a.app);
      add("Step", a.step);
      add("The task says", a.summary);
      add("What will happen", a.will_do);
      add("Undo", `The task says this can be undone: ${a.undoable_claim ? "yes" : "no"}. The companion cannot check that.`);
      const open = el("button", "Open the approval", { type: "button" });
      open.addEventListener("click", () => {
        Promise.resolve(invoke("approval_show")).catch(() => {});
      });
      // The button comes first, so it is never scrolled out of view under the details.
      card.append(el("h3", "Approval needed"), open);
      if (a.unknown) card.append(el("p", "The recording could not tell whether this step commits, so it is treated as one that does."));
      card.append(list);
      return card;
    }

    function choicesRow(r) {
      const today = now();
      const days = [];
      for (let i = 0; i < 60; i++) {
        const d = new Date(today.getFullYear(), today.getMonth(), today.getDate() + i);
        days.push([`${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`, D.formatDay(d, today)]);
      }
      const times = [];
      for (let m = 0; m < 24 * 60; m += 30) {
        const v = `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
        times.push([v, v]);
      }
      const select = (label, options, chosen) => {
        const s = el("select", "", { "aria-label": label });
        s.replaceChildren(...options.map(([value, text]) => el("option", text, { value })));
        s.value = chosen;
        return s;
      };
      const day = select("Day", days, days[0][0]);
      const time = select("Time", times, "09:00");
      const set = el("button", "Set", { type: "button" });
      set.addEventListener("click", () => {
        const [y, mo, d] = day.value.split("-").map(Number);
        const [h, mi] = time.value.split(":").map(Number);
        pick(new Date(y, mo, d, h, mi).getTime() / 1000);
      });
      const none = el("button", "No date", { type: "button" });
      none.addEventListener("click", () => pick(null));
      const row = el("div", "", { class: "choices" });
      row.append(day, time, set, none);
      return row;
    }

    function previewCard(r) {
      const card = el("div", "", { class: "card", "data-kind": "todo" });
      card.append(el("h3", r.title || "What is it about? Type it before the date"));
      let when;
      if (r.passed) when = "That time has passed. Press Return or Tab to pick another.";
      else if (!r.dated) when = "No date yet. Press Return or Tab to choose one.";
      else when = r.due === null ? "No date" : D.format(r.due, now());
      card.append(el("p", when, { class: "meta" }));
      if (duplicate) {
        card.append(el("p", "You already have this."));
        const again = el("button", "Add anyway", { type: "button" });
        again.addEventListener("click", () => add(true));
        card.append(again);
      }
      if (choices) card.append(choicesRow(r));
      return card;
    }

    function rowsList() {
      const items = P.listed(rows, now());
      const wrap = el("div");
      wrap.append(el("h2", "Today"));
      if (!items.length) {
        wrap.append(el("p", "Nothing due today"));
        return wrap;
      }
      if (selected >= items.length) selected = items.length - 1;
      const ul = el("ul", "", { class: "rows" });
      ul.replaceChildren(...items.map((it, i) => {
        const li = el("li", "", { "data-due": it.due });
        const b = el("button", "", { type: "button", "data-id": String(it.id), "data-selected": String(i === selected) });
        b.append(el("span", it.title, { class: "title" }), el("span", it.due === "overdue" ? "Overdue" : "Today", { class: "due" }));
        b.addEventListener("click", () => openItem(it.id));
        li.append(b);
        return li;
      }));
      wrap.append(ul);
      return wrap;
    }

    function draw() {
      const out = [];
      if (approval) out.push(approvalCard());
      if (notice) out.push(el("p", notice, { role: "alert" }));
      if (added) {
        const card = el("div", "", { class: "card", "data-kind": "added" });
        card.append(el("h3", added));
        out.push(card);
      }
      const r = read();
      if (line.trim()) {
        if (r) out.push(previewCard(r));
        else out.push(el("p", "Not a to-do. Return opens it in Chat, unsent.", { class: "meta" }));
      } else {
        out.push(rowsList());
      }
      results.replaceChildren(...out);
    }

    // ---- what the officer does ------------------------------------------------------------------------------------

    function pick(due) {
      if (due !== null && due <= secs()) {
        notice = "That time has passed. Pick a later one.";
        draw();
        return;
      }
      notice = "";
      picked = { due };
      pickedWins = true;
      frozen = null;
      choices = false;
      save();
      draw();
    }

    function openItem(id) {
      Promise.resolve(invoke("quick_open_item", { id })).catch(() => {
        notice = "Could not open that. Try again.";
        draw();
      });
    }

    async function refresh() {
      try {
        const list = await invoke("items_list");
        rows = Array.isArray(list) ? list : [];
      } catch (e) {
        rows = [];
      }
    }

    async function add(allowDuplicate) {
      const r = read();
      if (busy || !r || !r.title || !r.dated) return;
      busy = true;
      input.disabled = true;
      notice = "";
      draw();
      let result = null;
      try {
        result = await invoke("todo_add", { title: r.title, dueAt: r.due, classification: "", allowDuplicate });
      } catch (e) {
        result = null;
      }
      busy = false;
      input.disabled = false;
      if (!result) {
        notice = "Could not add that. Try again.";
      } else if (result.duplicate) {
        duplicate = true;
      } else {
        // Rust cleared the draft. The page empties its own line without telling Rust anything.
        const day = r.due !== null && r.due < endOfToday();
        added = day ? "Added to Today" : `Added to Tasks${r.due === null ? "" : `, ${D.format(r.due, now())}`}`;
        line = "";
        picked = null;
        pickedWins = false;
        frozen = null;
        choices = false;
        duplicate = false;
        input.value = "";
        await refresh();
      }
      draw();
      input.focus();
    }

    const endOfToday = () => {
      const t = now();
      return new Date(t.getFullYear(), t.getMonth(), t.getDate() + 1).getTime() / 1000;
    };

    async function toChat() {
      if (busy) return;
      busy = true;
      try {
        await invoke("quick_to_chat", { line });
      } catch (e) {
        notice = "Could not hand that to chat. Try again.";
        draw();
      } finally {
        busy = false;
      }
    }

    function commit() {
      if (busy) return;
      if (!line.trim()) {
        const items = P.listed(rows, now());
        if (items[selected]) openItem(items[selected].id);
        return;
      }
      const r = read();
      if (!r) return toChat();
      if (!r.title) {
        notice = "What is it about? Type it before the date.";
        draw();
        return;
      }
      if (!r.dated) {
        choices = true;
        draw();
        return;
      }
      if (duplicate) return; // "Add anyway" is the button
      return add(false);
    }

    /** The input's value changed. */
    function typed() {
      touched = true;
      const before = line;
      line = input.value;
      // A pick belongs to the line it was made on. A line replaced rather than edited (nothing of the old one left at
      // either end) is another to-do, and it does not inherit the date.
      if (picked && !stillEdit(before, line)) {
        picked = null;
        pickedWins = false;
      }
      frozen = null;
      added = null;
      duplicate = false;
      choices = false;
      notice = "";
      const r = read();
      if (r && r.own !== undefined) {
        picked = null;
        pickedWins = false;
      }
      if (!r && !line.trim()) {
        picked = null;
        pickedWins = false;
      }
      save();
      draw();
    }

    /** True when `next` is `prev` edited: they share at least half of the longer one at the start and end. The longer
     *  one, so a key over a selected line ("r" over "remind me to pay the bill") is a replacement, not an edit. */
    function stillEdit(prev, next) {
      if (!prev || !next) return true; // an emptied line is handled below
      let a = 0;
      while (a < prev.length && a < next.length && prev[a] === next[a]) a++;
      let b = 0;
      while (b < prev.length - a && b < next.length - a && prev[prev.length - 1 - b] === next[next.length - 1 - b]) b++;
      return a + b >= Math.max(prev.length, next.length) / 2;
    }

    function key(e) {
      const target = e.target && (e.target.tagName || e.target.tag || "");
      const onControl = /^(button|select)$/i.test(target);
      if (e.key === "Escape") {
        // Closes the panel. The draft stays.
        Promise.resolve(invoke("quick_close")).catch(() => {});
      } else if (e.key === "Enter" && !e.isComposing) {
        // A held key repeats: on the emptied line it would open the first Today row instead of showing "Added".
        if (!onControl && !e.repeat) commit();
      } else if (e.key === "Tab" && !e.shiftKey && !choices && line.trim()) {
        const r = read();
        if (r && r.title) {
          choices = true;
          draw();
          if (e.preventDefault) e.preventDefault();
        }
      } else if ((e.key === "ArrowDown" || e.key === "ArrowUp") && !line.trim()) {
        const n = P.listed(rows, now()).length;
        if (n) {
          selected = (selected + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
          draw();
          if (e.preventDefault) e.preventDefault();
        }
      }
    }

    async function load() {
      let draft = null;
      try {
        draft = await invoke("quick_get");
      } catch (e) {
        draft = null;
      }
      // Restore the draft, then focus and select it at once, before the slower calls below. Anything typed before the
      // draft arrived is kept, and nothing typed after is selected over.
      if (!touched && draft && typeof draft.line === "string") {
        line = draft.line;
        input.value = line;
        if (draft.from === "picked") {
          picked = { due: typeof draft.due === "number" ? draft.due : null };
          pickedWins = true;
        } else if (typeof draft.due === "number") {
          // The date as a time: "tomorrow 5pm" typed on Monday stays Tuesday, not Wednesday.
          frozen = draft.due;
        }
      }
      input.focus();
      if (!touched && input.select) input.select();
      try {
        approval = (await invoke("approval_waiting")) || null;
      } catch (e) {
        approval = null;
      }
      await refresh();
      draw();
    }

    input.addEventListener("input", typed);
    return { load, key, typed };
  }

  const api = { createQuick };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else {
    root.addEventListener("DOMContentLoaded", () => {
      const q = createQuick(root.document, root.__TAURI__.core.invoke, root.CompanionDates, root.CompanionPanel);
      root.document.addEventListener("keydown", (e) => q.key(e));
      return q.load();
    });
  }
})(typeof window !== "undefined" ? window : globalThis);
