// The prototype's own-key route (#168, decision 0009). It builds the request body and reads the reply stream; it
// sends nothing itself. `call` is the relay: the shell checks the body against its allowlist, adds the URL and the
// key, and sends it. This file holds no key, no URL and no header, so the background process never sees them.

import type { ChatMessage, ModelRoute } from "./route.ts";

export type OwnKeyProvider = "anthropic" | "openai";

/** Sends one body through the relay and yields the reply's lines. At most one call per turn. */
export type OwnKeyCall = (body: Record<string, unknown>, signal: AbortSignal) => AsyncIterable<string>;

export const MAX_TOKENS = 4096;

export function anthropicBody(model: string, messages: ChatMessage[]): Record<string, unknown> {
  const system = messages.filter((m) => m.role === "system").map((m) => m.content).join("\n\n");
  const rest = messages.filter((m) => m.role !== "system").map(({ role, content }) => ({ role, content }));
  const body: Record<string, unknown> = { model, max_tokens: MAX_TOKENS };
  if (system) body.system = system;
  body.messages = rest;
  body.stream = true;
  return body;
}

export function openaiBody(model: string, messages: ChatMessage[]): Record<string, unknown> {
  return { model, messages: messages.map(({ role, content }) => ({ role, content })), stream: true };
}

type Parsed = { text?: string; complete?: boolean };

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

/** One line of the reply stream. Throws on an error event. Anything it does not know is skipped. */
function parseLine(provider: OwnKeyProvider, line: string): Parsed {
  const m = /^data:\s?(.*)$/.exec(line);
  if (!m) return {}; // "event:" lines, comments and blanks
  const data = m[1]!.trim();
  if (provider === "openai" && data === "[DONE]") return { complete: true };
  let j: unknown;
  try { j = JSON.parse(data); } catch { throw new Error("reply line is not JSON"); }
  if (!isObject(j)) return {};
  if (provider === "anthropic") {
    if (j.type === "error") throw new Error("provider sent an error event");
    if (j.type === "message_stop") return { complete: true };
    if (j.type === "content_block_delta" && isObject(j.delta) && j.delta.type === "text_delta" && typeof j.delta.text === "string") return { text: j.delta.text };
    return {};
  }
  if (j.error !== undefined) throw new Error("provider sent an error event");
  const choice = Array.isArray(j.choices) && isObject(j.choices[0]) ? j.choices[0] : undefined;
  if (!choice) return {};
  const out: Parsed = {};
  if (isObject(choice.delta) && typeof choice.delta.content === "string" && choice.delta.content !== "") out.text = choice.delta.content;
  if (choice.finish_reason !== undefined && choice.finish_reason !== null) out.complete = true;
  return out;
}

export function ownKeyRoute(provider: OwnKeyProvider, call: OwnKeyCall): ModelRoute {
  return {
    name: "own-key",
    async *stream(req) {
      const body = provider === "anthropic" ? anthropicBody(req.model, req.messages) : openaiBody(req.model, req.messages);
      let complete = false;
      for await (const line of call(body, req.signal)) {
        const p = parseLine(provider, line);
        if (p.text !== undefined) yield p.text;
        if (p.complete) { complete = true; break; }
      }
      if (!complete) throw new Error("reply ended before it was complete");
    },
  };
}
