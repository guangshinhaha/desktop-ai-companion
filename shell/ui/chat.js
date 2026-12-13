// Chat in the canvas (#31, TD 8). The conversation lives in memory for as long as the canvas is
// open; the Rust side saves each answered turn to the local chat table. This file keeps nothing in
// the browser (no web storage, no cookies) and builds the page with text nodes only.
//
// A typed to-do (#163) is handled here too: nothing about it goes to chat. A line taken for one only
// because it names a date can be sent to chat instead, and only when the officer asks for that.
//
// Rules the tests pin down:
// - No classification set: nothing is sent, and what the officer typed stays in the input.
// - Refused or failed: the turn is taken back off the screen and the input is left as it was.
// - A dropped document asks for a summary; if it cannot be sent yet it waits for the officer.
// - A to-do is added only when the officer says so, with a title and a date they gave or declined.
(function (root) {
  "use strict";

  const node = typeof module !== "undefined" && module.exports;
  const R = node ? require("./router.js") : root.CompanionRouter;
  const D = node ? require("./dates.js") : root.CompanionDates;

  const CHECK_APP = "Some actions may have happened. Check the app before you run it again.";
  const SUMMARY_PROMPT = (name, text) => `Summarise this document in a few short paragraphs, then list any actions or deadlines it mentions.\n\nDocument: ${name}\n\n---\n${text}`;

  // The levels the page knows how to name. The build decides which of them it offers (profile_info, #219).
  const LEVEL_LABELS = {
    synthetic: "Made-up (synthetic)",
    personal: "Personal",
    "official-open": "Official (Open)",
    "official-closed": "Official (Closed)",
    restricted: "Restricted",
    confidential: "Confidential",
    secret: "Secret",
  };
  const PROTOTYPE_NOTICE = "Prototype: use made-up data only.";
  // What a dropped file answers when it cannot go ahead (#286). A drop is never met with silence.
  const WAIT_DROP = "Wait until I have finished, then drop the file again.";
  const WAIT_LEVEL = "Wait until I have finished. Your choice is kept, and the waiting document goes then.";
  const WAIT_ASK = "Wait until I have finished. Your message is still here.";
  const DOC_HELD = "The waiting document has not gone. Choose a level again, or drop it again, to send it.";
  const NO_PATHS = "I could not read what you dropped. Drop a .docx, .pdf or .txt file.";
  const ONE_AT_A_TIME = "Drop one document at a time.";
  const NO_LISTEN = "Dropping files does not work in this window right now.";

  /** Fill the classification select with the build's levels and show or hide the prototype notice. Nothing is pre-selected. */
  function applyProfile(doc, ui, info) {
    const levels = info && Array.isArray(info.levels) ? info.levels.filter((l) => typeof l === "string" && Object.prototype.hasOwnProperty.call(LEVEL_LABELS, l)) : [];
    const opt = (value, label) => {
      const o = doc.createElement("option");
      o.textContent = label;
      o.setAttribute("value", value);
      return o;
    };
    ui.select.replaceChildren(opt("", "Classification"), ...levels.map((l) => opt(l, LEVEL_LABELS[l])));
    ui.select.value = "";
    const prototype = !!info && info.profile === "prototype";
    ui.notice.textContent = prototype ? PROTOTYPE_NOTICE : "";
    ui.notice.hidden = !prototype;
  }

  /** Ask the shell which build this is. If it cannot say, no level is offered and the page says so. */
  async function loadProfile(doc, ui, invoke) {
    try {
      applyProfile(doc, ui, await invoke("profile_info"));
    } catch {
      applyProfile(doc, ui, { profile: "unknown", levels: [] });
      ui.notice.textContent = "Could not tell which build this is, so no classification is offered.";
      ui.notice.hidden = false;
    }
  }

  const CARDS = ["todo_when", "todo_confirm", "todo_duplicate", "schedule_confirm"];

  function createChat(doc, api, ui, opts = {}) {
    // ui: { input, select, log, status }. opts: { now, onTodoAdded, onState, card, savedCard, orb }. `card` is { set } and
    // `savedCard` the card a rebuilt main window restores (#253, decision 0018); without `card` nothing is saved.
    // `orb(state, size, label)` makes a thinking orb (orb.js, #269): main window only, and a reply never waits on it.
    const now = opts.now || (() => new Date());
    let messages = []; // what the service has seen and answered
    let turns = []; // what the officer sees: { role, text }
    let pendingDoc = null; // a dropped document not yet sent
    let busy = false;
    let levelDeferred = false; // a level was chosen while something ran and a document waited: send it when that ends
    let sendingDoc = false; // the waiting document is the one being sent now
    let kept = null; // the line the last turn put back, so a document that goes right after it does not wipe it (#286)
    let note = null; // a line to put back when what is running ends, which would otherwise wipe it (#286)
    let opened = false;
    let flow = null; // a question the companion has asked and is waiting on (task offer, inputs, learn)
    let officer = null; // who approves steps in a run; asked once, kept in memory only
    let lastRequest = null; // which path the latest request took, for "what did you do?"
    let proposedTitle = null; // the to-do the latest chat reply suggested, if any (#170)
    let reading = false; // a dropped file is being read: busy, but nothing is writing `messages`
    let discussing = null; // { id, title }: a talk about one feed card (#181), its own conversation
    let lastSent; // the card JSON last handed to opts.card.set, so streamed redraws do not repeat it
    const nodes = new WeakMap(); // a turn -> its node, so a streamed chunk updates the text and nothing is rebuilt
    let settled = false; // true once createChat has returned: a node drawn after that enters with an animation (main window only)
    const state = (name) => { if (opts.onState) opts.onState(name); }; // "working", "ready" or "error", for the assistant's panel

    /** The to-do card on screen as plain data, or null. Reads the live title field: `flow.title` goes stale once it is edited. */
    function cardOf(f) {
      if (!f || typeof f.kind !== "string" || !f.kind.startsWith("todo_")) return null;
      const title = f.titleField ? f.titleField.value : f.title;
      return { kind: f.kind, title, due: f.due, dated: f.dated, typed: (lastRequest && lastRequest.typed) || null };
    }

    /** Keeps the pending card where a rebuilt window can find it, only when it changed. */
    function saveCard() {
      if (!opts.card) return;
      const c = cardOf(flow);
      const json = JSON.stringify(c);
      if (json === lastSent) return;
      lastSent = json;
      try {
        Promise.resolve(opts.card.set(c)).catch(() => {});
      } catch (e) {
        // A card that cannot be kept is only lost on a rebuild; the screen is not affected.
      }
    }

    function el(tag, text, attrs) {
      const e = doc.createElement(tag);
      if (text) e.textContent = text;
      for (const [k, v] of Object.entries(attrs || {})) e.setAttribute(k, v);
      return e;
    }

    function open() {
      if (opened) return;
      opened = true;
      api.expand();
    }

    /** One node per turn, kept for as long as the turn is. A node first drawn after start-up carries `data-enter`,
     *  which only the main window's stylesheet reads; `animationend` removes it. */
    function enters(n) {
      if (!settled) return;
      n.setAttribute("data-enter", "");
      n.addEventListener("animationend", () => n.removeAttribute("data-enter"));
    }

    function nodeOf(t) {
      let n = nodes.get(t);
      if (!n) {
        n = el("p", t.text, { "data-role": t.role, ...(t.kind ? { "data-kind": t.kind } : {}) });
        nodes.set(t, n);
        enters(n);
      } else if (n.textContent !== t.text) n.textContent = t.text;
      return n;
    }

    function draw() {
      const wanted = turns.map(nodeOf);
      // Only the question still being asked has controls, and they stay at the bottom.
      if (flow && CARDS.includes(flow.kind)) {
        const fresh = !flow.element;
        wanted.push(card(flow));
        if (fresh) enters(flow.element);
      }
      if (discussing) wanted.push(discussBanner());
      // Rebuilding every node on each streamed chunk would restart an entrance animation, so a log that only grew is appended to.
      const have = Array.from(ui.log.children);
      if (have.length <= wanted.length && have.every((n, i) => n === wanted[i])) ui.log.append(...wanted.slice(have.length));
      else ui.log.replaceChildren(...wanted);
      ui.log.scrollTop = ui.log.scrollHeight;
      saveCard();
      if (turns.length) open();
    }

    /** Puts a started 64 px "working" orb in `node`, or returns null: no orb here, or it failed. Never throws. */
    function startOrb(node) {
      if (!opts.orb) return null;
      let orb = null;
      try {
        orb = opts.orb("working", 64);
        node.append(orb.el);
        ui.log.scrollTop = ui.log.scrollHeight; // the orb makes the reply 64 px taller after draw() scrolled; keep it in view
        orb.start();
        return orb;
      } catch (e) {
        try {
          if (orb && orb.el && typeof orb.el.remove === "function") orb.el.remove(); // do not leave a still canvas in the reply
        } catch (e2) {
          // nothing more to do
        }
        return null;
      }
    }

    function stopOrb(orb) {
      if (!orb) return;
      try {
        orb.stop();
        if (typeof orb.el.remove === "function") orb.el.remove();
      } catch (e) {
        // an orb that will not stop is only a picture; the turn goes on
      }
    }

    let heldBriefing = null; // a briefing that arrived while a reply was streaming

    /** Shows a briefing the officer missed because a turn was in flight. Local text only. */
    function flushBriefing() {
      if (heldBriefing === null) return;
      turns.push({ role: "assistant", text: heldBriefing, kind: "briefing" });
      heldBriefing = null;
      draw();
    }

    /**
     * The morning briefing (#260), on the first open of the day. `opts.briefing.take()` is claimed once a day in
     * Rust, so calling this on every load and every time the window comes back is safe. The text is a local turn:
     * it is in `turns` for the officer to read and never in `messages`, so no later send carries it to the model.
     */
    async function briefing() {
      if (!opts.briefing) return false;
      let b;
      try {
        b = await opts.briefing.take();
      } catch (e) {
        return false;
      }
      if (!b || typeof b !== "object") return false;
      const text = briefingText(b);
      if (busy) {
        heldBriefing = text;
        return true;
      }
      turns.push({ role: "assistant", text, kind: "briefing" });
      draw();
      return true;
    }

    /** "Discussing: TITLE" and the way out. The title is the card's, drawn as text. */
    function discussBanner() {
      // One node per discussion, so a streamed chunk's redraw does not rebuild it.
      if (discussing.node) return discussing.node;
      const box = el("div", "", { class: "card", "data-discuss": "true" });
      const stop = el("button", "Stop discussing", { type: "button" });
      stop.addEventListener("click", () => stopDiscussion());
      box.replaceChildren(el("p", `Discussing: ${discussing.title}`), stop);
      discussing.node = box;
      return box;
    }

    function say(text, alert) {
      ui.status.textContent = text;
      ui.status.setAttribute("role", alert ? "alert" : "status");
      if (text) open();
    }

    function classification() {
      return ui.select.value;
    }

    /** A refusal that has to outlast what is running. It joins the line already showing, and `settleNote` puts it back. */
    function refuse(text) {
      note = text;
      const now = ui.status.textContent;
      say(now.includes(text) ? now : now ? `${now} ${text}` : text, true);
    }

    /** Nothing is running any more, so a line that said to wait goes: from the status and from the note. */
    function clearNote() {
      if (!note) return;
      const text = note;
      note = null;
      const rest = ui.status.textContent.replace(text, "").trim();
      say(rest, rest !== "" && ui.status.getAttribute ? ui.status.getAttribute("role") === "alert" : false);
    }

    function settleNote() {
      if (!note) return;
      const text = note;
      note = null;
      kept = text;
      const now = ui.status.textContent;
      if (!now.includes(text)) say(now ? `${now} ${text}` : text, true);
    }

    /** Puts back a line a following turn wiped. */
    function restoreNote(text) {
      if (!text) return;
      const now = ui.status.textContent;
      if (!now.includes(text)) say(now ? `${now} ${text}` : text, true);
    }

    /** What ran has ended. A document that waited for the level the officer chose meanwhile goes now, at that level. */
    async function resumeDoc(ok = true) {
      const keep = kept;
      if (!levelDeferred) return;
      levelDeferred = false;
      if (!pendingDoc || !classification()) return;
      if (ok) { await sendDoc(); restoreNote(keep); return; }
      // What ran failed. Its error stays on screen; the document does not go over it.
      note = null;
      const rest = ui.status.textContent.replace(WAIT_LEVEL, "").trim();
      say(rest ? `${rest} ${DOC_HELD}` : DOC_HELD, true);
    }

    // One turn. `label` is what the officer sees for their side; `content` is what is sent.
    async function turn(content, label) {
      if (busy) return false;
      // A discussion has no classification to choose: the shell takes the card's own from its store.
      if (!discussing && !classification()) {
        say("Choose a classification for this chat first. Nothing was sent.", true);
        return false;
      }
      busy = true;
      kept = null;
      state("working");
      say("");
      const shown = turns.length;
      turns.push({ role: "user", text: label }, { role: "assistant", text: "" });
      draw();
      const reply = turns[turns.length - 1];
      nodes.get(reply).setAttribute("data-pending", ""); // with no orb (other windows) the stylesheet shows "Thinking…" on the empty reply; the orb replaces those words
      const outgoing = [...messages, { role: "user", content }];
      // The orb sits in the empty reply while it is pending. It goes on the first text and on every way out of the turn.
      const orb = startOrb(nodes.get(reply));
      const into = discussing; // a Stop pressed mid-reply does nothing, but the turn still ends where it began
      let r;
      try {
        const onChunk = (chunk) => {
          reply.text += chunk;
          if (reply.text) stopOrb(orb);
          draw();
        };
        r = into ? await api.discuss(into.id, outgoing, onChunk) : await api.send(classification(), outgoing, onChunk);
      } catch (e) {
        r = { ok: false, error: { message: "Could not send that. Your text is still here. Try again." } };
      } finally {
        stopOrb(orb);
      }
      busy = false;
      nodes.get(reply).removeAttribute("data-pending");
      state(r.ok ? "ready" : "error");
      if (!r.ok) {
        turns.length = shown; // take the turn back; the officer's text is still where it was
        flushBriefing();
        draw();
        say((r.error && r.error.message) || "Could not send that. Your text is still here. Try again.", true);
        settleNote();
        return false;
      }
      settleNote();
      messages = [...outgoing, { role: "assistant", content: reply.text }];
      flushBriefing();
      if (into) return true; // a discussion never suggests a to-do
      // The reply suggested a to-do (#170). It is already in the list as a proposal; the officer accepts it
      // there. Nothing here adds it, accepts it or starts anything. The title is shown as text only.
      const p = r.proposed;
      proposedTitle = p && typeof p === "object" && typeof p.title === "string" ? p.title : null;
      if (proposedTitle !== null) {
        turns.push({ role: "assistant", text: `Suggested a to-do: ${proposedTitle}. Accept it in your list if you want it.` });
        draw();
        if (opts.onTodoAdded) opts.onTodoAdded();
      }
      return true;
    }

    /** What the officer's last request was, when it went to chat. */
    const chatRequest = (sent) => ({ path: "chat", sent, ...(sent && proposedTitle !== null ? { proposed: proposedTitle } : {}) });

    // A local turn: answered on this machine, never sent to chat, never saved to chat history.
    function local(shown, reply) {
      turns.push({ role: "user", text: shown }, { role: "assistant", text: reply });
      draw();
    }

    async function chatPath(text) {
      const ok = await turn(text, text);
      lastRequest = chatRequest(ok);
      return ok;
    }

    /** A chat turn that stands on its own: the waiting document goes after it, once its own request is recorded. */
    async function chatAndResume(text) {
      const ok = await chatPath(text);
      await resumeDoc(ok);
      return ok;
    }

    // A discussion about one feed card (#181). Its messages are its own: it starts with none, and stopping
    // clears them, so article text never reaches an ordinary chat that can suggest a to-do. Both buttons do
    // nothing while a turn is in flight, because `turn` writes `messages` when the reply arrives.
    function startDiscussion(card) {
      if (!card || !Number.isInteger(card.id) || typeof card.title !== "string") return false;
      // A reply in flight owns \`messages\`, so Discuss waits. A document being read does not: the discussion wins (see \`drop\`).
      if (busy && !reading) {
        say("Wait for the reply to finish first.", true);
        return false;
      }
      if (flow) {
        say("Finish or cancel the question above first.", true);
        return false;
      }
      pendingDoc = null; // a document still waiting for a classification is dropped, never sent to a discussion
      messages = [];
      discussing = { id: card.id, title: card.title };
      lastRequest = { path: "discuss", sent: false };
      say("");
      draw();
      return true;
    }

    function stopDiscussion() {
      if (busy || !discussing) return false;
      discussing = null;
      messages = [];
      say("");
      draw();
      return true;
    }

    async function discussPath(text) {
      const ok = await turn(text, text);
      lastRequest = { path: "discuss", sent: ok };
      return ok;
    }

    function offerTask(task, explicit, text) {
      flow = { kind: "offer_task", task, explicit, text };
      lastRequest = { path: "task", task: task.name, started: false };
      local(text, offerText(task));
    }

    // What the officer is told before a task runs (#42). A task that diverged because the app changed says so,
    // and a newer recording that has not passed yet is offered on its own: "new" runs it to verify it.
    function offerText(task) {
      const step = /^s[0-9]+$/.test(task.flagged_step || "") ? ` at step ${task.flagged_step}` : "";
      const cand = task.candidate && task.candidate.version ? ` A new recording of it has been saved but has not passed yet. Say "new" to run the new recording and verify it, or "yes" to run the current one.` : "";
      if (task.status === "needs_verification") {
        return `I have a saved task called "${task.name}", but it needs verification: it stopped${step} last time, so the app may have changed.${cand || " Run it anyway? Say yes or no."} Each step that changes something still asks you first.`;
      }
      if (cand) return `I have a saved task called "${task.name}".${cand}`;
      if (task.status === "unverified") return `I have a saved task called "${task.name}". It has not finished a run yet. Run it? Say yes or no.`;
      return `I have a saved task called "${task.name}". Run it? Say yes or no.`;
    }

    async function startTask() {
      const { task, values } = flow;
      flow = null;
      const inputs = {};
      task.inputs.forEach((inp, i) => { inputs[inp.name] = values[i]; });
      busy = true;
      kept = null; // a line an earlier turn put back is not this run's
      state("working");
      let r;
      try {
        r = await api.replay(task, inputs, officer);
      } catch (e) {
        r = { ok: false, message: "The task could not be started." };
      }
      busy = false;
      clearNote();
      state(r.ok ? "ready" : "error");
      flushBriefing();
      // A run can fail after it started. That is never "did not run": the officer might redo a step (#148).
      const unfinished = !r.ok && r.started === true;
      lastRequest.started = !!r.ok || unfinished;
      lastRequest.outcome = r.ok ? r.outcome || "done" : unfinished ? "did not finish" : "not started";
      const extra = r.ok && typeof r.verification_note === "string" ? ` ${r.verification_note}` : "";
      const failed = unfinished ? `The run did not finish. ${CHECK_APP} Reason: ${r.message}` : r.message || "The task could not be started.";
      turns.push({ role: "assistant", text: (r.ok ? `Finished with outcome: ${lastRequest.outcome}.` : failed) + extra });
      draw();
      await resumeDoc(r.ok);
    }

    // Asks for the officer's name if it is not known, then each input in turn. Nothing is defaulted
    // or guessed: an empty answer asks again, and the run starts only once every input is given.
    async function collect() {
      if (!officer) {
        flow.kind = "need_officer";
        turns.push({ role: "assistant", text: "Who is approving this run? Give your name or officer id." });
        draw();
        return true;
      }
      flow.kind = "collecting";
      const inp = flow.task.inputs[flow.values.length];
      if (!inp) return startTask();
      const extra = inp.choices ? ` Choices: ${inp.choices.join(", ")}.` : "";
      turns.push({ role: "assistant", text: `What is ${inp.name.replace(/_/g, " ")}?${extra}` });
      draw();
      return true;
    }

    async function continueFlow(text) {
      const f = flow;
      const cancel = R.norm(text) === "cancel";
      if (f.kind === "offer_task") {
        if (f.task.candidate && f.task.candidate.version && ["new", "verify", "verify new", "run new", "the new one"].includes(R.norm(text))) {
          // The new recording runs as its own version, with its own inputs. Only its own finished run makes it the default.
          const c = f.task.candidate;
          flow = { kind: "collecting", task: { id: f.task.id, name: f.task.name, version: c.version, inputs: c.inputs || [] }, values: [] };
          turns.push({ role: "user", text });
          draw();
          return collect();
        }
        if (R.isYes(text)) {
          flow = { kind: "collecting", task: f.task, values: [] };
          turns.push({ role: "user", text });
          draw();
          return collect();
        }
        if (R.isNo(text)) {
          flow = null;
          if (f.explicit) { lastRequest.outcome = "declined"; local(text, "OK. I did not run it."); return true; }
          return chatAndResume(f.text); // only mentioned the task: it was a chat after all
        }
        flow = null;
        return ask(text); // something else: a new request
      }
      if (f.kind === "offer_learn") {
        if (R.isYes(text)) {
          flow = { kind: "ask_app" };
          local(text, "Which app will you do it in? Give its bundle id, for example com.apple.TextEdit. Say cancel to stop.");
          return true;
        }
        if (R.isNo(text)) { flow = null; return chatAndResume(f.text); }
        flow = null;
        return ask(text);
      }
      if (f.kind === "ask_app") {
        if (cancel) { flow = null; local(text, "OK. Nothing was recorded."); return true; }
        const bundle = text.trim();
        if (!/^[A-Za-z0-9][A-Za-z0-9.-]*$/.test(bundle) || !bundle.includes(".")) {
          local(text, "That is not a bundle id. It looks like com.apple.TextEdit. Try again, or say cancel.");
          return true;
        }
        flow = null;
        let r;
        try { r = await api.record(bundle); } catch (e) { r = { ok: false, message: "Recording could not start." }; }
        lastRequest.recording = !!r.ok;
        local(text, r.ok ? "Recording. Do the task once in that app. I will show you what I learned to review when you stop." : r.message || "Recording could not start.");
        return true;
      }
      if (cancel) { flow = null; lastRequest.outcome = "cancelled"; local(text, "OK. I did not run it."); return true; }
      if (f.kind === "need_officer") {
        const name = text.trim();
        turns.push({ role: "user", text: "(answer entered)" });
        if (name.length > 80) {
          turns.push({ role: "assistant", text: "That name is too long. Try again, or say cancel." });
          draw();
          return true;
        }
        officer = name;
        return collect();
      }
      // collecting: one input at a time
      const inp = f.task.inputs[f.values.length];
      let value = text.trim();
      if (inp.choices) value = inp.choices.find((c) => R.norm(c) === R.norm(value)) || "";
      turns.push({ role: "user", text: "(answer entered)" });
      if (!value) {
        turns.push({ role: "assistant", text: inp.choices ? `Pick one of: ${inp.choices.join(", ")}.` : "I need a value for that. I will not guess one." });
        draw();
        return true;
      }
      f.values.push(value);
      return collect();
    }

    // ---- scheduled runs (#261, decision 0023) ----
    // "every Monday 8am, draft the weekly report" is parsed here from the officer's own words, with no model. The card
    // shows all of it, and nothing is saved until Confirm. A confirmed schedule counts as the officer starting each run.

    const DAY_NAMES = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
    const clockText = (m) => `${m % 720 < 60 ? 12 : Math.floor((m % 720) / 60)}${m % 60 ? `:${String(m % 60).padStart(2, "0")}` : ""}${m < 720 ? "am" : "pm"}`;
    const scheduleText = (f) => `Every ${DAY_NAMES[f.weekday]} at ${clockText(f.minute)}: ${f.title}`;

    function startSchedule(s, text) {
      lastRequest = { path: "schedule", state: "waiting" };
      turns.push({ role: "user", text });
      if (s.minute === null || !s.title) {
        lastRequest.state = "dropped";
        reply(s.minute === null
          ? "What time? Say it again with a time, for example: every Monday 8am, draft the weekly report. Nothing was scheduled."
          : "What should I do then? Say it again with the task, for example: every Monday 8am, draft the weekly report. Nothing was scheduled.");
        return;
      }
      flow = { kind: "schedule_confirm", weekday: s.weekday, minute: s.minute, title: s.title };
      reply(`Set up this schedule? ${scheduleText(flow)}. Each run counts as you starting it, makes a draft you read in the app, and sends nothing. I remind you at that time, and it runs the next time the app opens or wakes, and says if it ran late.`);
    }

    function dropSchedule() {
      flow = null;
      lastRequest.state = "dropped";
      say("");
      reply("OK. I did not schedule it.");
    }

    async function confirmSchedule(f) {
      if (busy) return false;
      if (!classification()) { say("Choose a classification for this schedule first. Nothing was saved.", true); return false; }
      busy = true;
      say("");
      try {
        await api.scheduleAdd({ title: f.title, classification: classification(), weekday: f.weekday, minute: f.minute });
      } catch (e) {
        busy = false;
        say("Could not set that up. Nothing was scheduled.", true);
        return false;
      }
      busy = false;
      flow = null;
      lastRequest = { path: "schedule", state: "added", text: scheduleText(f) };
      reply(`Scheduled: ${scheduleText(f)}. You can pause or delete it in Settings.`);
      if (opts.onScheduleAdded) opts.onScheduleAdded();
      return true;
    }

    /** The officer typed instead of pressing a button. */
    async function continueSchedule(text) {
      const f = flow;
      if (R.isYes(text)) { turns.push({ role: "user", text }); return confirmSchedule(f); }
      if (R.norm(text) === "cancel" || R.isNo(text)) { turns.push({ role: "user", text }); dropSchedule(); return true; }
      // Anything else is a new request: the card is dropped and nothing is scheduled.
      flow = null;
      lastRequest.state = "dropped";
      reply("I did not schedule that.");
      const ok = await ask(text);
      if (!ok && !ui.input.value) ui.input.value = text;
      return ok;
    }

    // ---- typed to-dos ----
    // A to-do flow is { kind, title, due, dated }. `dated` is true once the officer has given a date
    // or chosen none.

    function reply(text) {
      turns.push({ role: "assistant", text });
      draw();
    }

    /** Asks for whatever is still missing, or shows the card to confirm. */
    function askTodo(todo) {
      const kind = !todo.title ? "todo_title" : !todo.dated ? "todo_when" : "todo_confirm";
      flow = { kind, title: todo.title, due: todo.due, dated: todo.dated };
      if (kind === "todo_title") return reply("What should I remind you about?");
      if (kind === "todo_when") return reply("When? Pick a day and time, or type one such as Friday, tomorrow 3pm or 5 Dec.");
      reply(`Add this to-do? ${flow.due === null ? "No date" : D.format(flow.due, now())}.`);
    }

    function startTodo(todo, text) {
      // `typed` is the line as written, kept while it can still go to chat: not for "remind me".
      lastRequest = { path: "todo", state: "waiting", typed: !todo.remindMe && todo.title ? text : null };
      turns.push({ role: "user", text });
      askTodo({ title: todo.title, due: todo.due, dated: todo.recognised && !todo.needsTime });
    }

    function dropTodo(said) {
      flow = null;
      lastRequest.state = "dropped";
      say("");
      reply(said);
    }

    /** It was not a to-do after all: the line goes to chat as typed. If it cannot, the card stays. */
    async function askChat(f) {
      const { typed } = lastRequest;
      flow = null;
      const ok = await turn(typed, typed);
      if (ok) lastRequest = chatRequest(true);
      else { flow = f; draw(); }
      await resumeDoc(ok);
      return ok;
    }

    async function addTodo(f, allowDuplicate) {
      if (busy) return false;
      const title = (f.titleField ? f.titleField.value : f.title).trim();
      if (!title) { say("A to-do needs a title.", true); return false; }
      f.title = title;
      // A card left open past its time would save a time that can never notify: ask again.
      if (f.due !== null && f.due <= now().getTime() / 1000) {
        reply("That time has passed.");
        askTodo({ title, due: null, dated: false });
        return false;
      }
      busy = true;
      kept = null; // a line an earlier turn put back is not this run's
      say("");
      let r;
      try {
        r = await api.todoAdd({ title, dueAt: f.due, classification: classification(), allowDuplicate });
      } catch (e) {
        busy = false;
        clearNote();
        flushBriefing();
        say("Could not add that. Try again.", true);
        await resumeDoc(false);
        return false;
      }
      busy = false;
      clearNote();
      flushBriefing();
      if (r.duplicate) {
        flow = { kind: "todo_duplicate", title, due: f.due, dated: true };
        reply("You already have this.");
        await resumeDoc();
        return true;
      }
      flow = null;
      const date = f.due === null ? null : D.format(f.due, now());
      lastRequest = { path: "todo", state: "added", date };
      reply(`Added: ${title}, ${date || "no date"}.`);
      if (opts.onTodoAdded) opts.onTodoAdded();
      await resumeDoc();
      return true;
    }

    function setDue(f, due) {
      if (due !== null && due <= now().getTime() / 1000) { say("That time has passed. Pick a later one.", true); return; }
      say("");
      askTodo({ title: f.title, due, dated: true });
    }

    function select(label, options, chosen) {
      const s = el("select", "", { "aria-label": label });
      s.replaceChildren(...options.map(([value, text]) => el("option", text, { value })));
      s.value = chosen;
      return s;
    }

    function button(f, label, press) {
      const b = el("button", label, { type: "button" });
      // A button on a card that has been replaced does nothing.
      b.addEventListener("click", () => { if (flow === f && !busy) press(); });
      return b;
    }

    // Built once per question, so what the officer has picked survives a redraw.
    function card(f) {
      if (f.element) return f.element;
      const box = el("div", "", { class: "card" });
      if (f.kind === "schedule_confirm") {
        box.replaceChildren(button(f, "Confirm", () => confirmSchedule(f)), button(f, "Cancel", () => dropSchedule()));
        f.element = box;
        return box;
      }
      const cancel = button(f, "Cancel", () => dropTodo("OK. I did not add it."));
      const end = lastRequest.typed ? [cancel, button(f, "Ask chat instead", () => askChat(f))] : [cancel];
      if (f.kind === "todo_when") {
        const today = now();
        const days = [];
        for (let i = 0; i < 60; i++) {
          const d = new Date(today.getFullYear(), today.getMonth(), today.getDate() + i);
          days.push([`${d.getFullYear()}-${d.getMonth()}-${d.getDate()}`, D.formatDay(d, today)]);
        }
        const times = [];
        for (let m = 0; m < 24 * 60; m += 30) {
          const value = `${String(Math.floor(m / 60)).padStart(2, "0")}:${String(m % 60).padStart(2, "0")}`;
          times.push([value, value]);
        }
        const day = select("Day", days, days[0][0]);
        const time = select("Time", times, "09:00");
        const set = button(f, "Set", () => {
          const [y, mo, d] = day.value.split("-").map(Number);
          const [h, mi] = time.value.split(":").map(Number);
          setDue(f, new Date(y, mo, d, h, mi).getTime() / 1000);
        });
        box.replaceChildren(day, time, set, button(f, "No date", () => setDue(f, null)), ...end);
      } else if (f.kind === "todo_confirm") {
        const title = el("input", "", { type: "text", "aria-label": "To-do title", autocomplete: "off" });
        title.value = f.title;
        title.addEventListener("input", saveCard);
        title.addEventListener("keydown", (e) => { if (e.key === "Enter" && !e.isComposing && flow === f) addTodo(f, false); });
        f.titleField = title;
        const change = button(f, "Change", () => { say(""); askTodo({ title: title.value.trim(), due: null, dated: false }); });
        box.replaceChildren(title, button(f, "Add", () => addTodo(f, false)), change, ...end);
      } else {
        box.replaceChildren(button(f, "Add anyway", () => addTodo(f, true)), ...end);
      }
      f.element = box;
      return box;
    }

    /** The officer typed instead of pressing a button. */
    async function continueTodo(text) {
      const f = flow;
      if (R.isWhatDidYouDo(text)) { local(text, whatDidYouDo()); return true; }
      const word = R.norm(text);
      if (CARDS.includes(f.kind) && lastRequest.typed && (word === "chat" || word === "ask chat")) return askChat(f);
      if (word === "cancel" || (f.kind !== "todo_title" && R.isNo(text))) {
        turns.push({ role: "user", text });
        dropTodo("OK. I did not add it.");
        return true;
      }
      const parsed = D.parseTodo(text, now());
      if (f.kind === "todo_title") {
        turns.push({ role: "user", text });
        const own = parsed && parsed.remindMe ? parsed : null;
        const dated = !!own && own.recognised && !own.needsTime;
        askTodo({ title: own ? own.title : text, due: dated ? own.due : f.due, dated: dated || f.dated });
        return true;
      }
      if (f.kind === "todo_when") {
        // A line with its own words in it is a new request, not an answer.
        if (!(parsed && (parsed.remindMe || (parsed.recognised && parsed.title)))) {
          turns.push({ role: "user", text });
          if (word === "no date") { setDue(f, null); return true; }
          if (parsed && parsed.recognised && !parsed.needsTime) { setDue(f, parsed.due); return true; }
          reply(parsed && parsed.needsTime
            ? "I need a day and an exact time that is still ahead, such as 3pm or 15:00. Pick them above, type something like tomorrow 3pm, or say cancel."
            : "I did not catch a date and time. Pick them above, type something like Friday, tomorrow 3pm or 5 Dec, or say cancel.");
          return true;
        }
      } else if (R.isYes(text)) {
        turns.push({ role: "user", text });
        return addTodo(f, f.kind === "todo_duplicate");
      }
      flow = null;
      lastRequest.state = "dropped";
      reply(`I did not add "${f.title}".`);
      const ok = await ask(text);
      if (!ok && !ui.input.value) ui.input.value = text;
      return ok;
    }

    function whatDidYouDo() {
      const r = lastRequest;
      if (!r) return "I have not done anything yet.";
      if (r.path === "todo") {
        if (r.state === "added") return `I took the to-do path: I added it ${r.date ? `for ${r.date}` : "with no date"}. Nothing went to chat.`;
        return `I took the to-do path, but ${r.state === "waiting" ? "I have not added it yet" : "I did not add it"}. Nothing went to chat.`;
      }
      if (r.path === "schedule") return r.state === "added" ? `I took the schedule path: you confirmed "${r.text}". Nothing runs until its time, and nothing went to chat.` : `I took the schedule path, but ${r.state === "waiting" ? "you have not confirmed it yet" : "I did not schedule it"}. Nothing went to chat.`;
      if (r.path === "discuss") return r.sent ? "I took the discuss path: your question went to chat about the article, with no tools and no suggestions. Nothing was started." : "I took the discuss path, but it was not sent.";
      if (r.path === "chat") return r.sent ? `I took the chat path: your request went to chat.${r.proposed ? " It suggested a to-do, which is in your list for you to accept. I did not start anything." : ""}` : "I took the chat path, but it was not sent.";
      if (r.path === "task") {
        const how = r.outcome === "did not finish" ? `started it, but it did not finish. ${CHECK_APP.slice(0, -1)}` : r.started ? `ran it (${r.outcome})` : r.outcome ? `${r.outcome}, so it did not run` : "offered it, and it has not run";
        return `I took the task path: I matched your saved task "${r.task}" and ${how}. Nothing went to chat.`;
      }
      if (r.path === "learn") return `I took the learn path: I have no recording for that, so I offered to learn it${r.recording ? " and started recording" : ""}. Nothing went to chat.`;
      return "I looked for a saved task and found no match, so I answered here. Nothing went to chat.";
    }

    async function ask(given) {
      const text = (given !== undefined ? given : ui.input.value).trim();
      if (!text || busy) return false;
      const clear = () => { if (given === undefined) ui.input.value = ""; };
      say("");
      if (R.isWhatDidYouDo(text)) { clear(); local(text, whatDidYouDo()); return true; }
      // In a discussion every line goes to it, with no routing to tasks or to-dos, until it is stopped.
      if (discussing) {
        const ok = await discussPath(text);
        if (ok) clear();
        return ok;
      }
      if (flow) { clear(); return flow.kind === "schedule_confirm" ? continueSchedule(text) : flow.kind.startsWith("todo_") ? continueTodo(text) : continueFlow(text); }
      let tasks = [];
      try { tasks = (await api.tasks()) || []; } catch (e) { tasks = []; }
      if (busy) { refuse(WAIT_ASK); return false; } // a file was dropped while the lookup ran; the typed text stays
      const r = R.route(text, tasks, now(), { schedules: opts.schedules === true });
      if (r.path === "schedule") { clear(); startSchedule(r.schedule, text); return true; }
      if (r.path === "todo") { clear(); startTodo(r.todo, text); return true; }
      if (r.path === "task") { clear(); offerTask(r.task, r.explicit, text); return true; }
      if (r.path === "none") {
        clear();
        lastRequest = { path: "none" };
        local(text, r.reason === "ambiguous" ? "Two saved tasks have that name. Rename one so I can tell them apart." : `I have no saved task called "${r.target}".${tasks.length ? " Saved tasks: " + tasks.map((k) => k.name).join(", ") + "." : " None are saved yet."}`);
        return true;
      }
      if (r.path === "learn") {
        clear();
        flow = { kind: "offer_learn", text };
        lastRequest = { path: "learn" };
        local(text, "I do not have a recording for that yet. Do it once and I will learn it? Say yes, or no to ask chat instead.");
        return true;
      }
      const ok = await chatPath(text);
      if (ok) clear();
      await resumeDoc(ok);
      return ok;
    }

    async function sendDoc() {
      if (!pendingDoc || discussing) return false;
      const d = pendingDoc;
      sendingDoc = true;
      let ok;
      try {
        ok = await turn(SUMMARY_PROMPT(d.name, d.text), `Summarise: ${d.name}`);
      } finally {
        sendingDoc = false;
      }
      if (ok) {
        pendingDoc = null;
        levelDeferred = false;
      } else {
        await resumeDoc(false); // a level chosen while it was sent is kept; the line says how to send it
      }
      return ok;
    }

    /** Asks again the question a closed main window left open (#253). Chat history is not touched. */
    function restore(c) {
      const kinds = ["todo_title", "todo_when", "todo_confirm", "todo_duplicate"];
      if (!c || typeof c !== "object" || !kinds.includes(c.kind) || typeof c.title !== "string") return;
      const due = Number.isInteger(c.due) ? c.due : null;
      lastRequest = { path: "todo", state: "waiting", typed: typeof c.typed === "string" && c.typed ? c.typed : null };
      if (c.kind === "todo_duplicate") {
        flow = { kind: "todo_duplicate", title: c.title, due, dated: true };
        reply("You already have this.");
        return;
      }
      askTodo({ title: c.title, due, dated: c.dated === true });
    }
    restore(opts.savedCard);
    settled = true;

    return {
      ask: () => ask(),
      briefing,
      sendDoc,
      /** A file dropped on the canvas. Extraction happens on this machine; then a summary is asked for. */
      async drop(paths) {
        if (busy) { refuse(WAIT_DROP); return false; }
        if (!paths || !paths.length) { say(NO_PATHS, true); return false; }
        if (paths.length > 1) { say(ONE_AT_A_TIME, true); return false; }
        // A document is a different conversation: it ends the discussion, so the two never share messages.
        if (discussing) { discussing = null; messages = []; draw(); }
        pendingDoc = null; // a new drop replaces a document still waiting for a level
        levelDeferred = false;
        const name = String(paths[0]).split(/[\\/]/).filter(Boolean).pop() || "the file";
        // Reading can take a while for a PDF, so the window says so at once. Busy until the text is read.
        busy = true;
        reading = true;
        say(`Reading ${name}…`);
        let r;
        try {
          r = await api.attach(paths[0]);
        } catch (e) {
          r = { ok: false, message: String(e) };
        }
        busy = false;
        reading = false;
        if (!r || !r.ok) {
          say((r && r.message) || NO_PATHS, true);
          settleNote();
          return false;
        }
        // Discuss was pressed while the document was being read: the discussion won, so the document is not kept
        // to go out at the next classification change.
        if (discussing) {
          say(`Not summarising ${r.name}: you started a discussion. Drop it again after you stop discussing.`, false);
          settleNote();
          return false;
        }
        pendingDoc = { name: r.name, text: r.text };
        say("");
        const ok = await sendDoc();
        if (!ok && pendingDoc && !classification()) say(`Ready to summarise ${r.name}. Choose a classification and I will send it.`, false);
        settleNote();
        return ok;
      },
      startDiscussion,
      stopDiscussion,
      /** The classification changed. A waiting document goes now. While a read or a reply runs, nothing changes on screen. */
      async classificationChanged() {
        if (busy) {
          if (sendingDoc) { levelDeferred = true; return false; } // on its way: nothing is said, but a failed send must not lose the choice
          // The officer's choice is kept, never lowered.
          if (pendingDoc) {
            levelDeferred = true;
            refuse(WAIT_LEVEL);
          }
          return false;
        }
        levelDeferred = false;
        say("");
        if (pendingDoc && classification()) return sendDoc();
        return false;
      },
      state: () => ({ flow: flow && flow.kind, lastRequest: lastRequest && { ...lastRequest }, messages, turns: turns.map((t) => ({ ...t })), pendingDoc: !!pendingDoc, busy, discussing: discussing && discussing.id }),
    };
  }

  /** The briefing as plain lines. An empty day is exactly "Nothing due today". */
  function briefingText(b) {
    const lines = (v) => (Array.isArray(v) ? v.filter((l) => l && typeof l.title === "string" && typeof l.reason === "string") : []);
    const due = lines(b.dueToday);
    const late = lines(b.overdue);
    if (!due.length && !late.length) return "Nothing due today";
    const part = (heading, v) => (v.length ? [heading, ...v.map((l) => `• ${l.title}: ${l.reason}`)] : []);
    return [...part("Due today", due), ...part("Overdue", late)].join("\n");
  }

  /** The page's calls into Rust. */
  function tauriApi(invoke, Channel) {
    return {
      expand: () => invoke("expand_canvas"),
      todoAdd: ({ title, dueAt, classification, allowDuplicate }) => invoke("todo_add", { title, dueAt, classification, allowDuplicate }),
      scheduleAdd: ({ title, classification, weekday, minute }) => invoke("schedule_add", { title, classification, weekday, minute }),
      async send(classification, messages, onChunk) {
        const ch = new Channel();
        ch.onmessage = (m) => m && typeof m.text === "string" && onChunk(m.text);
        try {
          const r = await invoke("chat_send", { classification, messages, onEvent: ch });
          // A suggested to-do, if the reply made a new one: { id, title }, else null.
          const p = r && r.proposed;
          return { ok: true, proposed: p && typeof p === "object" ? p : null };
        } catch (e) {
          return { ok: false, error: e && typeof e === "object" ? e : { message: String(e) } };
        }
      },
      /** A turn of a discussion about a feed card (#181): the card's id and the talk so far, nothing else. */
      async discuss(item, messages, onChunk) {
        const ch = new Channel();
        ch.onmessage = (m) => m && typeof m.text === "string" && onChunk(m.text);
        try {
          await invoke("chat_discuss", { item, messages, onEvent: ch });
          return { ok: true, proposed: null };
        } catch (e) {
          return { ok: false, error: e && typeof e === "object" ? e : { message: String(e) } };
        }
      },
      async tasks() {
        return invoke("task_catalog");
      },
      async replay(task, inputs, officer) {
        try {
          const r = await invoke("replay_start", { taskId: task.id, version: task.version, inputs, officer, pid: null });
          return { ok: true, outcome: r && r.outcome };
        } catch (e) {
          // `replay_start` fails with { message, started }. A plain string is Tauri refusing the call itself.
          if (e && typeof e === "object") return { ok: false, started: e.started === true, message: e.message };
          return { ok: false, started: false, message: typeof e === "string" ? e : "The task could not be started." };
        }
      },
      async record(bundle) {
        try {
          await invoke("record_start", { appBundle: bundle });
          return { ok: true };
        } catch (e) {
          return { ok: false, message: typeof e === "string" ? e : "Recording could not start." };
        }
      },
      async attach(path) {
        try {
          const r = await invoke("chat_attach", { path });
          return { ok: true, name: r.name, text: r.text };
        } catch (e) {
          return { ok: false, message: String(e) };
        }
      },
    };
  }

  /**
   * What the main window (the prototype build, decision 0018) adds to `createChat`: a way to keep the pending
   * card in Rust and the card it left. Only a page with `data-window="main"` asks; the officer canvas page has
   * none, so it returns {} and calls nothing.
   */
  async function bootOpts(doc, invoke) {
    if (!doc.body || !doc.body.dataset || doc.body.dataset.window !== "main") return {};
    const card = { set: (c) => invoke("card_set", { card: c }) };
    const briefing = { take: () => invoke("briefing_take") };
    let savedCard = null;
    try {
      savedCard = await invoke("card_get");
    } catch (e) {
      savedCard = null;
    }
    return { card, savedCard, briefing };
  }

  if (typeof module !== "undefined" && module.exports) module.exports = { createChat, briefingText, tauriApi, applyProfile, loadProfile, bootOpts, SUMMARY_PROMPT };
  else {
    root.addEventListener("DOMContentLoaded", async () => {
      const tauri = root.__TAURI__;
      const invoke = tauri.core.invoke;
      const d = root.document;
      const ui = { input: d.getElementById("ask"), select: d.getElementById("classification"), log: d.getElementById("log"), status: d.getElementById("status"), notice: d.getElementById("notice") };
      loadProfile(d, ui, invoke);
      // A clicked notification opens the canvas at #item=ID (#166); an open canvas hears focus-item instead.
      const scrollTo = (id) => {
        const li = d.querySelector(`#today li[data-focus="true"]`);
        if (li && li.scrollIntoView) li.scrollIntoView({ block: "nearest" });
      };
      const focus = root.CompanionToday.focusFromHash(root.location.hash);
      // The prototype's main window loads main.js (#258); the officer page does not, so it has no sidebar.
      // With one, a clicked notification's item must start in a visible list, and Today, Tasks and Settings are its buttons.
      const sidebar = root.CompanionMain ? root.CompanionMain.createSidebar(d, { onList: focus !== null }) : null;
      // The main window also loads panel.js (#254): Memo's avatar and status, and Today with a progress line.
      // orb.js is loaded by the main window only; without it nothing here changes (#269).
      const orb = root.CompanionOrb ? (state, size, label) => root.CompanionOrb.createOrb(d, root, { state, size, label }) : undefined;
      const panel = root.CompanionPanel ? root.CompanionPanel.createPanel(d, undefined, orb) : null;
      // The Feed's Discuss button (#181) reaches the chat once it exists. Only the prototype's main window has a Feed.
      const hooks = { discuss: null };
      const onDiscuss = (card) => {
        // Chat is shown whether or not the discussion started, so a refusal ("Finish or cancel the question above
        // first.") is where the officer can read it, not in a hidden pane.
        if (hooks.discuss) hooks.discuss(card);
        if (sidebar) sidebar.showChat();
      };
      const today = root.CompanionToday.createToday(d, root.CompanionToday.todayApi(invoke), { root: d.getElementById("today"), focus, scrollTo, onDiscuss, classification: () => ui.select.value, ...(sidebar ? { onView: sidebar.onView } : {}), ...(panel ? { onRows: panel.rows } : {}) });
      if (sidebar) sidebar.attach(today.show);
      const boot = await bootOpts(d, invoke);
      const chat = createChat(d, tauriApi(invoke, tauri.core.Channel), ui, {
        onTodoAdded: () => { if (panel) panel.caught(); today.refresh(); },
        // Scheduled runs (#261) are the prototype main window's, which is the page with a sidebar.
        ...(sidebar ? { schedules: true, onScheduleAdded: () => today.refresh() } : {}),
        ...(panel ? { onState: panel.state } : {}),
        ...(orb ? { orb } : {}),
        ...boot,
      });
      hooks.discuss = (card) => chat.startDiscussion(card);
      const send = d.querySelector("[data-send]");
      if (send) send.addEventListener("click", () => chat.ask());
      ui.input.addEventListener("keydown", (e) => {
        if (e.key === "Enter" && !e.isComposing) chat.ask();
      });
      ui.select.addEventListener("change", () => chat.classificationChanged());
      // The briefing (#260): on load, and when the window comes back to the front, since a hidden main window
      // can outlive midnight. No timer. Rust hands it out once a day, so asking again is harmless.
      if (boot.briefing) {
        chat.briefing();
        d.addEventListener("visibilitychange", () => { if (d.visibilityState === "visible") chat.briefing(); });
        root.addEventListener("focus", () => chat.briefing());
      }
      // A page hears a drop only for its own window: with no target, a drop on any window would reach every page that
      // loads this file. Listening needs a permission (#286): the main window has it, the officer popup does not.
      const label = (d.body && d.body.dataset && d.body.dataset.window) || "canvas";
      const target = { target: { kind: "WebviewWindow", label } };
      const listen = async (name, handler, opts, failed) => {
        try {
          await tauri.event.listen(name, handler, opts);
        } catch (e) {
          if (failed) failed(e);
        }
      };
      listen("focus-item", (e) => {
        if (!Number.isInteger(e.payload) || e.payload <= 0) return;
        if (sidebar) sidebar.showList();
        today.focusItem(e.payload);
      });
      // The drop target: text and an outline while a file is over the window. Only the main page has one.
      const over = d.querySelector("[data-drop]");
      const showDrop = (on) => { if (over) over.hidden = !on; };
      listen("tauri://drag-drop", (e) => {
        showDrop(false);
        if (sidebar) sidebar.showChat(); // so the officer sees what the drop did
        chat.drop(e.payload && e.payload.paths);
      }, target, () => {
        // The main window has no other way to say so. The officer popup stays quiet, as it always has.
        if (!sidebar) return;
        ui.status.textContent = NO_LISTEN;
        ui.status.setAttribute("role", "alert");
      });
      if (over) {
        listen("tauri://drag-enter", (e) => showDrop(!!(e.payload && e.payload.paths && e.payload.paths.length)), target);
        listen("tauri://drag-leave", () => showDrop(false), target);
      }
      // The quick-capture panel (#255) is the prototype's, so only the main page (the one with a sidebar) listens.
      if (sidebar) {
        // Rust announces a to-do written by another window. Idle sends nothing, and reading the list sends nothing.
        listen("items-changed", () => today.refresh());
        // A line the panel could not make a to-do of waits in Rust. It goes in the input, after anything already
        // typed there, and is never sent: the officer reads it first.
        const takeLine = async () => {
          let line = null;
          try {
            line = await invoke("chat_line_take");
          } catch (e) {
            return;
          }
          if (typeof line !== "string" || !line) return;
          sidebar.showChat();
          ui.input.value = ui.input.value ? `${ui.input.value} ${line}` : line;
        };
        // Registered first, then asked, so a line that arrived before this page did is still taken.
        await listen("chat-line", takeLine);
        takeLine();
      }
    });
  }
})(typeof window !== "undefined" ? window : globalThis);
