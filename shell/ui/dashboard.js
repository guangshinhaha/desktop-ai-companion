// A saved dashboard view, drawn (#184, TD 2D). The shell has already read the view's description through its own
// check and run each widget over local data, so this file is given plain rows and counts, never a description to
// act on and never markup. Every word on the page is a text node: a title that holds `<b>` is shown as those
// characters. No model is asked here and nothing here fetches, so a saved view draws the same offline.
(function (root) {
  "use strict";

  const SOURCE = { items: "Items", runs: "Runs" };
  const FIELDS = new Set(["state", "kind", "owner", "work", "status", "overdue"]);
  const GROUP = { state: "state", kind: "kind", owner: "who", work: "work status", rule: "rule", status: "status" };

  /** The widget in plain words, from the fixed words the shell sent. Unknown words are left out. */
  function describe(w) {
    const bits = [SOURCE[w.from] || "Items"];
    for (const [k, v] of Object.entries((w && w.where) || {})) {
      if (k === "overdue") bits.push("overdue");
      else if (FIELDS.has(k)) bits.push(String(v).replace(/_/g, " "));
    }
    if (w.group_by && GROUP[w.group_by]) bits.push(`by ${GROUP[w.group_by]}`);
    return bits.join(" · ");
  }

  const words = (s) => String(s === null || s === undefined ? "" : s).replace(/_/g, " ");

  /** The page's node for one widget's data. `format` turns a time in seconds into words. */
  function widget(doc, w, format) {
    const el = (tag, text, attrs) => {
      const e = doc.createElement(tag);
      if (text) e.textContent = text;
      for (const [k, v] of Object.entries(attrs || {})) e.setAttribute(k, v);
      return e;
    };
    const box = el("section", "", { "data-widget": String(w.kind) });
    box.setAttribute("aria-label", describe(w));
    const kids = [el("p", describe(w), { class: "facts" })];
    if (w.kind === "count") {
      kids.push(el("p", String(Number.isFinite(w.n) ? w.n : 0), { class: "count" }));
    } else {
      const rows = Array.isArray(w.rows) ? w.rows : [];
      if (!rows.length) kids.push(el("p", "Nothing here.", { class: "empty" }));
      else {
        const list = el("ul");
        list.replaceChildren(
          ...rows.map((r) => {
            const li = el("li");
            if (w.kind === "table") {
              li.replaceChildren(el("p", words(r.label), { class: "title" }), el("p", String(r.n), { class: "facts" }));
              return li;
            }
            const facts = [words(r.state)];
            if (typeof r.at === "number" && typeof format === "function") facts.push(format(r.at));
            const inner = el("div", "", { class: "words" });
            inner.replaceChildren(el("p", String(r.title), { class: "title" }), el("p", facts.join(" · "), { class: "facts" }));
            li.replaceChildren(inner);
            return li;
          }),
        );
        kids.push(list);
      }
    }
    box.replaceChildren(...kids);
    return box;
  }

  /** The whole view: its title, then each widget. */
  function view(doc, data, format) {
    const box = doc.createElement("div");
    box.setAttribute("data-role", "view");
    const title = doc.createElement("p");
    title.textContent = String((data && data.title) || "");
    title.setAttribute("class", "title");
    box.replaceChildren(title, ...((data && Array.isArray(data.widgets) ? data.widgets : []).map((w) => widget(doc, w, format))));
    return box;
  }

  const out = { view, widget, describe };
  if (typeof module !== "undefined" && module.exports) module.exports = out;
  else root.CompanionDashboard = out;
})(typeof window !== "undefined" ? window : globalThis);
