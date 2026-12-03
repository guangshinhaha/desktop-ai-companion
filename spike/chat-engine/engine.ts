// Spike (#169): Pi behind the TD §2H method `chat(messages, classification) -> stream`.
// Not product code. Nothing outside this folder imports it.

import { Agent, type AgentMessage, type StreamFn } from "@earendil-works/pi-agent-core";
import { createAssistantMessageEventStream, type AssistantMessage, type Message } from "@earendil-works/pi-ai";
import type { ChatMessage, ModelAdapter } from "../../model-adapter/src/index.ts";

export type ChatEngine = {
  name: string;
  chat(messages: ChatMessage[], classification: string, signal: AbortSignal): AsyncIterable<string>;
};

/** The §2H fallback: no engine, call the model adapter. */
export function directEngine(adapter: ModelAdapter): ChatEngine {
  return {
    name: "direct",
    async *chat(messages, classification, signal) {
      yield* adapter.chat({ classification, messages }, signal);
    },
  };
}

const NO_USAGE = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } };

function assistantMessage(text: string, stopReason: AssistantMessage["stopReason"], errorMessage?: string): AssistantMessage {
  return {
    role: "assistant",
    content: [{ type: "text", text }],
    api: "model-adapter",
    provider: "model-adapter",
    model: "model-adapter",
    usage: NO_USAGE,
    stopReason,
    ...(errorMessage === undefined ? {} : { errorMessage }),
    timestamp: Date.now(),
  };
}

function toPi({ role, content }: ChatMessage): Message {
  if (role === "assistant") return assistantMessage(content, "stop");
  return { role, content, timestamp: Date.now() };
}

/** Pi's transcript back to the adapter's messages. Anything that is not plain text is refused. */
function fromPi(message: Message): ChatMessage {
  if (message.role === "toolResult") throw new Error("engine produced a tool result");
  if (typeof message.content === "string") return { role: message.role, content: message.content };
  const text = message.content.map((part) => {
    if (part.type !== "text") throw new Error("engine produced content that is not text");
    return part.text;
  });
  return { role: message.role, content: text.join("") };
}

/** A reply that ends at once, so an aborted run never reaches the model again. */
function abortedStream() {
  const stream = createAssistantMessageEventStream();
  stream.push({ type: "error", reason: "aborted", error: assistantMessage("", "aborted", "aborted") });
  return stream;
}

/**
 * One Pi agent for one reply, with no tools. Any tool request ends the run with an error.
 * Exported so a test can hand it a hostile model.
 */
export function createPiAgent(streamFn: StreamFn, options: { toolExecution?: "parallel" | "sequential" } = {}) {
  let toolAsked = false;
  const agent = new Agent({
    initialState: { tools: [] },
    ...options,
    // Pi calls the model again after a tool request, even once aborted (only with an aborted signal).
    // So the signal is checked here, before the model is reached.
    streamFn: (model, context, opts) => (opts?.signal?.aborted ? abortedStream() : streamFn(model, context, opts)),
  });
  agent.subscribe((event) => {
    if (event.type !== "tool_execution_start") return;
    toolAsked = true;
    agent.abort();
  });

  async function* chat(messages: ChatMessage[], signal: AbortSignal): AsyncGenerator<string> {
    if (signal.aborted) return;
    const chunks: string[] = [];
    let finished = false;
    let wake = () => {};
    const unsubscribe = agent.subscribe((event) => {
      if (event.type !== "message_update" || event.assistantMessageEvent.type !== "text_delta") return;
      chunks.push(event.assistantMessageEvent.delta);
      wake();
    });
    const prompt: AgentMessage[] = messages.map(toPi);
    const run = agent.prompt(prompt).finally(() => {
      finished = true;
      wake();
    });
    run.catch(() => {}); // a consumer that stops early never awaits it
    const stop = () => agent.abort();
    signal.addEventListener("abort", stop, { once: true });
    try {
      for (;;) {
        while (chunks.length > 0) yield chunks.shift()!;
        if (finished) break;
        await new Promise<void>((resolve) => (wake = resolve));
      }
      await run;
      // prompt() resolves after an abort or a failed reply, so both are checked here.
      if (toolAsked) throw new Error("engine asked for a tool");
      if (!signal.aborted && agent.state.errorMessage !== undefined) throw new Error(agent.state.errorMessage);
    } finally {
      signal.removeEventListener("abort", stop);
      unsubscribe();
      agent.abort();
    }
  }

  return { agent, chat };
}

/** Pi as the engine. Its only model is the adapter, so the classification ceiling applies to every call. */
export function piEngine(adapter: ModelAdapter, onAgent: (agent: Agent) => void = () => {}): ChatEngine {
  return {
    name: "pi",
    async *chat(messages, classification, signal) {
      // Refuse before Pi starts, with the adapter's own error types.
      const valid = adapter.validate({ classification, messages });
      let failure: { error: unknown } | undefined;
      const viaAdapter: StreamFn = (_model, context, opts) => {
        const stream = createAssistantMessageEventStream();
        const abort = opts?.signal ?? signal;
        void (async () => {
          let text = "";
          try {
            const reply = adapter.chat({ classification, messages: context.messages.map(fromPi) }, abort);
            stream.push({ type: "start", partial: assistantMessage(text, "stop") });
            stream.push({ type: "text_start", contentIndex: 0, partial: assistantMessage(text, "stop") });
            for await (const delta of reply) {
              text += delta;
              stream.push({ type: "text_delta", contentIndex: 0, delta, partial: assistantMessage(text, "stop") });
            }
            if (abort.aborted) {
              stream.push({ type: "error", reason: "aborted", error: assistantMessage(text, "aborted", "aborted") });
              return;
            }
            stream.push({ type: "text_end", contentIndex: 0, content: text, partial: assistantMessage(text, "stop") });
            stream.push({ type: "done", reason: "stop", message: assistantMessage(text, "stop") });
          } catch (error) {
            failure = { error };
            stream.push({ type: "error", reason: "error", error: assistantMessage(text, "error", "model call failed") });
          }
        })();
        return stream;
      };
      const run = createPiAgent(viaAdapter);
      onAgent(run.agent);
      try {
        yield* run.chat(valid.messages, signal);
      } catch (error) {
        throw failure ? failure.error : error;
      }
      if (failure) throw failure.error;
    },
  };
}
