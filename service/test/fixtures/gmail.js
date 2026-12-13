// Made-up Gmail data for the tests. Every name and address is invented (example.com and friends).
export const CONN = "c0123456789abcdef0123456789abcdef";
export const SELF = "me@example.com";
export const SINCE = 1_000; // seconds; messages before 1,000,000 ms are outside the window

const b64 = (s) => Buffer.from(s, "utf8").toString("base64url");

/** One Gmail message resource. */
export function msg({ id, at = 2_000_000, from = "Ana Tan <ana@example.com>", to = "me@example.com", cc, bcc, subject = "Budget", text, html, labels = ["INBOX", "CATEGORY_PERSONAL"], headers = [], attachment, thread = "t1" }) {
  const hs = [["From", from], ["To", to], ["Subject", subject], ["Date", "Mon, 7 Dec 2026 10:00:00 +0800"], ...headers];
  if (cc) hs.push(["Cc", cc]);
  if (bcc) hs.push(["Bcc", bcc]);
  const parts = [];
  if (text !== undefined) parts.push({ mimeType: "text/plain", body: { size: text.length, data: b64(text) } });
  if (html !== undefined) parts.push({ mimeType: "text/html", body: { size: html.length, data: b64(html) } });
  if (attachment) parts.push({ mimeType: "application/pdf", filename: "report.pdf", body: { attachmentId: "ATT1", size: 10, data: b64(attachment) } });
  return { id, threadId: thread, internalDate: String(at), labelIds: labels, payload: { mimeType: "multipart/alternative", headers: hs.map(([name, value]) => ({ name, value })), parts } };
}

/** A fake of the two things the sync talks to: the relay (Google and hashes) and the gate. */
export function fakeIo({ threads = {}, model = () => '{"owed_by":"none","what":"x","due":null,"quote":"x"}', hashOf = (a) => Buffer.from(a.toLowerCase()).toString("hex"), refuse, endRefused, relayFail } = {}) {
  const asks = [];
  const prompts = [];
  let slots = 0;
  const io = {
    async ask(line) {
      asks.push(line);
      if (relayFail && line.path) return { ok: false, error: relayFail };
      if (line.hash) return { ok: true, hashes: line.hash.map((a) => hashOf(a)) };
      if (line.host !== "gmail.googleapis.com" || line.method !== "GET") return { ok: false, error: "refused" };
      if (line.path === "gmail/v1/users/me/threads") return { ok: true, status: 200, body: JSON.stringify({ threads: Object.keys(threads).map((id) => ({ id })) }) };
      const m = /^gmail\/v1\/users\/me\/threads\/([A-Za-z0-9_-]+)$/.exec(line.path);
      if (m && threads[m[1]]) return { ok: true, status: 200, body: JSON.stringify({ id: m[1], messages: threads[m[1]] }) };
      return { ok: true, status: 404, body: "{}" };
    },
    async slot(fn) {
      slots++;
      if (refuse && slots >= refuse.at) return { refused: refuse.kind, resumes_at: refuse.resumes_at ?? null };
      const value = await fn(new AbortController().signal);
      if (endRefused) return { refused: "stopped" };
      return { kept: true, value };
    },
    async complete(text) {
      prompts.push(text);
      return model(text, prompts.length);
    },
  };
  return { io, asks, prompts, slotCount: () => slots };
}

export const params = (over = {}) => ({ connection: CONN, self_hash: Buffer.from(SELF).toString("hex"), since: SINCE, after: SINCE, user_domains: [], confirmed: true, only_digests: null, threads: {}, limit: 25, ...over });
export const reply = (o) => JSON.stringify(o);
