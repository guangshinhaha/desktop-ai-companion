# 0021: The browser assistant: runs when told, asks at the hard steps, reads first

Status: proposed. Shin's product answers are recorded below (11 Dec 2026). Nothing here changes code, the approval gate or a rule. Refs #257, part of #252. This note is a spike: it merges no product code.

## What was asked

A browser assistant that acts on its own. The executor can already record and replay a task in Chrome behind the approval gate. A model that chooses the next step is new.

## Decided (Shin, 10 and 11 Dec)

1. **When it runs.** Only when the user told it to. The instruction can be "do this now" or a schedule the user set ("do this at this time", #261). The assistant never starts a run from its own idea, and a reminder's suggestion stays a proposal (TD 2I). Principle 1 (PRD Section 5) and decision 0008 are unchanged: a schedule the user created is the user telling it.
2. **Unattended runs.** A scheduled run that reaches a step that needs approval pauses and waits. The card is there when the user returns. It never answers for the user.
3. **Once told, it carries on** without asking at every step, inside the limits below.
4. **Two answers on every approval:** **Allow once**, or **Always allow for this site and this kind of step**. An always-allow is scoped to one site and one kind of step (never "everything"), is shown in one list, can be taken back in one tap, and lapses after 30 days unused.

## Hard and soft steps

**Soft** (the card offers Allow once or Always allow): typing into a field, submit or post, upload or download, the first visit to a new site (the user adds the site; page text never adds one). From the second slice, "always allow posting on this site" is allowed (Shin, 11 Dec).

**Hard** (every time, no always-allow; only Shin changes these, at system level: CLAUDE.md, the PRD or a build setting): buy, pay or book; delete; sign in or enter a credential; real personal data; work accounts; any page or action the code cannot classify (PRD R-6, counts as consequential); a model route not cleared for the page's classification.

**Free** on a site on the task's allowlist: opening a page, scrolling, reading and finding.

A soft yes never covers a hard step.

## The allowlist

A task carries the sites it may visit. Only the user adds one. Text on a page, a link or a model reply can never add a site.

## Page text is untrusted

A browser agent reads page text and acts on it, which is the injection case TD 2I blocks. Decision 0003 keeps non-chrome page text from the model during recovery. An agent needs that text, so it gets its own data rule, written before any build:

- The model gets the pruned AX tree plus page text, only on the prototype route's `personal` or `synthetic` ceiling.
- Password fields are never read. No screenshots, except under #39's rules.
- The model returns one typed action from a closed set. Code checks it against the allowlist and the gate before the executor acts.
- Chrome runs in its own profile with no work accounts signed in.
- The tree is read on demand, never in a screenshot loop. Chrome's full-tree CPU cost is still open (TD 15).

## Reuse boundary

Reused: the executor's tree reading, wake, resolver, run control and stop; the shell's approval card and audit chain. New: a separate agent path. The gate today pauses on every press and on any label that reads like a commit (TD 7.1, decision 0012). An always-allow changes that behaviour, so the slice that adds it is a gate change and waits for Shin under the review rules.

## First slice: read-only

Told "check this page and pull out the deadlines", the agent opens and reads pages on an allowlisted site and returns proposed items. It cannot press or type. It needs no gate change, and it tests the data rule and injection handling before anything can act. Pressing, typing and always-allow come in a second slice.

## Open

- **Milestone.** M1 has replay frozen to safety fixes (PRD Section 11). Which milestone this sits in is Shin's call.
- **The 7 Dec review.** It set no time limit or end condition for building on the prototype (it recorded that nothing was decided, and Shin said to continue on 9 Dec). The first-slice build issue is not `ready` until that is settled.
- **Chrome tree cost** (TD 15).

## Consequence

Every build PR after this note is `risk:high` (CLAUDE.md rule 4: the approval gate, the model adapter, the line between the prototype and officer builds). The first-slice build issue is filed without `ready`.
