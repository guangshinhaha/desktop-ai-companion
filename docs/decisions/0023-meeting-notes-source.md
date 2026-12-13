# 0023: Meeting notes are one more source of proposed to-dos

Status: built for #262 (`risk:high`: connectors, personal data, a model call on other people's words; line-by-line review pending in #195). Prototype build only. Refs #262, #158, #174, decision 0017 sections 1, 2, 3 and 6, TD sections 2E and 2I.

## Context

Shin wants meetings as an integration, not a feature: notes are one more place that raises `proposed` items into the one list, as Gmail does (#174). Before any code, the issue asked how the app would read a notes tool (Granola is the first reference), what identity it gets for the work-account check, and what ids and dates it can rely on. This record answers that from Granola's public API reference (read on 13 Dec 2026), and says what is built now and what is not.

## What Granola's public API gives (from its documentation, not yet tried against a real account)

- **Access is an API key, not a sign-in.** `https://public-api.granola.ai/v1`, bearer key. A user makes a personal key in the Granola desktop app (Business or Enterprise plan; the docs say so for who can create keys). A key is scoped to personal notes, public (workspace) notes, or both. There is no OAuth for third-party apps on this route. The MCP route uses browser OAuth but is built for AI assistants, not for this app.
- **Reading.** `GET /v1/notes` lists notes newest first (filters `created_after`, `updated_after`, cursor, page size up to 30). It returns only notes that have a generated summary. `GET /v1/notes/{id}` returns one note: `id` (`not_` and 14 characters), `title`, `owner` (name and email), `created_at`, `updated_at`, `deleted_at`, `web_url`, `calendar_event`, `attendees` (name and email), `summary_text`, `summary_markdown`, and the transcript only if asked (`include=transcript`). Private notes come back only for the key's own user.
- **Identity for the work-account check.** Every note carries the owner's and each attendee's email. That is the address the filter reads. The key itself does not say whose it is, so a connection's address is typed by the user and checked against the owner on every note (see "Left out").
- **Stable ids and dates.** `not_...` ids do not change. `updated_at` moves when a note is edited.

## Decisions

1. **The source is behind one trait, `NotesSource` (list after a time, get one note).** This build has one source: made-up notes (`MadeUpNotes`). A Granola adapter (key in the keychain, `public-api.granola.ai` added to the relay's allowlist, `GET` only) is a later issue. Nothing real can run before #179 (model account), the officer-version checks and #195, so building the adapter now would add a credential path with nothing to test it against. The live check in #262 can be done on the made-up source.
2. **Nothing a notes tool returns is stored except the to-do.** The process reads the note's title, text and attendees in memory. What is stored is the model's `what` (up to 120 characters), the `quote` that proves it (up to 200), the note's title (up to 80) and day, and the note id as a pointer. No body, no transcript, no summary, no attendee name or address (decision 0017 section 1). A test dumps every table and searches for markers.
3. **Someone else's to-do is a follow-up, "waiting on" them. There is no owner field and no person table.** A to-do the user owes is a `todo`; one another person owes is a `follow_up` whose `why` line names them. The name comes from the note: the process rejects a name the note does not contain. This keeps "no profiles of attendees" true: a name appears only in the item's own words, and it is gone when the item is.
4. **The date is the note's date, at 17:00 local, as for mail.** A to-do with a date gets `due_at`. One without gets none; the assistant never guesses a date.
5. **The same filters as mail, on every note, before any model call** (decision 0017 section 2.2 and 2.3): the title, the text and every attendee's name and address are read for `gov.sg`, `edu.sg` and the user's blocked list, and for the markings. A note that fails is dropped whole, and what is dropped is counted. The bulk filter does not apply.
6. **Preview first.** Before the first model call for a source, Settings shows the exact text that would be sent for up to five notes, with counts dropped. Nothing is sent until the user confirms, and only what was shown is sent (decision 0017 section 2.5).
7. **Every model call goes through `background::Gate::model_call`** (the cap of 40 and the stop switch, #175, #312 item 4). The process holds no key. At most 10 calls and 25 notes in a run.
8. **A work-account source is refused with a message and a record, and nothing is stored.** Refused when labelled work, and when the user's own address is under `gov.sg`, `edu.sg` or the blocked list. The audit record (`connector_refused`) holds a closed word, never an address.
9. **Disconnect deletes everything derived from the source,** in one transaction, as for Google: its items are blanked and their history deleted, its read-notes list and cursor are deleted, and `connector_removed` is written. There is nothing to revoke at a provider yet.
10. **A note is read once.** A note that has been read is not read again, even if it is edited. A later edit that adds a to-do is missed. Reading changed notes needs `updated_at` and a rule for items the user already dismissed; that is a follow-up.

## Calls made for Shin (all easy to undo)

- To-dos of other people become follow-ups, not a new owner field (decision 3). A real owner field needs a schema change and a ruling on "no profiles of attendees".
- Made-up source only, no Granola adapter (decision 1).
- The user types their own address to connect, as the made-up source has no sign-in. The work refusal reads that address.
- The mock model route cannot produce a to-do, so "connect and accept one proposed to-do" can be run end to end only once a real route exists (#168, #179). The tests drive the real extraction with a scripted model.

## Left out

- The Granola adapter and its key handling; a check that the owner on a note matches the connected address.
- Re-reading edited notes; transcripts; summaries; a notes search; attendee profiles; work accounts.
- Launch, wake and canvas-open triggers: manual refresh only, as for mail.
