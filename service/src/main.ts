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

const idle = idleMs(process.argv.slice(2));
let timer: NodeJS.Timeout | undefined;
const arm = () => {
  clearTimeout(timer);
  timer = setTimeout(() => process.exit(0), idle);
};
arm();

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
  for (const line of lines) await handle(line);
  arm();
}
process.exit(splitter.partial ? 1 : 0);
