// The prototype's background process (#219): the model adapter and a mock route behind stdin/stdout.
// No port, no environment, no key. It starts when the shell needs it and exits when idle or when stdin ends.
// Imports the adapter's pieces directly, never its index (which pulls in the HTTP handlers).

import { BadRequestError, CeilingError, createModelAdapter, type ChatRequest } from "../../model-adapter/src/adapter.ts";
import { parseBody } from "../../model-adapter/src/chat.ts";
import { knownLevel } from "../../model-adapter/src/classification.ts";
import { loadConfig } from "../../model-adapter/src/config.ts";
import type { LogEvent } from "../../model-adapter/src/log.ts";
import { mockRoute } from "../../model-adapter/src/route.ts";
import { directChat } from "./chat-adapter.ts";
import { decodeLine, FramingError, LineSplitter } from "./framing.ts";
import { replyParts } from "./turn.ts";
import { readParams, runGmailSync, SYSTEM_PROMPT, type Io } from "./gmail.ts";
import { mockDashboardRoute, readParams as readDashboardParams, runDashboard } from "./dashboards.ts";
import { mockIdeasRoute, readParams as readIdeaParams, runIdeas, type Io as IdeasIo } from "./ideas.ts";
import { readParams as readNotesParams, runNotesSync, SYSTEM_PROMPT as NOTES_PROMPT, type Io as NotesIo } from "./notes.ts";

const DEFAULT_IDLE_MS = 300_000;

function idleMs(argv: string[]): number {
  let ms = DEFAULT_IDLE_MS;
  for (const a of argv) {
    const m = /^--idle-ms=(\d{1,9})$/.exec(a);
    if (!m) {
      process.stderr.write("usage: main.ts [--idle-ms=N]\n");
      process.exit(2);
    }
    ms = Number(m[1]);
  }
  return ms;
}

const config = loadConfig({ route: { kind: "mock" }, accept: ["personal", "synthetic"], models: ["mock"] });
const adapter = createModelAdapter(config, mockDashboardRoute(mockIdeasRoute(mockRoute())));
const chatAdapter = directChat(adapter); // chat reaches the route only through this

const logEvent = (e: LogEvent) => process.stderr.write(JSON.stringify(e) + "\n");

/** Write one reply line and wait until it is flushed. */
function send(obj: unknown): Promise<void> {
  return new Promise((resolve) => process.stdout.write(JSON.stringify(obj) + "\n", () => resolve()));
}

type Id = number | null;

async function fatal(id: Id): Promise<never> {
  await send({ id, error: { kind: "bad_request" } });
  process.exit(1);
}

const isObject = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);

async function handle(line: Buffer): Promise<void> {
  const t0 = Date.now();
  let body: unknown;
  try {
    body = parseBody(decodeLine(line));
  } catch (err) {
    if (err instanceof FramingError || err instanceof BadRequestError) return fatal(null);
    throw err;
  }
  if (!isObject(body) || !Number.isSafeInteger(body.id)) return fatal(null);
  const id = body.id as number;
  const ev: LogEvent = { route: adapter.routeName, classification: "unknown", model: "unknown", outcome: "ok", status: 200, messages: 0, requestBytes: line.length, replyBytes: 0, ms: 0 };
  try {
    if (body.method !== "chat") {
      // Recovery has no route here (decision 0009 item 7); an unknown method is the same answer.
      ev.outcome = "bad_request"; ev.status = 404;
      return await send({ id, error: { kind: "not_on_this_route" } });
    }
    const p = isObject(body.params) ? body.params : {};
    if (knownLevel(config.gate, p.classification)) ev.classification = p.classification;
    if (Array.isArray(p.messages)) ev.messages = p.messages.length;
    // Absent is an ordinary turn; `true` is a discussion of a quoted article (#181); anything else is refused.
    if (p.discuss !== undefined && p.discuss !== true) throw new BadRequestError("discuss must be true or absent");
    const discuss = p.discuss === true;
    const req: ChatRequest = { classification: p.classification, model: p.model, messages: p.messages };
    const valid = adapter.validate(req); // the ceiling is checked here, before the route is touched
    if (typeof p.model === "string" && config.models.includes(p.model)) ev.model = p.model;
    else if (p.model === undefined) ev.model = config.models[0]!;
    // Called outside the route's try: a ceiling or request error is thrown by the call itself.
    const parts = replyParts(chatAdapter, valid.messages, p.classification as string, new AbortController().signal, discuss);
    try {
      for await (const part of parts) {
        if ("text" in part) {
          ev.replyBytes += Buffer.byteLength(part.text);
          await send({ id, text: part.text });
        } else {
          await send({ id, propose: part.propose });
        }
      }
    } catch {
      ev.outcome = "route_error"; ev.status = 502;
      return await send({ id, error: { kind: "route_failed" } });
    }
    await send({ id, done: true });
  } catch (err) {
    if (err instanceof CeilingError) {
      ev.outcome = "refused_ceiling"; ev.status = 403;
      await send({ id, error: { kind: "above_ceiling" } });
    } else if (err instanceof BadRequestError) {
      ev.outcome = "bad_request"; ev.status = 400;
      await send({ id, error: { kind: "bad_request" } });
    } else {
      ev.outcome = "route_error"; ev.status = 500;
      await send({ id, error: { kind: "route_failed" } });
    }
  } finally {
    ev.ms = Date.now() - t0;
    try { logEvent(ev); } catch { /* a broken log sink must not fail the request */ }
  }
}

// ---------------------------------------------------------------- gmail_sync: the duplex request
// While a sync runs the shell answers its asks on stdin, so the reader below must keep reading. One request
// runs at a time: a second `method` line while one runs is a framing error.

let running = false;
let seq = 0;
let stopNow: (() => void) | undefined;
let pendingStop = false;
const waiters = new Map<number, (v: Record<string, unknown> | null) => void>();
const ASK_TIMEOUT_MS = 60_000;
let inputEnded = false;

function ask(id: number, payload: Record<string, unknown>): Promise<Record<string, unknown> | null> {
  const k = ++seq;
  // Nobody is left to answer once stdin has ended.
  if (inputEnded) return Promise.resolve(null);
  return new Promise((resolve) => {
    const t = setTimeout(() => { waiters.delete(k); resolve(null); }, ASK_TIMEOUT_MS);
    waiters.set(k, (v) => { clearTimeout(t); resolve(v); });
    void send({ id, ask: { seq: k, ...payload } });
  });
}

async function collect(stream: AsyncIterable<string>): Promise<string> {
  let out = "";
  for await (const part of stream) {
    out += part;
    if (out.length > 64_000) break;
  }
  return out;
}

/** One gated model call for the request `id`: the shell is asked first, and says afterwards whether the reply may be used. */
function slotFor(id: number): Io["slot"] {
  return async (fn) => {
    pendingStop = false;
    const b = await ask(id, { model: "begin" });
    if (!b || b.go !== true) {
      const why = typeof b?.refused === "string" ? b.refused : "stopped";
      return { refused: why, resumes_at: typeof b?.resumes_at === "number" ? b.resumes_at : null };
    }
    const ac = new AbortController();
    stopNow = () => ac.abort();
    if (pendingStop) ac.abort();
    let value: string | null = null;
    try { value = await fn(ac.signal); } catch { value = null; }
    stopNow = undefined;
    const e = await ask(id, { model: "end" });
    // A reply the shell did not keep is dropped here and never read.
    return e?.kept === true ? { kept: true, value } : { refused: "stopped" };
  };
}

/** The one background model call: no tools, the same fixed classification, system text and data kept apart. Mail and ideas both use it. */
function completeNoTools(system: string, text: string, signal: AbortSignal): Promise<string> {
  return collect(adapter.chat({ classification: "personal", messages: [{ role: "system", content: system }, { role: "user", content: text }] }, signal));
}

function gmailIo(id: number, prompt: string = SYSTEM_PROMPT): Io & NotesIo {
  return {
    async ask(line) {
      const a = await ask(id, { line });
      return a && "reply" in a ? a.reply : { ok: false, error: "timeout" };
    },
    slot: slotFor(id),
    complete(text, signal) {
      return completeNoTools(prompt, text, signal);
    },
  };
}

function ideasIo(id: number): IdeasIo {
  return {
    slot: slotFor(id),
    complete: completeNoTools,
  };
}

async function handleGmail(id: number, params: unknown): Promise<void> {
  const t0 = Date.now();
  const ev: LogEvent = { route: adapter.routeName, classification: "personal", model: config.models[0]!, outcome: "ok", status: 200, messages: 0, requestBytes: 0, replyBytes: 0, ms: 0 };
  try {
    const p = readParams(params);
    if (!p) {
      ev.outcome = "bad_request"; ev.status = 400;
      await send({ id, error: { kind: "bad_request" } });
      return;
    }
    const result = await runGmailSync(p, gmailIo(id));
    ev.messages = result.counts.model_calls;
    await send({ id, result });
    await send({ id, done: true });
  } catch {
    ev.outcome = "route_error"; ev.status = 500;
    await send({ id, error: { kind: "route_failed" } });
  } finally {
    ev.ms = Date.now() - t0;
    try { logEvent(ev); } catch { /* a broken log sink must not fail the request */ }
  }
}

async function handleIdeas(id: number, params: unknown): Promise<void> {
  const t0 = Date.now();
  const ev: LogEvent = { route: adapter.routeName, classification: "personal", model: config.models[0]!, outcome: "ok", status: 200, messages: 0, requestBytes: 0, replyBytes: 0, ms: 0 };
  try {
    const p = readIdeaParams(params);
    if (!p) {
      ev.outcome = "bad_request"; ev.status = 400;
      await send({ id, error: { kind: "bad_request" } });
      return;
    }
    const result = await runIdeas(p, ideasIo(id));
    ev.messages = result.counts.model_calls;
    await send({ id, result });
    await send({ id, done: true });
  } catch {
    ev.outcome = "route_error"; ev.status = 500;
    await send({ id, error: { kind: "route_failed" } });
  } finally {
    ev.ms = Date.now() - t0;
    try { logEvent(ev); } catch { /* a broken log sink must not fail the request */ }
  }
}

async function handleDashboard(id: number, params: unknown): Promise<void> {
  const t0 = Date.now();
  const ev: LogEvent = { route: adapter.routeName, classification: "personal", model: config.models[0]!, outcome: "ok", status: 200, messages: 0, requestBytes: 0, replyBytes: 0, ms: 0 };
  try {
    const p = readDashboardParams(params);
    if (!p) {
      ev.outcome = "bad_request"; ev.status = 400;
      await send({ id, error: { kind: "bad_request" } });
      return;
    }
    const result = await runDashboard(p, ideasIo(id));
    ev.messages = result.counts.model_calls;
    await send({ id, result });
    await send({ id, done: true });
  } catch {
    ev.outcome = "route_error"; ev.status = 500;
    await send({ id, error: { kind: "route_failed" } });
  } finally {
    ev.ms = Date.now() - t0;
    try { logEvent(ev); } catch { /* a broken log sink must not fail the request */ }
  }
}

async function handleNotes(id: number, params: unknown): Promise<void> {
  const t0 = Date.now();
  const ev: LogEvent = { route: adapter.routeName, classification: "personal", model: config.models[0]!, outcome: "ok", status: 200, messages: 0, requestBytes: 0, replyBytes: 0, ms: 0 };
  try {
    const p = readNotesParams(params);
    if (!p) {
      ev.outcome = "bad_request"; ev.status = 400;
      await send({ id, error: { kind: "bad_request" } });
      return;
    }
    const result = await runNotesSync(p, gmailIo(id, NOTES_PROMPT));
    ev.messages = result.counts.model_calls;
    await send({ id, result });
    await send({ id, done: true });
  } catch {
    ev.outcome = "route_error"; ev.status = 500;
    await send({ id, error: { kind: "route_failed" } });
  } finally {
    ev.ms = Date.now() - t0;
    try { logEvent(ev); } catch { /* a broken log sink must not fail the request */ }
  }
}

const idle = idleMs(process.argv.slice(2));
let timer: NodeJS.Timeout | undefined;
const arm = () => {
  clearTimeout(timer);
  if (!running) timer = setTimeout(() => process.exit(0), idle);
};
arm();

/** What a line is: an answer or stop for the running request, a gmail_sync request, or anything else. */
function classify(line: Buffer): { kind: "answer"; seq: number; body: Record<string, unknown> } | { kind: "stop" } | { kind: "gmail"; id: number; params: unknown } | { kind: "notes"; id: number; params: unknown } | { kind: "ideas"; id: number; params: unknown } | { kind: "dashboard"; id: number; params: unknown } | { kind: "other" } {
  let body: unknown;
  try { body = parseBody(decodeLine(line)); } catch { return { kind: "other" }; }
  if (!isObject(body)) return { kind: "other" };
  if (body.method === undefined && Number.isSafeInteger(body.answer)) return { kind: "answer", seq: body.answer as number, body };
  if (body.method === undefined && body.id === undefined && body.stop === true && Object.keys(body).length === 1) return { kind: "stop" };
  if (body.method === "gmail_sync" && Number.isSafeInteger(body.id)) return { kind: "gmail", id: body.id as number, params: body.params };
  if (body.method === "ideas" && Number.isSafeInteger(body.id)) return { kind: "ideas", id: body.id as number, params: body.params };
  if (body.method === "dashboard" && Number.isSafeInteger(body.id)) return { kind: "dashboard", id: body.id as number, params: body.params };
  if (body.method === "notes_sync" && Number.isSafeInteger(body.id)) return { kind: "notes", id: body.id as number, params: body.params };
  return { kind: "other" };
}

let inflight: Promise<void> | undefined;
const splitter = new LineSplitter();
for await (const chunk of process.stdin) {
  clearTimeout(timer);
  let lines: Buffer[];
  try {
    lines = splitter.push(chunk as Buffer);
  } catch {
    await fatal(null);
    break;
  }
  for (const line of lines) {
    const c = classify(line);
    if (c.kind === "answer") {
      const w = waiters.get(c.seq);
      if (w) { waiters.delete(c.seq); w(c.body); }
    } else if (c.kind === "stop") {
      pendingStop = true;
      stopNow?.();
    } else if (running) {
      // One request at a time.
      await fatal(null);
    } else if (c.kind === "gmail" || c.kind === "ideas" || c.kind === "dashboard" || c.kind === "notes") {
      running = true;
      const handler = c.kind === "gmail" ? handleGmail : c.kind === "ideas" ? handleIdeas : c.kind === "dashboard" ? handleDashboard : handleNotes;
      inflight = handler(c.id, c.params).finally(() => { running = false; inflight = undefined; arm(); });
    } else {
      await handle(line);
    }
  }
  arm();
}
// Stdin ended: nobody is left to answer. Let a running request finish without them, then go.
inputEnded = true;
for (const [k, w] of waiters) { waiters.delete(k); w(null); }
await inflight;
process.exit(splitter.partial ? 1 : 0);
