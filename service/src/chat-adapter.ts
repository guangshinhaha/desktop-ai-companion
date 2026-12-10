// The chat adapter (TD 2H, #170). Chat and drafting go through `chat(messages, classification, signal)`, so
// Desk can replace the engine later. The engine is decision 0011's pick: a direct call to the model adapter,
// which checks the classification ceiling before any route. The mock is the same adapter over the mock route.
// Chat has no tools. This file imports types only and reaches no file, process, shell or network.

import type { ModelAdapter } from "../../model-adapter/src/adapter.ts";
import type { ChatMessage } from "../../model-adapter/src/route.ts";

export type ChatAdapter = {
  readonly name: string;
  /** Throws on the call itself (before any route call) when the classification is above the ceiling. */
  chat(messages: ChatMessage[], classification: string, signal: AbortSignal): AsyncIterable<string>;
};

/** The one system message. The chat has no tools; it may suggest one to-do, which the officer must accept. */
export const SYSTEM: ChatMessage = {
  role: "system",
  content:
    "You are a desktop assistant for a public officer. You have no tools: you cannot run tasks, open files, send mail or use a shell. " +
    "You may suggest one to-do by ending your reply with a line holding only " +
    '{"propose":{"title":"..."}} ' +
    "with a short title. The officer decides whether to keep it.",
};

/** Not an async generator: a ceiling or request error is thrown by the call, not by the first read. */
export function directChat(adapter: ModelAdapter): ChatAdapter {
  return {
    name: "direct",
    chat(messages, classification, signal) {
      return adapter.chat({ classification, messages: [SYSTEM, ...messages] }, signal);
    },
  };
}
