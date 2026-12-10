// Splits a chat reply into text and at most one suggested to-do (#170, TD 2I). A suggestion is a line that
// holds only {"propose":{"title":"..."}}. The raw line never reaches the screen. Text streams as it arrives:
// characters are held only while the line still looks like the start of a suggestion. Imports nothing.

export type ProposeEvent = { text: string } | { propose: { title: string } };

const MARK = '{"propose"';

function parseProposal(line: string): string | undefined {
  let v: unknown;
  try {
    v = JSON.parse(line.trim());
  } catch {
    return undefined;
  }
  if (typeof v !== "object" || v === null || Array.isArray(v)) return undefined;
  const keys = Object.keys(v);
  if (keys.length !== 1 || keys[0] !== "propose") return undefined;
  const p = (v as { propose: unknown }).propose;
  if (typeof p !== "object" || p === null || Array.isArray(p)) return undefined;
  if (Object.keys(p).length !== 1 || typeof (p as { title?: unknown }).title !== "string") return undefined;
  return (p as { title: string }).title;
}

type Mode = "start" | "match" | "hold" | "text";

export async function* splitProposals(chunks: AsyncIterable<string>): AsyncGenerator<ProposeEvent> {
  let mode: Mode = "start";
  let held = ""; // the start of a line that may be a suggestion
  let head = ""; // the first characters of a text line, to see a code fence
  let fenced = false;
  let sent = false; // one suggestion per reply
  for await (const chunk of chunks) {
    let out = "";
    let found: string | undefined;
    for (const c of chunk) {
      if (mode === "start") {
        head = "";
        if (fenced) mode = "text";
        else if (c === MARK[0]) { held = c; mode = "match"; continue; }
        else mode = "text";
      }
      if (mode === "match") {
        const next = held + c;
        if (MARK.startsWith(next)) {
          held = next;
          if (next.length === MARK.length) mode = "hold";
          continue;
        }
        out += held; // not a suggestion after all: out it goes, now
        head = held.slice(0, 3);
        held = "";
        mode = "text";
      }
      if (mode === "hold") {
        if (c === "\n") {
          const title = parseProposal(held);
          if (title !== undefined && !sent) { sent = true; found = title; }
          held = "";
          mode = "start";
        } else held += c;
        continue;
      }
      // mode === "text"
      out += c;
      if (head.length < 3 && c !== "\n") head += c;
      if (c === "\n") {
        if (head.startsWith("```")) fenced = !fenced;
        mode = "start";
      }
    }
    if (out) yield { text: out };
    if (found !== undefined) yield { propose: { title: found } };
  }
  // The reply ended. A held line is judged as it stands; a half-matched start was only text.
  if (mode === "match" && held) yield { text: held };
  if (mode === "hold") {
    const title = parseProposal(held);
    if (title !== undefined && !sent) yield { propose: { title } };
  }
}
