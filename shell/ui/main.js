// The prototype main window's sidebar (#258, decision 0018): Chat, Today, Feed, Tasks and Settings. Only main.html
// loads this file; the officer page does not, so it never builds a sidebar. The sidebar owns two values: whether the
// list section is showing or chat, and which view `today.js` last reported. Nothing is stored and nothing is timed.
(function (root) {
  "use strict";

  const LIST_VIEWS = ["today", "feed", "tasks", "settings"];

  /**
   * `opts.onList`: start with the list showing (a clicked notification names an item). Returns `onView`, which
   * `createToday` calls whenever its view changes, `attach` for the list's `show`, and the three ways a page moves.
   */
  function createSidebar(doc, opts = {}) {
    const buttons = [...doc.querySelectorAll("nav button")];
    const chatPane = doc.querySelector('[data-pane="chat"]');
    const list = doc.getElementById("today");
    const log = doc.getElementById("log");
    const input = doc.getElementById("ask");
    let onList = !!opts.onList;
    let view = "today"; // as today.js last reported it
    let show = null; // today.js's show(name), once the list exists

    function paint() {
      const current = onList ? view : "chat";
      for (const b of buttons) b.setAttribute("aria-pressed", String(b.dataset.view === current));
      chatPane.hidden = onList;
      list.hidden = !onList;
    }

    // A pane that is hidden never fires `animationend`, and showing it again restarts every keyframe in it. So the
    // chat's one-off markers are cleared on the way out and on the way in, and a happy Memo goes back to idle.
    function settle() {
      for (const name of ["data-enter", "data-new"]) for (const n of doc.querySelectorAll(`[${name}]`)) n.removeAttribute(name);
      for (const n of doc.querySelectorAll('[data-mood="happy"]')) n.setAttribute("data-mood", "idle");
    }

    function showList() {
      settle();
      onList = true;
      paint();
    }

    function showChat() {
      settle();
      onList = false;
      paint();
      // A hidden log cannot scroll, and hiding the pane drops the focus.
      log.scrollTop = log.scrollHeight;
      input.focus();
    }

    function onView(name) {
      if (!LIST_VIEWS.includes(name)) return;
      view = name;
      paint();
    }

    for (const b of buttons) {
      b.addEventListener("click", () => {
        const name = b.dataset.view;
        if (name === "chat") return showChat();
        view = name;
        showList();
        if (show) show(name);
      });
    }
    paint();

    return { onView, attach: (f) => { show = f; }, showList, showChat };
  }

  const out = { createSidebar };
  if (typeof module !== "undefined" && module.exports) module.exports = out;
  else root.CompanionMain = out;
})(typeof window !== "undefined" ? window : globalThis);
