// One reply, as events (#181). An ordinary turn splits a suggested to-do out of the text. A discussion of a
// public article passes every chunk through as text: it has no suggestion format, so nothing in the reply can
// become a to-do. This file imports the chat adapter and the suggestion splitter only.

import type { ChatAdapter } from "./chat-adapter.ts";
import { splitProposals, type ProposeEvent } from "./propose.ts";
import type { ChatMessage } from "../../model-adapter/src/route.ts";

export type ReplyPart = ProposeEvent;

async function* textOnly(chunks: AsyncIterable<string>): AsyncGenerator<ReplyPart> {
  for await (const text of chunks) yield { text };
}

/**
 * The parts of one reply. Not an async generator: a ceiling or request error is thrown by the call, before
 * any route is reached, and the route is called once.
 */
export function replyParts(chat: ChatAdapter, messages: ChatMessage[], classification: string, signal: AbortSignal, discuss: boolean): AsyncIterable<ReplyPart> {
  const reply = chat.chat(messages, classification, signal, discuss ? "discuss" : undefined);
  return discuss ? textOnly(reply) : splitProposals(reply);
}
