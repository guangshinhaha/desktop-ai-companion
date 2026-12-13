// Made-up meeting notes for the tests. Every name and address is invented (example.com and friends).
export const CONN = "c0123456789abcdef0123456789abcdef";
export const SINCE = 1_000; // seconds; a note before 1,000,000 ms is outside the window

/** One note as the shell hands it over: id, title, time, who was in it, and the note text. */
export function note({ id = "n1", title = "Planning", at = 2_000_000, attendees = [{ name: "Priya Nair", email: "priya@example.com" }], text = "Priya will send the budget by Friday. Ana to book the room." } = {}) {
  return { id, title, at, attendees, text };
}

/** What `runNotesSync` is given besides the note source: the shell's answers and the gate, as fakes. */
export function fakeIo({ notes = [], model = () => '{"items":[]}', refuse, endRefused, listFail, getFail = {} } = {}) {
  const asks = [];
  const prompts = [];
  let slots = 0;
  const io = {
    async ask(line) {
      asks.push(line);
      if (line.notes === "list") {
        if (listFail) return { ok: false, error: listFail };
        return { ok: true, notes: notes.filter((n) => n.at >= line.after_ms).map((n) => ({ id: n.id, at: n.at })) };
      }
      if (line.notes === "get") {
        if (getFail[line.id]) return { ok: false, error: getFail[line.id] };
        const n = notes.find((x) => x.id === line.id);
        return n ? { ok: true, note: n } : { ok: false, error: "not_found" };
      }
      return { ok: false, error: "refused" };
    },
    async slot(fn) {
      slots++;
      if (refuse) return { refused: refuse, resumes_at: refuse === "capped" ? 99 : null };
      const value = await fn(new AbortController().signal);
      return endRefused ? { refused: "stopped" } : { kept: true, value };
    },
    async complete(text) {
      prompts.push(text);
      return model(text);
    },
  };
  return { io, asks, prompts, slotCount: () => slots };
}

export const params = (over = {}) => ({
  connection: CONN, since: SINCE, after: SINCE, user_domains: [], confirmed: true, only_digests: null, known: {}, limit: 25, ...over,
});

export const reply = (items) => JSON.stringify({ items });
