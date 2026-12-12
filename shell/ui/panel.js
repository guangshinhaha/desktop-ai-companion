// The assistant's panel in the prototype main window (#254): Memo's avatar and mood, its status (Ready or Working)
// and Today with a progress line. Only main.html loads this file. It draws text nodes only, keeps nothing in the
// browser and sets no timer: the 1.5 s `happy` hold is a CSS animation, and `animationend` returns the mood to idle.
(function (root) {
  "use strict";

  const SHOWN = 5; // rows listed under the progress line

  /** Open items that are overdue or due today, soonest first, with their `data-due` word. Pure. */
  function listed(rows, now) {
    const t = now.getTime() / 1000;
    const end = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1).getTime() / 1000;
    return rows
      .filter((r) => r.state === "open" && r.due_at !== null && r.due_at < end && r.kind !== "unfinished" && r.kind !== "needs_check")
      .sort((a, b) => a.due_at - b.due_at || a.id - b.id)
      .map((r) => ({ id: r.id, title: r.title, due: r.due_at < t ? "overdue" : "today" }));
  }

  /**
   * `state(name)`: "working", "ready" or "error", from the chat. `rows(list, progress)`: the list as `today.js`
   * last read it, and its `{ done, total }`. `caught()`: the assistant just added a to-do; the next list marks
   * the rows it has not shown before.
   */
  function createPanel(doc, now = () => new Date(), makeOrb) {
    const avatar = doc.querySelector("[data-panel] .avatar");
    const status = doc.querySelector("[data-panel-status]");
    const bar = doc.querySelector("[data-panel-progress]");
    const count = doc.querySelector("[data-panel-count]");
    const list = doc.querySelector("[data-panel-list]");
    const send = doc.querySelector("[data-send]");
    const seen = new Set();
    let catching = false;
    let drawn = null; // what is on screen, as a string, so an unchanged list is not redrawn mid-animation

    // A 20 px thinking orb (#269) beside "Working". Setting the status text removes it, so it is put back each time.
    let orb = null;
    if (makeOrb) {
      try {
        orb = makeOrb("working", 20, "Working");
        orb.el.setAttribute("aria-hidden", "true"); // the status text beside it already says "Working"
      } catch (e) {
        orb = null; // the status is words first; no orb is not an error
      }
    }

    const mood = (m) => avatar.setAttribute("data-mood", m);
    avatar.addEventListener("animationend", () => {
      if (avatar.getAttribute("data-mood") === "happy") mood("idle");
    });

    function state(name) {
      const working = name === "working";
      status.textContent = working ? "Working" : "Ready";
      status.setAttribute("data-state", working ? "working" : "ready");
      if (orb) {
        try {
          if (working) {
            status.append(orb.el);
            orb.start();
          } else orb.stop();
        } catch (e) {
          // a failed picture never changes the status
        }
      }
      if (send) {
        if (working) send.setAttribute("disabled", "");
        else send.removeAttribute("disabled");
      }
      if (working) mood("think");
      else if (name === "error") mood("error");
      else if (avatar.getAttribute("data-mood") !== "happy") mood("idle");
    }

    function caught() {
      catching = true;
      mood("happy");
    }

    function rows(all, progress) {
      const items = listed(all, now()).slice(0, SHOWN);
      const fresh = catching ? new Set(items.filter((i) => !seen.has(i.id)).map((i) => i.id)) : new Set();
      if (catching) catching = false;
      const key = JSON.stringify([progress, items]);
      for (const i of items) seen.add(i.id);
      if (key === drawn && !fresh.size) return;
      drawn = key;
      bar.setAttribute("max", String(Math.max(progress.total, 1)));
      bar.setAttribute("value", String(progress.done));
      count.textContent = progress.total ? `${progress.done} of ${progress.total} done` : items.length ? "Nothing else due today" : "Nothing due today";
      list.replaceChildren(...items.map((i) => {
        const li = doc.createElement("li");
        li.setAttribute("data-due", i.due);
        if (fresh.has(i.id)) li.setAttribute("data-new", "");
        const words = doc.createElement("span");
        words.textContent = i.title;
        li.replaceChildren(words);
        return li;
      }));
    }

    return { state, rows, caught };
  }

  const out = { createPanel, listed };
  if (typeof module !== "undefined" && module.exports) module.exports = out;
  else root.CompanionPanel = out;
})(typeof window !== "undefined" ? window : globalThis);
