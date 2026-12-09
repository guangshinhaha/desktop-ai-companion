# 0014: An `approved` sent after a yes and then Stop is still recorded

Status: built for #130 (`risk:high`: approval gate, audit trail); line-by-line review pending. Refs #130, #112, #107, decisions 0005 and 0006, TD sections 6 and 7.2. Number 0013 belongs to another open pull request.

## Context

The reviews of #124 and #131 found ways a faulty or hostile executor could distort what the trail or a list row says after a real yes. One was this: the officer says yes, presses Stop, and the executor records `approved` anyway.

## Decision

- **That record is accepted** (Shin, triage, 1 Dec). It records a yes the officer really gave. The healthy executor never sends one: it checks for a stop between the yes and the record.
- **Everything else on #130's numbered list is refused by the shell** (TD 7.2): a yes ends at any other record and when progress moves on; the card is rebuilt from known fields and is bounded; step ids are checked before a run starts; a row is `done` only after an accepted approval; a refused approval holds even if its mark cannot be saved at once; and no forced stop is written after a finish.

## What it costs

- A card over 16 KiB is answered no without being shown, so a task with very long inputs cannot run until they are shorter.
- A card the shell refuses to show is answered no, like a rejection. The executor then records `rejected` and a list row ends `rejected`, although the officer saw no card.

## Limits

- A stop recorded after such an `approved` shows both. Whether the action was taken is then the officer's to check.
- An executor that acts, sends no `approved` and dies leaves the row `diverged`, which can be retried. The shell cannot see an action it is never told of.
- If saving a refused row as `unknown` fails and the second try fails too, the run stops with an error, and picking the run up again can make the row `pending`.
- A list row whose first approval was accepted is still `done` on `finished`, even if the executor skipped a later card.
- A refused `approved` still leaves no audit record of its own.
- Tried against a fake executor and made-up data, not against a real app.
