# 0008: The product is an assistant first. Record and replay is optional

Status: proposed, 30 Nov 2026. Shin made the calls below. The 7 Dec review confirms or changes them. See PRD v3, TD Sections 2A to 2I and Section 14.

## Context

PRD v2 put record and replay at the centre. Shin's view is that it is one feature among several, and that the product should work like a personal assistant that reminds the officer of things. The original brief was already wider than recording.

## Decision

- The PRD leads with the assistant. The recorder is good to have. What is built stays.
- Reminders about tasks come first. They are the key feature.
- The feed, idea cards, dashboards, messaging channels, work with the laptop closed, typed to-dos and connectors are all in the product. A wallet is not.
- A prototype connects to Shin's personal mailbox to test connectors before asking for corporate access.
- Chat builds on GovTech Desk. It uses a mock until Desk access is known.

Choices made while writing it up, not yet confirmed by Shin:

- The officer product gets no new data access in Phase 1. Its reminders come from typed items and the companion's own run history, with fixed rules and no model.
- The prototype is a separate build with its own store and model route. It holds no government data.
- No screen watching. No action without the officer.
- The main success measure is reminders acted on, in place of replay returns.
- The scope rule becomes PRD Section 5, principle 10.

## What this changes in 0001

0001 built drafting as an exception to a recording-first scope. Drafting stays an interim build behind an adapter. It is now one of the assistant's actions, and the adapter is the one in TD Section 2H.

## Consequences

- Phase 1 changes. The open milestones and issues need grooming after the review. None is filed or marked `ready` for the assistant yet.
- One builder cannot finish all of this by 7 December. The review is of a plan; the assistant features are not built.
- Without a cleared model route or corporate access, the officer product knows only what the officer types or runs through it. That is the main risk.
