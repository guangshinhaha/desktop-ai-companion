// The prototype's background process (#219): the model adapter and a mock route behind stdin/stdout.
// No port, no environment, no key. It starts when the shell needs it and exits when idle or when stdin ends.
// With a route in the request (#168) the reply comes from the user's own provider, but this process still sends
// nothing: it hands the request body to the shell in a `call` frame, and the shell checks it, adds the URL and
// the key, sends it and relays the reply's lines back. At most one call per turn.
// Imports the adapter's pieces directly, never its index (which pulls in the HTTP handlers).

import { BadRequestError, CeilingError, createModelAdapter, type ChatRequest } from "../../model-adapter/src/adapter.ts";
import { parseBody } from "../../model-adapter/src/chat.ts";
import { gateLabel, knownLevel, withinCeiling } from "../../model-adapter/src/classification.ts";
import { loadConfig } from "../../model-adapter/src/config.ts";
import type { LogEvent } from "../../model-adapter/src/log.ts";
import { ownKeyRoute, type OwnKeyCall, type OwnKeyProvider } from "../../model-adapter/src/own-key.ts";
import { mockRoute } from "../../model-adapter/src/route.ts";
import { directChat } from "./chat-adapter.ts";
import { decodeLine, FramingError, LineSplitter } from "./framing.ts";
import { splitProposals } from "./propose.ts";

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
const adapter = createModelAdapter(config, mockRoute());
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

// ---- input: a reader puts lines in a queue, so a turn can read relay frames while it is still running ----

type Item = { line: Buffer } | { fatal: true } | { end: true; partial: boolean };

class Queue {
  #items: Item[] = [];
  #waiter: ((i: Item) => void) | undefined;
  #last: Item | undefined; // once the stream ends or breaks, every later read gets the same answer
  push(i: Item) {
    if (this.#last) return;
    if (!("line" in i)) this.#last = i;
    if (this.#waiter) { const w = this.#waiter; this.#waiter = undefined; w(i); } else this.#items.push(i);
  }
  next(): Promise<Item> {
    const i = this.#items.shift();
    if (i) return Promise.resolve(i);
    if (this.#last) return Promise.resolve(this.#last);
    return new Promise((r) => { this.#waiter = r; });
  }
}

const queue = new Queue();
const splitter = new LineSplitter();
void (async () => {
  for await (const chunk of process.stdin) {
    let lines: Buffer[];
    try { lines = splitter.push(chunk as Buffer); } catch { queue.push({ fatal: true }); return; }
    for (const line of lines) queue.push({ line });
  }
  queue.push({ end: true, partial: splitter.partial });
})();

/** A relay frame that is out of place. The shell never sends one, so the process ends like it does for a bad line. */
class FrameError extends Error {}
/** The shell closed stdin while a call was open. */
class CallEnded extends Error {}

const PROVIDERS: readonly string[] = ["anthropic", "openai"];

/** Reads the shell's answer to one call: a status, then lines, then `end` or `failed`. */
function relayCall(id: number): OwnKeyCall {
  let used = false;
  const frame = async (): Promise<Record<string, unknown>> => {
    const it = await queue.next();
    if ("fatal" in it) throw new FrameError();
    if ("end" in it) throw new CallEnded();
    let body: unknown;
    try { body = parseBody(decodeLine(it.line)); } catch { throw new FrameError(); }
    if (!isObject(body) || body.id !== id || !isObject(body.call)) throw new FrameError();
    return body.call;
  };
  return (body) => {
    if (used) throw new Error("one call per turn");
    used = true;
    return (async function* () {
      await send({ id, call: { body } });
      const st = await frame();
      if (!Number.isSafeInteger(st.status)) throw new FrameError();
      if (st.status !== 200) throw new Error("provider answered with an error status");
      for (;;) {
        const f = await frame();
        if (typeof f.data === "string") yield f.data;
        else if (f.end === true) return;
        else if (f.failed === true) throw new Error("the relay failed");
        else throw new FrameError();
      }
    })();
  };
}

/** The adapter for one request that names a route. Throws BadRequestError for a route that is not well formed. */
function ownKeyAdapter(route: unknown, id: number) {
  if (!isObject(route) || Object.keys(route).some((k) => k !== "provider" && k !== "model")) throw new BadRequestError("route");
  const { provider, model } = route;
  if (typeof provider !== "string" || !PROVIDERS.includes(provider)) throw new BadRequestError("route provider");
  if (typeof model !== "string" || model.length === 0 || model.length > 200) throw new BadRequestError("route model");
  const cfg = loadConfig({ route: { kind: "own-key" }, accept: ["personal", "synthetic"], models: [model] });
  return createModelAdapter(cfg, ownKeyRoute(provider as OwnKeyProvider, relayCall(id)));
}

let lastTurn = 0; // the id of the latest request this process has started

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
  if ("call" in body) {
    // The shell may still be sending the last lines of a reply this process has already finished with.
    if (body.method === undefined && id <= lastTurn) return;
    return fatal(null);
  }
  lastTurn = Math.max(lastTurn, id);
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
    let ad = adapter;
    let chatVia = chatAdapter;
    if (p.route !== undefined) {
      // The gate comes first, so a request above it is refused before any call frame is written.
      if (!withinCeiling(config.gate, p.classification)) throw new CeilingError(gateLabel(config.gate));
      ad = ownKeyAdapter(p.route, id);
      chatVia = directChat(ad);
      ev.route = ad.routeName;
    }
    const req: ChatRequest = { classification: p.classification, model: p.model, messages: p.messages };
    const valid = ad.validate(req); // the ceiling is checked here, before the route is touched
    if (p.route !== undefined) ev.model = valid.model;
    else {
      if (typeof p.model === "string" && config.models.includes(p.model)) ev.model = p.model;
      else if (p.model === undefined) ev.model = config.models[0]!;
    }
    // Called outside the route's try: a ceiling or request error is thrown by the call itself.
    const reply = chatVia.chat(valid.messages, p.classification as string, new AbortController().signal);
    try {
      for await (const part of splitProposals(reply)) {
        if ("text" in part) {
          ev.replyBytes += Buffer.byteLength(part.text);
          await send({ id, text: part.text });
        } else {
          await send({ id, propose: part.propose });
        }
      }
    } catch (err) {
      if (err instanceof FrameError) return fatal(null);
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

// The idle clock runs only while no turn is running: it is cleared when a line arrives and set again after the turn.
const idle = idleMs(process.argv.slice(2));
let timer: NodeJS.Timeout | undefined;
const arm = () => {
  clearTimeout(timer);
  timer = setTimeout(() => process.exit(0), idle);
};
for (;;) {
  arm();
  const it = await queue.next();
  clearTimeout(timer);
  if ("fatal" in it) await fatal(null);
  if ("end" in it) process.exit(it.partial ? 1 : 0);
  if ("line" in it) await handle(it.line);
}
