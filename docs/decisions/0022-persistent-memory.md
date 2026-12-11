# 0022: Persistent memory across chats

Status: proposed, 11 Dec 2026. Spike for #256, part of #252. Not accepted until Shin has read it and agreed the first build slice (the last Done-when item of #256). Refs PRD 7.12 (M-1 to M-4), TD 3.4, 8 and 9.

## Context

Chat history sits in the encrypted store and nothing carries over: the canvas reopens empty, and every model call gets the same fixed system message. Shin wants the assistant to remember what matters about him across chats without him managing it (PRD principles 6 and 7). TD Section 8 says chat adds "no retrieval or memory", and PRD 7.12 covers officer-rollout notes on items and a handover, not this. So building it means amending TD 3.4, 8 and 9 and PRD 7.12 (listed under "Amendments", not made here).

## What other products do

Public sources only. I read search results and vendor pages, not every paper in full; where a source is secondary, it says so. Details change often. Re-check before relying on one.

| Product | What it remembers | Promote, correct, forget | Where it lives | What the user sees |
|---|---|---|---|---|
| **Mem0** ([paper, arXiv 2504.19413](https://arxiv.org/abs/2504.19413), [code](https://github.com/mem0ai/mem0), [Node SDK](https://docs.mem0.ai/open-source/node-quickstart)) | Facts extracted from conversation turns | The paper has an LLM pick ADD, UPDATE, DELETE or NOOP against similar stored memories. I did not check how the current library behaves against the paper | Vector store, with a history of changes (per the paper) | Developer API. No end-user view |
| **Letta / MemGPT** ([MemGPT paper, arXiv 2310.08560](https://arxiv.org/abs/2310.08560), [agent memory](https://www.letta.com/blog/agent-memory), [memory blocks](https://www.letta.com/blog/memory-blocks)) | Core memory: in-context blocks, each with a label, a value and a character limit (the paper's chat case has "human" and "persona" blocks). Recall: the full conversation history, searchable. Archival: knowledge in an external database | The agent updates its own blocks with tools, and stores to archival explicitly | Database the Letta server runs | Developer tooling. The blocks can be read and edited through the API |
| **Zep / Graphiti** ([Zep paper, arXiv 2501.13956](https://arxiv.org/abs/2501.13956), [Graphiti README](https://github.com/getzep/graphiti)) | Entities and relationships as a temporal graph | Graphiti says it tracks "what's true now and what was true before"; the paper describes a newer fact invalidating an older one with a timestamp, not deleting it | Graph database | Developer API |
| **Muse** (Meta, Sept 2026; [Meta announcement](https://about.fb.com/news/2026/09/introducing-muse-personal/), [Tom's Guide](https://www.tomsguide.com/ai/meta-muse-can-keep-files-on-people-who-have-never-used-it-heres-what-i-found)) | The user's conversations and files; reporting says it can also build pages about people in the user's life | Automatic. The user can ask what it remembers, ask it to forget something, or wipe memory | A per-user cloud VM | Memory files such as `MEMORY.md`, and an audit log. Tom's Guide flags profiles of third parties who never used it |
| **ChatGPT** ([Memory help article](https://help.openai.com/en/articles/8590148-memory-in-chatgpt)) | Two kinds: saved memories (asked for explicitly) and "reference chat history" (inferred) | Say "forget" in chat or use Manage memories. Deleting a saved memory does not delete the chat it came from, and the chat-derived part changes as the product sees fit. Deleted memory logs may be kept up to 30 days. A temporary chat does not create memory (the help article says it may still use it) | OpenAI's servers | A Manage memories list, a memory on/off switch |
| **Claude** ([Anthropic announcement](https://www.anthropic.com/news/memory), [support article](https://support.claude.com/en/articles/11817273-use-claudes-chat-search-and-memory)) | Topics saved as the user chats, with a separate memory per project | Edit or delete a topic in Settings; pause (keeps it, stops use) or reset (deletes). In the current version, deleting a chat does not remove memories made from it (the same article says the legacy version differs). Incognito chats are not remembered | Anthropic's servers | A Memory page listing topics the user can read and edit |

### What this tells us

1. The products with good manners let memory happen without approval but give the user a place to look and a way to forget. All three consumer products here (Muse, ChatGPT, Claude) do this. That matches Shin's call (10 Dec).
2. Corrections are handled two ways: overwrite (Letta, Claude's edit) or keep the old fact with a validity window (Zep). Only Zep keeps history by design. For one officer's laptop, history is cheap and answers "when did that change".
3. Deleting the source does not delete the memory, in ChatGPT and Claude. A user can reasonably expect it to. The spike's fact has no source or account field, so it cannot do this yet; the build slice adds both, and the adapter needs `forgetAll` and `dropAccount(account)` (see the swap list).
4. Third-party profiles are the visible harm. Muse's is the one to avoid, and CLAUDE.md's Data rules already forbid it.
5. Nobody here has a classification ceiling. That is our own rule (decision 0003), so we build it ourselves.
6. Letta's split (a small block always in context, the rest fetched by relevance) is the retrieval shape to copy. Zep's validity window is the correction shape.

## Decision (proposed)

### 1. Adapter

```ts
interface MemoryStore {            // every method is async: a remote store is a network call
  observe(c: { slot, value, correction }, classification, turn): Promise<Fact>   // add or count another sighting
  promote(id): Promise<void>
  supersede(oldId, newId): Promise<void>
  search(query, ceiling, limit): Promise<Fact[]>
  forget(slot): Promise<number>
  expire(turn, ttlTurns): Promise<number>
  list(): Promise<Fact[]>
  // the build slice adds: forgetAll(), dropAccount(account)
}
```

The loop that decides what to extract, when to promote and what to recall is one piece of code above the adapter (`Memory` in the spike). A store holds facts and answers queries; it does not decide. The prototype store is a `memories` table in the existing encrypted SQLite store. Search is word match plus recency, with no embeddings, until a slice needs more.

A fact has: slot (what it is about, such as "home"), text, classification, state (`candidate`, `active`, `superseded`, `forgotten`), times seen, created turn, and what superseded it. The build slice adds the source and account it came from.

### 2. Promote rule

After each chat turn the model reads the user's own lines and returns candidate facts. A candidate becomes `active` when the user says it **a second time** (a different turn). An explicit correction ("I have moved to Tampines") is promoted at once, because the user has just confirmed it by stating it. A candidate not seen again within a set number of turns is deleted. The spike counts turns in memory, so a new chat restarts the count; the build slice stores a counter or a date. The spike used 2 sightings and 5 turns; the real numbers are a tuning job for the build slice. A candidate is never fed to the model.

"Confirmed by use" (the issue's second route) is not built in the spike. It needs a signal that a recalled fact helped, and that is not clear. Left open.

### 3. Supersede, not delete

A new fact in the same slot marks the old one `superseded` and points at the new one. The old text stays, so the list can show "Tampines (was Bishan)". Superseded facts never go into a chat.

### 4. Forget really forgets

Forget (from the Memory list, or "forget that" or "forget my address" in chat) blanks the text of **every** version of the slot, history included, and keeps no copy in the memory table. "That" means the fact last stored or, in a later chat, the best match last recalled. The `chat` table still holds the line the fact came from, so forget-all in the build slice must say so, or also offer to delete that chat. The row can stay as a tombstone with no text. We keep no deleted-memory log (ChatGPT keeps one for 30 days; we have no reason to).

### 5. Classification rule

A memory takes the classification of the chat it came from. It goes into a chat only at the same level or lower. An unknown ceiling gets nothing, never a downgrade (decision 0003, point 5). The memory block rides inside the chat request, so the one adapter and its ceiling check still see all of it. It is capped (an entry count and a character count) and labelled as notes about the user, never as a user turn.

### 6. What is never remembered

- Anything not typed by the user in chat: mail, calendar and connector content, dropped documents, replies (TD 2I). The spike drops by a `source` marker (only `typed` extracts). Today the canvas folds a dropped document into an ordinary user message and `chat_send` carries only `classification` and `messages`, so the build slice must add that marker from the canvas through `chat_send`, or skip extraction on any turn that carries a document. A prompt instruction alone is not enough.
- Other people's personal data and profiles of third parties. The spike drops lines about "my wife", "she", and the like. A model extractor needs an explicit instruction and a test for this; a pattern is not enough.
- Input values from runs, and recordings.
- Memory from a disconnected account is dropped with it (not in the spike, because it has no accounts).

### 7. Visible, never required

A Memory list in Settings (the sidebar in #252): active facts and their history, a forget button each, "forget all". No approval step and no first-run set-up. Memory can be switched off.

### 8. Why Meko, Yugabyte, Mem0, Letta and Zep are references, not dependencies

- **Mem0, Letta, Zep/Graphiti.** Each is a service or library with its own store and its own model calls. A dependency would send conversation text to a route we have not cleared, or add a second path to a model, which breaks "one adapter" (decision 0003, PRD P-1). Mem0 has a Node SDK that runs in process, so language is not the reason; the second path to a model is. Letta runs as a server with its own database, and Graphiti needs a graph database, which a laptop and a Node sidecar do not have. We take the ideas: Letta's small core plus retrieval, Zep's validity window, Mem0's extract-then-reconcile step.
- **Meko.** As the issue describes it, a hosted agent-data service. Hosted means data leaves the device, which no officer data may do before the route is cleared (CLAUDE.md, no hosted server before M4). I did not research Meko in this spike; this follows the issue's description.
- **YugabyteDB.** As the issue describes it, a distributed SQL database that solves multi-server scale. One laptop does not have that problem. M4's hosted store is Postgres, per the issue. Not researched further here.

Any of these can come back as an adapter implementation if its terms and route are cleared. The adapter exists so that choice is a swap.

## What the swap to GovBrain or Muninn needs (as far as known)

Neither is reachable now, and PRD Section 13 has no answer on access or scope. What the adapter would need from them:

0. **Async calls.** The spike's interface is async because a hosted or agency store is a network call. A store that returns plain values cannot be swapped in.
1. **Write by slot with supersede.** If a backend cannot mark a fact as replaced and keep it, the adapter keeps its own history table next to it.
2. **Per-fact classification, and a search that takes a ceiling.** If it cannot filter on classification, we filter after the fact, and the backend must not log or index above-ceiling facts we do not send. This is the main question to ask them.
3. **Real forget, forget-all and drop-by-account.** Delete of text across all versions, with a statement on backups and logs. Muse and ChatGPT show how easily "deleted" gets fuzzy.
4. **Per-officer scope** (PRD M-3). Never shared across agencies by default.
5. **Whether it covers human work or only agent memory.** PRD M-4 already says "if it covers human work".
6. **A model route.** If their extraction runs a model, that route needs the same clearance as ours.

For M4's hosted Postgres, the same table with an owner column fits. It moves the prototype's classification ceiling to the service.

## What the spike proved, and did not

`spike/memory/` (throwaway, not wired into `shell/` or `service/`, not in `scripts/test.sh`) has 13 tests on made-up lines: extract, promote after repeat, expiry of a one-off, recall in a later chat and its limit, supersede with history, forget leaving no text (in the same chat and in a later one, by "that" and by name, without touching other slots), the classification ceiling with two and three levels, the guardrails (a third party, mail, a connector, a document), and the whole loop over a store that answers asynchronously. I checked that removing the third-party rule, the source check, the recall limit, the ceiling comparison, the recall tracking for "forget that", and the slot filter on forget each makes a test fail.

It did **not** prove: the model-based extractor. The spike uses a few patterns. How well a model extracts, avoids third parties, and copes with sarcasm, quoted text and pasted text is the main risk and needs its own measure in the build slice. Account drop and forget-all are not built. Nor did it prove the relevance search beyond word overlap, the promote numbers, or any UI.

## First build slice (for Shin to agree)

One `risk:high` issue (it changes what goes to the model adapter and stores personal data):

1. `memories` table and a `MemoryStore` in the prototype build only, with the classification column and the tombstone forget.
2. Extraction after a chat turn through the existing adapter, with a marker from the canvas through `chat_send` so a dropped or pasted document is never extracted, a system prompt telling it to skip other people, and tests with made-up transcripts. The store interface is async, with source, account, forget-all and drop-by-account.
3. A `memory` field in the chat body, built in the shell with the ceiling filter, put in the system message after `SYSTEM`, capped.
4. A read-only Memory list with forget and forget-all.
5. An off switch.

The officer build stays on M-3 and M-4 until the Muninn question is answered.

## Amendments to make when accepted

- Decision 0009 item 7 ("Chat only" in M1): background extraction is a second use of the own-key route, so amend it or extract on the same request path.
- TD 3.4: new `memories` table. TD 8: replace "no retrieval or memory" for the prototype. TD 9: new data row. TD 14: add this record.
- PRD 7.12: a prototype requirement next to M-1 to M-4. Regenerate `docs/prd.docx` and `docs/td.docx`.

## Open

- Does "confirmed by use" earn a place beside "said twice"?
- Number of sightings, candidate lifetime, memory block cap: tune on a real run in the build slice.
- Does memory from a chat the user later deletes stay? ChatGPT and Claude keep it. Proposal: keep it, since the memory list is where the user looks, and say so there. Shin to confirm.
- What the user is told when a memory is first made. Proposal: nothing in the flow, only the list. Shin to confirm.
