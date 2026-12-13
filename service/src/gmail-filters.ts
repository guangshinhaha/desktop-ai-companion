// The filters that run before any model call on mail (decision 0017 section 2, #174). Pure code: no I/O, no
// logging. Address, marking and bulk, on every in-window message of a thread. One failure drops the whole
// thread, and over-dropping is the safe error. Imports nothing.

export type Part = { mimeType?: string; filename?: string; headers?: Header[]; body?: { size?: number; data?: string; attachmentId?: string }; parts?: Part[] };
export type Header = { name?: unknown; value?: unknown };
export type GmailMessage = { id?: unknown; threadId?: unknown; internalDate?: unknown; labelIds?: unknown; payload?: Part };

/** One message as the filters and the renderer read it. */
export type Msg = {
  id: string;
  /** Milliseconds since the epoch, Gmail's `internalDate`. */
  at: number;
  labels: string[];
  headers: Map<string, string[]>;
  /** Text parts, attachments left out. */
  texts: { html: boolean; text: string }[];
  /** A text part this code cannot read for sure: a charset it does not decode, or NUL once decoded. The thread is dropped. */
  unreadable: boolean;
};

export type Dropped = "address" | "marking" | "bulk";

const MAX_TEXT = 200_000;

/** The charset a text part names, lower-cased, or "" when it names none (then UTF-8 is read). */
function charsetOf(part: Part): string {
  for (const h of part.headers ?? []) {
    if (typeof h?.name !== "string" || h.name.toLowerCase() !== "content-type" || typeof h.value !== "string") continue;
    const m = /charset\s*=\s*"?([^";\s]+)/i.exec(h.value);
    if (m) return m[1]!.toLowerCase();
  }
  return "";
}

/** Decodes a part, or null when it cannot be read for sure. Only charsets read correctly here are accepted: every
 *  other one (UTF-16 would hide `boss@mof.gov.sg` behind NUL bytes) and a NUL in the result drop the thread. */
function b64url(data: string, charset: string): string | null {
  let enc: "utf8" | "latin1";
  if (charset === "" || charset === "utf-8" || charset === "utf8" || charset === "us-ascii" || charset === "ascii") enc = "utf8";
  else if (charset === "iso-8859-1" || charset === "latin1" || charset === "windows-1252") enc = "latin1";
  else return null;
  try {
    const text = Buffer.from(data.replace(/-/g, "+").replace(/_/g, "/"), "base64").toString(enc);
    return text.includes("\u0000") ? null : text;
  } catch {
    return null;
  }
}

function collect(part: Part | undefined, out: Msg["texts"], bad: { v: boolean }, depth = 0): void {
  if (!part || typeof part !== "object" || depth > 12) return;
  // An attachment is never read: not its data, and not its name.
  const attached = (typeof part.filename === "string" && part.filename !== "") || (part.body && typeof part.body === "object" && part.body.attachmentId !== undefined);
  if (!attached) {
    const mt = typeof part.mimeType === "string" ? part.mimeType.toLowerCase() : "";
    const data = part.body && typeof part.body.data === "string" ? part.body.data : undefined;
    if (data !== undefined && (mt === "text/plain" || mt === "text/html")) {
      const text = b64url(data, charsetOf(part));
      if (text === null) bad.v = true;
      else out.push({ html: mt === "text/html", text: text.slice(0, MAX_TEXT) });
    }
  }
  // Nothing inside an attachment or a forwarded message is read: its inner headers are never checked.
  const inner = typeof part.mimeType === "string" && part.mimeType.toLowerCase().startsWith("message/");
  if (!attached && !inner && Array.isArray(part.parts)) for (const p of part.parts) collect(p, out, bad, depth + 1);
}

/** Reads a Gmail message resource. Null when it has no usable id or time. */
export function readMessage(m: unknown): Msg | null {
  if (typeof m !== "object" || m === null) return null;
  const g = m as GmailMessage;
  const at = typeof g.internalDate === "string" ? Number(g.internalDate) : typeof g.internalDate === "number" ? g.internalDate : NaN;
  if (typeof g.id !== "string" || !Number.isFinite(at) || at < 0) return null;
  const headers = new Map<string, string[]>();
  for (const h of g.payload?.headers ?? []) {
    if (typeof h?.name !== "string" || typeof h?.value !== "string") continue;
    const k = h.name.toLowerCase();
    headers.set(k, [...(headers.get(k) ?? []), h.value]);
  }
  const texts: Msg["texts"] = [];
  const bad = { v: false };
  collect(g.payload, texts, bad);
  const labels = Array.isArray(g.labelIds) ? g.labelIds.filter((x): x is string => typeof x === "string") : [];
  return { id: g.id, at, labels, headers, texts, unreadable: bad.v };
}

export const header = (m: Msg, name: string): string | undefined => m.headers.get(name.toLowerCase())?.[0];

/** HTML to plain text: script and style go, block ends become line breaks, tags go (to `glue`: a space for the
 *  reader, nothing for the filters, so a tag inside a word does not split it), entities are read. */
export function htmlToText(html: string, glue = " "): string {
  const s = html
    .replace(/<(script|style)\b[\s\S]*?<\/\1\s*>/gi, " ")
    .replace(/<br\s*\/?>|<\/(p|div|li|tr|h[1-6])\s*>/gi, "\n")
    .replace(/<[^>]*>/g, glue);
  return decodeEntities(s);
}

function decodeEntities(s: string): string {
  return s
    .replace(/&#x([0-9a-f]{1,6});/gi, (_, h: string) => safeChar(parseInt(h, 16)))
    .replace(/&#(\d{1,7});/g, (_, d: string) => safeChar(Number(d)))
    .replace(/&(amp|lt|gt|quot|apos|nbsp|commat|period);/gi, (_, n: string) => ({ amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", nbsp: " ", commat: "@", period: "." } as Record<string, string>)[n.toLowerCase()]!);
}

function safeChar(n: number): string {
  try {
    return n > 0 && n <= 0x10ffff ? String.fromCodePoint(n) : " ";
  } catch {
    return " ";
  }
}

/** The text a person would read, from the text parts: the plain part if there is one, else the HTML one. */
export function bodyText(m: Msg): string {
  const plain = m.texts.filter((t) => !t.html).map((t) => t.text);
  if (plain.some((t) => t.trim() !== "")) return plain.join("\n");
  return m.texts.map((t) => htmlToText(t.text)).join("\n");
}

// ---------------------------------------------------------------- address

// Any `@` and the domain after it: whatever sits before it (a quoted local part, odd characters) does not matter.
const ADDRESS = /@[\p{L}\p{N}.\-_]+/gu;

/** Invisible format characters (zero-width, soft hyphen) go, and full-width forms fold, so neither hides a word. */
const fold = (s: string): string => s.normalize("NFKC").replace(/\p{Cf}/gu, "");
const ADDRESS_HEADERS = ["from", "sender", "reply-to", "to", "cc", "bcc"];

/** Every address-shaped string in `s`, domain only, lower-cased, trailing dots dropped. */
export function domainsIn(s: string): string[] {
  const out: string[] = [];
  for (const a of s.matchAll(ADDRESS)) {
    const at = a[0].lastIndexOf("@");
    out.push(a[0].slice(at + 1).toLowerCase().replace(/\.+$/, ""));
  }
  return out;
}

/** The fixed gov.sg and edu.sg, or a domain on the user's list (exact or subdomain). Anything that is not
 *  plain ASCII letters, digits, `-` and `.` is blocked, so no look-alike or IDN form gets through. */
export function blockedDomain(domain: string, user: string[]): boolean {
  if (domain === "" || !/^[a-z0-9.-]+$/.test(domain) || domain.split(".").some((l) => l === "")) return true;
  const within = (suffix: string) => domain === suffix || domain.endsWith("." + suffix);
  if (within("gov.sg") || within("edu.sg")) return true;
  return user.some((d) => {
    const x = d.trim().replace(/^@/, "").replace(/\.+$/, "").toLowerCase();
    return x !== "" && within(x);
  });
}

function addressStrings(m: Msg): string[] {
  const out: string[] = [];
  for (const h of ADDRESS_HEADERS) for (const v of m.headers.get(h) ?? []) out.push(v);
  out.push(...(m.headers.get("subject") ?? []));
  for (const t of m.texts) {
    out.push(t.text);
    // An address written with entities (`a&#64;gov.sg`) is read both ways.
    if (t.html) out.push(decodeEntities(t.text), htmlToText(t.text, ""));
  }
  return out.flatMap((x) => [x, fold(x)]);
}

export function addressDrop(m: Msg, user: string[]): boolean {
  return addressStrings(m).some((s) => domainsIn(s).some((d) => blockedDomain(d, user)));
}

// ---------------------------------------------------------------- marking

const MARKINGS: RegExp[] = [
  /\brestricted\b/i,
  /\bofficial[\s\-]*\(?\s*closed\s*\)?/i,
  /\bsensitive\b/i,
  /\bconfidential\b/i,
  /\bsecret\b/i,
];

export function markingDrop(m: Msg): boolean {
  // The subject and the sender's display name reach the model, so both are read.
  const places = [
    ...(m.headers.get("subject") ?? []), ...(m.headers.get("from") ?? []), ...m.texts.map((t) => t.text),
    ...m.texts.filter((t) => t.html).flatMap((t) => [htmlToText(t.text), htmlToText(t.text, "")]),
  ];
  return places.some((s) => MARKINGS.some((r) => r.test(s) || r.test(fold(s))));
}

// ---------------------------------------------------------------- bulk

export function bulkDrop(m: Msg): boolean {
  if (m.headers.has("list-id") || m.headers.has("list-unsubscribe")) return true;
  const prec = (header(m, "precedence") ?? "").trim().toLowerCase();
  if (["bulk", "list", "junk"].includes(prec)) return true;
  const auto = header(m, "auto-submitted");
  if (auto !== undefined && auto.trim().toLowerCase() !== "no") return true;
  return m.labels.some((l) => l.startsWith("CATEGORY_") && l !== "CATEGORY_PERSONAL");
}

/** Runs the three filters over every message. The first that drops, in this order, is named. */
export function dropReason(messages: Msg[], userDomains: string[]): Dropped | null {
  // A part that cannot be read for sure cannot be shown to pass: over-dropping is the safe error.
  if (messages.some((m) => m.unreadable)) return "marking";
  if (messages.some((m) => addressDrop(m, userDomains))) return "address";
  if (messages.some(markingDrop)) return "marking";
  if (messages.some(bulkDrop)) return "bulk";
  return null;
}

// ---------------------------------------------------------------- sender

/** The display name and address of a From header. */
export function sender(m: Msg): { name: string; address: string | null } {
  const raw = header(m, "from") ?? "";
  const angled = /^\s*"?([^"<]*?)"?\s*<([^<>]+)>/.exec(raw);
  const address = angled ? angled[2]!.trim() : (/[^\s<>"',;]+@[^\s<>"',;]+/.exec(raw)?.[0] ?? null);
  return { name: angled ? angled[1]!.trim() : "", address: address && address.length <= 254 ? address : null };
}

// ---------------------------------------------------------------- plain text (meeting notes, #262)

/** A note is often Markdown or loose text: drop the marks that hide an address or a marking (`**`, `~`, backticks, tags,
 *  full-width dots, `%40`), turn `_` into a space (`\\b` does not break at it) and close up spaces around `@` and `.`. */
function tidy(x: string): string {
  let s = fold(decodeEntities(x)).replace(/<[^<>]{0,200}>/g, "").replace(/[*~`]/g, "").replace(/_/g, " ").replace(/[。．｡]/g, ".");
  s = s.replace(/%40/gi, "@").replace(/%2e/gi, ".");
  s = s.replace(/\s*@\s*/g, "@").replace(/@([\p{L}\p{N}.\-]+)\s*\.\s*([\p{L}\p{N}])/gu, "@$1.$2");
  return s.replace(/\b(?:\p{L}\s){3,}\p{L}\b/gu, (m) => m.replace(/\s/g, "")).replace(/official\s*[\/:]\s*closed/gi, "official closed");
}

/** Plain strings that would reach a model (a note's title, text and every attendee): the address and marking
 *  filters of decision 0017 section 2, read the same ways as a mail part, with no bulk test. Address first. */
export function textDrop(strings: string[], userDomains: string[]): "address" | "marking" | null {
  const all = strings.flatMap((x) => [x, fold(x), decodeEntities(x), fold(decodeEntities(x)), tidy(x)]);
  if (all.some((s) => domainsIn(s).some((d) => blockedDomain(d, userDomains)))) return "address";
  if (all.some((s) => MARKINGS.some((r) => r.test(s)))) return "marking";
  return null;
}
