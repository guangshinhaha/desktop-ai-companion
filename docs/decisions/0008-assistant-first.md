# 0008: The product is an assistant first. Record and replay is optional

Status: proposed, 30 Nov 2026, revised the same day. Shin made the calls below. The 7 Dec review confirms or changes them. See PRD v3, TD Sections 2A to 2I and Section 14.

## Context

PRD v2 put record and replay at the centre. Shin's view is that it is one feature among several, and that the product should work like a personal assistant that reminds the officer of things. The original brief was already wider than recording.

## Decision

- The assistant is the main build. Record and replay, list runs, shared tasks and handover are good to have. What is built stays, with safety fixes only.
- Four milestones, all must-have, in order: M1 core (Mac app, chat, one task list for the user and the assistant, today list, notifications); M2 connectors (Gmail, then Google Calendar and Google Tasks, several accounts each, labelled personal or work, work off until approved); M3 feed, idea cards and dashboards; M4 hosted service and iOS app. No messaging bot. A wallet is out.
- The prototype is the main build. It uses Shin's personal accounts, never government data. The officer version waits for corporate approval for real mail.
- The task list is our own. Google Tasks syncs both ways from the start. Shin's own edits sync automatically. The assistant's changes need approval before reaching Google. A delete in Google always asks first.
- The assistant starts a task only when told. It can suggest. Anything it would send or change outside the app needs approval.
- Chat starts on an open-source engine behind an adapter, with shell and file tools off, so Desk can replace it. Pi is tried first. Without an API key, chat uses a mock.
- The user can bring an API key. It stays in the keychain, used by a local process and not the app window. That needs its own decision record. Wider bring-your-own-key and sign-in is deferred.
- M1 is built and tested on made-up data. Real data waits for the checks in TD Section 9. Using a personal model account is a separate choice Shin has not made.
- The test is reminders acted on that Shin did not type, over four weeks once M2 is connected (PRD Section 10). The numbers are guesses.
- The earlier Phase 0 video no longer blocks the assistant.
- The UI uses Emil Kowalski's design skills, read before they are added (TD Section 3.1).
- Building starts when Shin approves the issue list. It does not wait for 7 Dec.

## What this changes in 0001

0001 built drafting as an exception to a recording-first scope. Drafting stays an interim build behind an adapter. It is now one of the assistant's actions, and the adapter is the one in TD Section 2H.

## Consequences

- Issues need regrooming. Nothing is filed, relabelled or marked `ready` until Shin approves the list. Then only M1 issues get `ready`, or `hands-on` where they need Shin.
- Unfinished recorder features move to a later milestone and lose `ready`. Safety bugs stay active.
- GRL time is spent before the review agrees to it, and the review may change the plan.
- One builder cannot finish all of this by 7 December. The review is of a plan and of whatever works by then.
- Replay supplied reminders from the user's own runs. With it frozen, M1 knows only typed and scheduled items, and mail in M2 is the first real source of reminders Shin did not type.
- Making replay optional weakens the case for folding it with the Legacy Exoskeleton bet (PRD Appendix A).
