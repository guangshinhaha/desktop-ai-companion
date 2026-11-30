<!-- Source of truth. docs/prd.docx is generated from this file. -->

# Desktop AI Companion: Product Requirements Document

Giant Robot Lab, GovTech Singapore

An assistant that keeps track of a public officer's work, reminds them before something slips, and does the parts it can.

| Field | Detail |
|---|---|
| Working title | Desktop AI Companion. The product name is decided separately. |
| Author | Shin, Pilot, Giant Robot Lab (GRL) |
| Date | 30 November 2026 |
| Version | Draft v3. Replaces Draft v2 of 24 November. |
| Status | Draft for the GRL Year End Review and Planning on 7 December 2026 |
| Quadrant | Better Mousetrap: high impact, established technology. Judged on whether officers act on what it tells them, not on model novelty. |
| Technical design | `docs/td.md` |
| Decision sought on 7 Dec | Approve Phase 0 and Phase 1. Note the prototype track, which uses no government data (Section 11). Confirm the relationship to the Legacy Exoskeleton bet. Name owners for the questions in Section 13. |

## What changed from v2

v2 led with record and replay: the officer teaches a task once and the companion does it. v3 leads with the assistant. Record and replay stays as one way the assistant gets work done, and is no longer the reason to adopt it.

1. **The product is a personal assistant that speaks first.** It keeps a list of what the officer has to do and what they left unfinished, and reminds them in time.
2. **Reminders about tasks come first**: work that repeats and work left half done. Follow-ups from mail and meetings come after.
3. **The full assistant includes** typed to-dos, a feed, idea cards, generated dashboards, messaging channels, connectors and work that continues with the laptop closed. A wallet and payments are out.
4. **A prototype proves the connected features first.** It connects only to the author's personal mailbox and calendar, and is the evidence used to ask for corporate access.
5. **It builds on Desk.** Chat and drafting belong to Desk in the end. Until Desk access is confirmed, the companion uses a mock behind an adapter.
6. **Record and replay is good to have.** The code built for it is kept. It no longer decides whether the product continues.
7. **The success measure changes** from "the officer returns to replay" to "the officer acts on what the assistant raises, without being chased".

## Executive summary

Officers carry many small obligations: the report that goes out every Monday, the batch of records stopped halfway, the reply they promised in a meeting. Today the officer's memory is the system that tracks them. Chat assistants such as Pair and Desk help once the officer asks. As far as the author knows, neither keeps track of these obligations and raises them first. The Desk team has not confirmed this (Section 13).

The Desktop AI Companion is a thin desktop app in the menu bar. It does three things, in this order:

1. **Keeps track.** One list holds what the officer typed, what repeats, what was left unfinished and, once connected, what mail and meetings left them owing.
2. **Speaks up.** It sends a reminder at the right time, says why, and lets the officer act, snooze or mute in one step. It stays quiet otherwise.
3. **Helps get it done.** From the reminder, the officer can draft with the assistant, which builds on Desk, or replay a task the companion has recorded. Nothing consequential happens without the officer's approval.

Work proceeds on two tracks:

- **The officer product** handles government data, so it starts with signals that need no new data access: what the officer types and what happens inside the companion.
- **The prototype** runs only on the author's own personal accounts and never touches government data. It builds the connected features: mail and calendar follow-ups, background work, a messaging channel, public updates, ideas and dashboards.

The test is small. One real officer uses the Phase 1 assistant. The product continues only if they act on its reminders without being chased and do not switch them off. The prototype shows what the product could become. It is not adoption evidence, because its only user is the author.

None of the assistant features are built yet. What exists is the record and replay core, tested against stand-in apps with synthetic data, and a chat screen that talks to a stub model route.

## Contents

1. Problem statement
2. Target users
3. Jobs to be done
4. Goals and non-goals
5. Product principles
6. User stories
7. Functional requirements
8. Architecture and integrations
9. Constraints
10. Success metrics and kill criteria
11. Phased rollout
12. Risks
13. Open questions and decisions needed

Appendix A: Relationship to Legacy Exoskeleton and the GRL portfolio
Appendix B: Market and reference notes

## 1. Problem statement

### The officer is the tracking system

An officer's obligations are scattered across memory, mail, meetings, chat and half-finished work in agency systems. Some repeat on a schedule nobody wrote down. Some were started and interrupted. A to-do app holds only what the officer remembers to type into it, and the items that slip are often the ones they did not type.

### Assistants wait to be asked

A chat assistant starts when the officer opens it and types. It helps with the task in front of them. It does not tell them that a weekly task is due, or that yesterday's batch stopped at row 8. Consumer agents launched in 2026 now do this kind of thing with personal mail and calendars (Appendix B). Officers have no equivalent that an agency can approve.

### Doing the task is still manual

When a reminder is right, the officer still has to do the work, often by clicking through an application that has no application programming interface (API). A draft helps with writing. Record and replay helps with repeated clicking.

### What is verified and what is still assumed

This PRD separates what the author verified first-hand at the Ministry of Education's Digital Experience Division (DXD) from what remains assumed. GRL's rule applies: stated intent is not adoption.

| Claim | Basis | Status |
|---|---|---|
| Officers re-key and copy data across legacy systems with no APIs | Author's direct work on school-facing systems at MOE DXD, including School Cockpit workflows and role and account provisioning | Verified first-hand |
| A good draft does not remove the follow-on operating work | Same experience | Verified first-hand |
| Handovers lose context and successors rebuild from scratch | Author's own handover portfolio at DXD in November 2026 | Verified first-hand |
| Officers lose track of repeating and unfinished work often enough to want reminders | No study or usage data | **Unproven. This is the central bet.** Phase 1 tests it |
| An assistant that speaks first is what brings officers back | Author's product judgement; consumer agents are built this way | Unproven. Phase 1 tests it |
| Reminders built only from typed items and companion activity are useful before any connector exists | No test yet | Unproven, and the main weakness of Phase 1 (Section 12) |
| Desk and Pair do not raise an officer's obligations unprompted | Author's understanding | Assumed. Check with the Desk team before 7 Dec |
| Officers will record tasks and reuse each other's recordings | No test yet | Unproven. No longer the central bet |

No claim in this document should be read as a whole-of-government finding.

## 2. Target users

The primary user is a Singapore public officer who juggles recurring duties and follow-ups: periodic submissions, case processing, records checks, replies owed to colleagues and the public.

### Who first

**The prototype: the author, on personal accounts only.** It tests whether the connected features work at all: what they catch, what they get wrong, and how often they interrupt.

**Phase 1: one agency, one officer.** The officer must meet three tests:

- their week has recurring or interruptible work, so reminders have something to be about;
- the agency can approve installing the companion on the officer's device;
- the officer will give a short weekly check-in during the pilot window.

A workflow suited to record and replay is a bonus, not a requirement. Who the officer is remains an open question (Section 13).

The pilot officer is not a test subject for a demo. They get a concierge service: the team works with them, watches which reminders help, and only then hardens the product.

### Who later

- the officer's immediate team, who share recorded tasks and handover notes;
- other officers in the same agency with similar recurring work;
- other agencies, only where the pattern transfers. Build deeply for one agency, abstract the core, then customise.

Out of scope as first users: teams that already run all their work in a task system that reminds them, where the assistant would only duplicate it.

## 3. Jobs to be done

| Job | How it is served | When |
|---|---|---|
| Remember what I have to do | One list: typed items and items the assistant finds | Phase 1 |
| Tell me before a repeating task slips | A schedule learned from past runs or set by the officer | Phase 1 |
| Tell me what I left half done | Unfinished and failed runs inside the companion | Phase 1 |
| Tell me what I owe from mail and meetings | Connectors | Prototype (personal accounts), then Phase 2 (corporate, if approved) |
| Offer to help before I ask | Idea cards, each tied to an action the assistant can really do | Phase 1 (rule-based), prototype (model-written) |
| Keep me current | A feed of my items and updates from public sources I choose | Phase 1 (my items), prototype (public updates) |
| Show me where things stand | Dashboards generated from a plain request | Prototype, then Phase 2 |
| Reach me away from my laptop | A messaging channel | Prototype, then Phase 2 if a channel is approved |
| Keep working with the laptop closed | A service that syncs connectors, raises reminders and prepares drafts | Prototype, then Phase 2 |
| Draft and summarise | Desk. A mock stands in until access is confirmed | Phase 1 (mock or stub route) |
| Do a repeated task in an application | Record once, replay with approval | Core built; good to have |
| Carry context across handovers | Items, notes and recorded tasks handed to a successor | Phase 2 |

A job counts as served only if the officer's total effort falls, including checking and correcting what the assistant raises.

## 4. Goals and non-goals

### Goals

- Catch repeating and unfinished work before it slips.
- Make acting on a reminder one step.
- Learn cheaply whether officers act on reminders, before asking for access to corporate data.
- Show the full assistant working on a consented personal mailbox, as the case for corporate connectors.
- Keep governance complete and out of the officer's way.

### Non-goals

- Not a wallet, in this plan. The assistant does not hold money, pay or buy.
- Not a permanent second Desk. Chat and drafting move to Desk when it is reachable.
- Not a team project-management or ticketing system. The list belongs to one officer.
- Not a new model. Models are reached through a cleared route.
- Not continuous screen watching. The assistant does not watch what the officer does in other applications.
- Not autonomous action. It prepares, and the named officer decides. It never sends, submits or deletes on its own.
- Not a cloud computer that signs in with the officer's passwords.
- Not a rebuild of Harness, GovBrain or Muninn.
- Not a whole-of-government launch. No scale claim is made until Phase 1 evidence exists.

## 5. Product principles

The principles are ordered. In a direct conflict, an earlier principle overrides a later one.

1. **It never acts without the officer.** A reminder opens an action. It does not run it. Consequential steps need the officer's approval, given in the companion.
2. **Data goes only where it is cleared to go.** This covers models, connectors, channels and the background service. Data with no known classification goes nowhere.
3. **It speaks first, and rarely.** One morning summary and few other nudges. A noisy assistant gets switched off, and then it helps with nothing.
4. **Every nudge says why.** "You ran this the last three Mondays." The officer can act, snooze, dismiss or stop that kind of reminder in one step.
5. **It learns from work signals, not surveillance.** What the officer types, what happens inside the companion, and sources the officer connected. Nothing else.
6. **Companion first.** Opening it shows one input and a short list for today. The feed, ideas and dashboards are views the officer chooses to open. None is a workspace they must maintain.
7. **Experience first; sovereignty underneath.** Officers adopt tools because the work gets easier, not because the tool is sovereign.
8. **Designed for the slow laptop officers have.** The client costs nothing when idle. It does not poll.
9. **Prove value before integrating.** When a shared service is not reachable, build the thinnest version behind an adapter.
10. **Scope rule.** Until Phase 2 ends, a feature is in scope only if it helps the assistant catch an item, remind the officer about it or get it done. Features that need data the officer product cannot yet reach are built only in the prototype.

## 6. User stories

Each story ends in an outcome the team can check.

**First open.** As a new officer, I open the companion and see one input and what is due today, so that I can start without setup.
Done when: with nothing yet to show, the screen says how to add a first item, and the officer adds one within two minutes.

**Add a to-do.** As an officer, I type "remind me Friday to send the return", so that I do not have to hold it in my head.
Done when: the assistant shows the date it understood before saving, and the reminder arrives then.

**Be reminded of a repeating task.** As an officer, I am told a task is due because I usually run it that day.
Done when: the assistant first asks whether to remind me, says what pattern it saw, and stays quiet if I decline. A run before the due time cancels the reminder.

**Be told what is unfinished.** As an officer, I am told that yesterday's batch stopped partway, so that no row is forgotten.
Done when: the reminder says what is left, tells me to check any row whose outcome is unknown, and opens the run. It never reruns anything by itself.

**Quiet it.** As an officer, I stop a kind of reminder in one step.
Done when: it does not come back, and I can see and undo what I muted.

**Act from a reminder.** As an officer, I open a reminder and start the work: a draft, or a replay of a recorded task.
Done when: the action starts from the reminder, and every consequential step still asks for approval.

**Connect my mailbox (prototype).** As the prototype's user, I connect my personal mailbox with read-only access.
Done when: I sign in myself in the browser, I can see what access was granted, and disconnecting deletes what was derived from it.

**Be told what I owe (prototype).** As the prototype's user, I am told about a promise in a mail thread.
Done when: the card quotes the sentence it came from, and nothing is reminded until I accept it.

**Get an idea (prototype).** As the prototype's user, I see an offer such as "draft a reply to this".
Done when: accepting it does the thing offered.

**Ask for a dashboard (prototype).** As the prototype's user, I ask "show me what is overdue, by source".
Done when: a view appears that stays correct as items change, and no item contents were sent to a model to draw it.

**Get nudged away from the laptop (prototype).** As the prototype's user, with the laptop closed, I get a message and reply "snooze".
Done when: the list on the laptop shows it snoozed when next opened. A message cannot approve or run anything.

**Record and replay a task.** As an officer, I record a task once and replay it from a reminder or a request.
Done when: the replay checks each step before acting, completes or stops safely, and pauses for approval before anything consequential.

**Run a task over a list.** As an officer, I replay a recorded task over a spreadsheet of cases.
Done when: I approve each consequential step, the run stops at the first row that differs, and no row is submitted twice.

**Hand over to a successor.** As a departing officer, I hand over my recurring duties, open items and recorded tasks.
Done when: the successor sees what is due and why in their first week. This is a Phase 2 test.

## 7. Functional requirements

"Must" means required for the phase noted. "Should" means required before scale beyond the pilot team. "Prototype" means proven first in the prototype track, on personal data. A "Must (Prototype)" feature is also part of the officer product from Phase 2, once its data route is cleared and approved (Section 11). `docs/td.md` describes how each component is built.

### 7.1 Companion client

- **C-1 Must (Phase 1).** Menu-bar or tray presence, dormant when idle: no screen capture, polling loop or background model work on the device while idle.
- **C-2 Must (Phase 1).** On opening, one input and today's list. Chat history, tasks and other views are reached from there.
- **C-3 Must (Phase 1).** A live progress view while a replay runs, so the officer can watch, pause or stop.
- **C-4 Must (Phase 1).** One-action stop that reports what was and was not completed.
- **C-5 Should.** Keyboard invocation and return.
- **C-6 Should (Phase 2).** A mobile view for reminders and approvals. It does not drive applications. Approval from a phone needs its own security design and is not the same as a messaging channel (G-3).

### 7.2 Items

An item is one thing the officer may need to act on. To-dos, reminders, follow-ups, ideas and updates are all items.

- **I-1 Must (Phase 1).** Every item has a title, a reason it exists, a source, a state, an optional due time, an optional action and a data classification.
- **I-2 Must (Phase 1).** The officer adds an item by typing it, with a date in plain words or from a picker. The assistant shows the date it understood.
- **I-3 Must (Phase 1).** What the assistant infers (a learned schedule, a follow-up, an idea) and anything made from outside content starts as a proposal. It sends no reminder until accepted. Reminders about work the officer started or scheduled need no acceptance.
- **I-4 Must (Phase 1).** Act, snooze, done, dismiss and mute are each one step.
- **I-5 Must (Phase 1).** An item that the assistant can see is finished closes itself and says why.
- **I-6 Must (Phase 1).** The same obligation never appears twice, and a dismissed one does not return.

### 7.3 Reminders about tasks

This is the core of Phase 1. The rules are fixed and explainable. They need no model.

- **N-1 Must (Phase 1). Unfinished work.** A list run with rows left, or a run that stopped or failed with no later success, becomes an item. A row whose outcome is unknown is raised first, with an instruction to check it in the application. When the officer stopped the run or rejected a step themselves, the item sends no notification. One task shows one reminder at a time.
- **N-2 Must (Phase 1). Repeating work.** When a recorded task has finished on a weekly or monthly pattern at least three times, the assistant offers a schedule. The officer can also set one directly, on a recorded task or a typed to-do.
- **N-3 Must (Phase 1). Check before it is due.** If a task's application changed and the task is due soon, say so early.
- **N-4 Must (Phase 1). Delivery.** A system notification at the due time, a morning summary on days with something due, and a cap on other nudges. A time the officer set themselves is always honoured.
- **N-5 Must (Phase 1).** A reminder about something already done is cancelled before it is sent.
- **N-6 Must (Phase 1).** Two dismissals in a row of the same kind of reminder for the same task or repeating to-do mutes it, and the assistant says so. A reminder to check a row whose outcome is unknown cannot be dismissed or muted.
- **N-7 Must (Phase 1).** The officer can hide item names from notifications, so a locked screen shows nothing sensitive.

A reminder built on companion activity only knows about work done through the companion. A task the officer did by hand is invisible to it. The officer marks the item done, and the assistant does not claim the task was not done.

### 7.4 Feed, ideas and dashboards

- **F-1 Must (Phase 1).** A today list ordered by fixed rules: unknown outcomes, overdue, due today, proposals.
- **F-2 Must (Prototype).** A feed that adds updates from public sources the officer picks, and ideas. Each card can be discussed in chat.
- **F-3 Must (Phase 1 rule-based; Prototype model-written).** An idea card offers one action from a fixed set the assistant can perform, such as make this repeat, record this task, draft a reply or build a dashboard. At most three ideas are open at once.
- **F-4 Must (Prototype).** The officer asks for a dashboard in plain words. The model returns a description of the view from a fixed set of parts. The companion draws it from local data. The model never returns code, and does not see the rows.

### 7.5 Connectors

- **X-1 Must (Prototype).** Read-only connectors for the author's personal mailbox and calendar. The user signs in themselves. The companion never sees a password.
- **X-2 Must (Prototype).** Propose follow-ups from mail: what the user owes and what they are owed, each with the sentence it came from. Message bodies are not stored.
- **X-3 Must (Prototype).** Exclude, before any model call, threads that involve a government address. Forwarded work mail is government data even in a personal mailbox.
- **X-4 Must (Prototype).** A settings screen that lists each connection and its access, pauses everything, and disconnects with deletion of derived data.
- **X-5 Must (all).** Content from a connector is untrusted. It can create a proposal. It cannot run, send, approve or open anything.
- **X-6 Must (Phase 2).** Corporate mail and calendar connectors, only after the owner and clearance are named (Section 13).
- **X-7 Should (Phase 3).** Agency systems with APIs, through the MCP gateway.

### 7.6 Background work and messaging channels

- **B-1 Must (Prototype).** A service keeps working with the laptop closed: it syncs connectors, raises due reminders, fetches public updates and prepares drafts.
- **B-2 Must (all).** Background work only reads and prepares. It does not send mail, change a connected system, approve or replay. Replay needs the officer's device, so such items wait as "ready when you open".
- **B-3 Must (Prototype).** A spending cap on background model calls, and one switch that stops all background work.
- **G-1 Must (Prototype).** One messaging channel that sends reminders and accepts done, snooze and dismiss.
- **G-2 Must (all).** Each channel has a list of data classifications it may carry. The list starts empty. A consumer messaging app is an external service and never carries government data.
- **G-3 Must (all).** A channel cannot approve a step or start a replay.

### 7.7 Chat, Desk and the router

- **O-1 Must (Phase 1).** Route each request to a to-do, chat or a recorded task, and say which when asked.
- **O-2 Must (Phase 1).** Ask a clarifying question when required inputs or a date are missing, instead of guessing.
- **O-3 Should (needs a model).** Offer to record a task the officer describes and the companion cannot yet do.
- **O-4 Must (Phase 3).** Combine items, notes, MCP tools, knowledge and replays in one turn, following the Harness pattern (Appendix B).
- **O-5 Must (Phase 1).** Chat and drafting sit behind a Desk adapter. A mock answers it until Desk access is confirmed. Nothing depends on Desk offering a particular interface, and the companion does not scrape Desk's web pages.

### 7.8 Recorder (good to have)

- **R-1 Must.** Start and stop from the companion, with a visible recording indicator throughout. No silent capture.
- **R-2 Must.** Capture a readable step list. Typed values become named inputs, and the recording stores the name, not the value.
- **R-3 Must.** Exclude password fields and flagged sensitive fields at capture.
- **R-4 Must.** On stop, show a review screen: steps, inputs, uncertain steps and steps that commit something.
- **R-5 Must.** Save the reviewed recording as a versioned task.
- **R-6 Must.** Pre-flag likely consequential steps. An unclassified step is treated as consequential until marked otherwise.

R-1 to R-6 and E-1 to E-5 keep "Must" because any recording and replay the companion offers has to meet them. The word does not make recording a condition for adopting the product.

### 7.9 Replay executor

- **E-1 Must.** Verify the expected element or state before acting. Fixed delays are not verification.
- **E-2 Must.** Recover from expected variation by re-reading the screen and asking the model, within the bounds of the recording.
- **E-3 Must.** Stop and ask on material divergence.
- **E-4 Must.** Consequential steps never execute without approval (Section 7.11).
- **E-5 Must.** Run a task over a list: approval for each item, stop at the first divergence, and never resubmit a row whose outcome is unknown.
- **E-6 Should.** Keep a replay log with the audit record.
- **E-7 Should (after the reliability bar is met).** Approve a capped batch once.

### 7.10 Task library

- **L-1 Must (Phase 1 on the device; Phase 2 shared).** Store tasks with owner, team, target application, version, last-verified date and history.
- **L-2 Must (Phase 2).** Share a task with a named team. Recipients review it before replaying.
- **L-3 Must (Phase 2).** Version tasks and flag them when an interface changes.
- **L-4 Should.** Show reuse.

### 7.11 Approval and audit trail

- **A-1 Must (Phase 1).** Before a consequential step, show what will happen, where, with what data and what cannot be undone. Wait for approval or rejection.
- **A-2 Must (Phase 1).** Record approvals, rejections, runs and outcomes in an append-only audit trail. Connecting or disconnecting a source or channel is recorded too.
- **A-3 Must (Phase 1).** Keep the audit trail and agent registration in a shape that moves to Assistant Desk governance.
- **A-4 Must (Phase 1).** The owning team and auditors can retrieve it, without it becoming the officer's daily workflow.

### 7.12 Memory

- **M-1 Must (Phase 2).** Attach notes and decisions to tasks and items.
- **M-2 Must (Phase 2).** Hand over items, tasks and notes to a named successor, recorded in the audit trail.
- **M-3 Must (Phase 2).** Memory is scoped to the officer and team, never shared across agencies by default.
- **M-4 Should (Phase 3).** Wider memory of the officer, on Muninn if it is reachable and covers human work.

### 7.13 Model access

- **P-1 Must.** Every model call goes through one adapter, so the route changes by configuration.
- **P-2 Must.** The route is cleared for the classification of the data sent. Nothing above its clearance is sent. The client never holds model credentials.
- **P-3 Should.** Move to the Harness route when accessible.

The Phase 1 reminder rules need no model.

### 7.14 Knowledge

- **K-1 Must (Phase 2 gate decision).** Decide whether research over institutional knowledge is in scope, through GovBrain if reachable. The companion builds no index of agency knowledge before that.

## 8. Architecture and integrations

```
 sources                          the assistant                          the officer
 typed to-dos ─────────────┐
 companion activity ───────┤── rules ──▶  items  ──▶ today, feed, notifications, channel
 connectors (read only) ───┤── model ──▶  (one list)           │
 public updates ───────────┘                                   ▼  officer chooses to act
                                          draft or chat (Desk adapter)  |  replay (approval gate, audit trail)
```

The one list is the centre. A new source adds a way to create items. A new surface adds a way to see them. Neither can act without the officer.

**Where it runs.** In the officer product, Phase 1 reminders run entirely on the device. Chat and recovery use the companion service and a cleared model route. Connectors, channels and background work need the service, because they continue when the laptop is closed. The technical design gives the detail.

### Build now, consolidate later

| Component | Now | Consolidation target |
|---|---|---|
| Item list, reminder rules, today view | Build (GRL) | Stays GRL |
| Notifications | Build (GRL) on the operating system's notifications | Stays GRL |
| Chat and drafting | Desk adapter with a mock; existing stub-route chat behind it | Desk, or a shared Harness agent |
| Connectors | Build for the prototype only | The MCP gateway or an approved corporate connector |
| Background service and channels | Build for the prototype only | Harness, or a GCC service |
| Recorder and replay | Core built (GRL) | Stays GRL; the Exoskeleton capability |
| Task library | On the device, then a shared store | Muninn, if it fits |
| Audit trail and agent registration | Minimal and append-only | Assistant Desk governance |
| Model access | A cleared route behind one adapter | Harness routing |
| Institutional knowledge | Not built before the Phase 2 decision | GovBrain |

Where inner-source code for Desk, Harness, GovBrain or Muninn is accessible, the companion reuses it. No plan depends on that access until it is granted.

## 9. Constraints

- **Two tracks, kept apart.** The prototype has its own build and its own data store. It uses only the author's personal accounts and synthetic data. No government data, work account or officer data goes into it. Its exclusion filter (X-3) reduces the risk of forwarded work mail but cannot remove it. The author checks what the mailbox holds before connecting it.
- **Public repository.** No mail content, tokens, real fixtures or screenshots of personal data are committed.
- **SEED first.** No milestone depends on the managed COMET laptop.
- **Permissions.** Phase 1 reminders need the app installed and notification permission. Accessibility and input monitoring are needed only for record and replay. This lowers what the pilot officer's device approval has to cover for the core product.
- **Slow-laptop rules.** No polling and no continuous capture on the device. Event-based capture only while recording. Breaking a rule needs a written exception in `docs/decisions/`.
- **Data.** Recordings store named inputs, not values. Connector message bodies are not stored. Live data goes only to a cleared route. Screenshots are never stored.
- **Capacity.** One builder. Everything in this document cannot be built by 7 December, and none of the assistant features will be. Section 11 gives the order. The GRL portfolio cap and the bet decision in Appendix A still apply.

## 10. Success metrics and kill criteria

Lines of code, features shipped and demo count are not success measures. Numerical bars are set at the gate noted, before the data arrives.

| Signal | What counts as success | Measured how |
|---|---|---|
| **Reminders acted on** (primary) | The officer acts on reminders the same day, unprompted | Acted on divided by delivered, for each rule. Bar set before the pilot window |
| Noise | Few dismissals; notifications stay on | Share dismissed, rules muted, notifications switched off |
| Caught | The officer names items that would otherwise have been late or missed | Weekly check-in. Self-report, so it supports the primary signal and does not replace it |
| Return | The officer opens or acts on most working days without being chased | Usage log. Stated enthusiasm does not count |
| Not just a to-do list | Items the officer did not type are acted on | The primary signal for found items only |
| Partner access | A named agency gives one officer | Before the pilot window starts |
| Install approval | The companion may run on the officer's device | Written approval, or a dated decision with conditions |
| Replay reliability | If the pilot uses replay, it meets the agreed bar with failed runs included | Replay log, and the harness on stand-in apps |
| Prototype quality | Follow-ups the author accepts, and misses the author finds | Weekly review on the personal mailbox. Not adoption evidence |

The usage log stays content-free: counts of events such as reminder delivered, acted, snoozed, dismissed and muted. "Delivered" is approximate, because the operating system can suppress a notification.

### Kill and narrowing criteria

- The pilot officer does not act on reminders unprompted within the agreed window, despite concierge setup.
- The officer switches notifications off or mutes most rules.
- The only items acted on are ones the officer typed, and the officer says their existing reminder or calendar app does the same. Then the product is a to-do list: stop, or re-decide around connectors.
- No agency provides an officer, or installing is refused with no alternative.
- The prototype's follow-ups are wrong or missed so often that the author would not rely on them. Then do not ask for corporate access.
- Replay stays below its bar on real work. This drops replay from the offer. It does not end the product.
- One builder cannot keep both tracks moving. Pause the prototype first.

Stopping is a valid outcome. What survives a stop: evidence on whether officers act on proactive reminders, the item model, the approval pattern, the recorded-task format and an account of where replay breaks.

## 11. Phased rollout

| Phase | Scope | Exit gate |
|---|---|---|
| Phase 0: prove the hands | Unchanged from v2: one task recorded and replayed on a SEED MacBook against a stand-in app with synthetic data, captured on video. No model, no server | Tape shows a verified replay. Mostly built; live checks remain |
| Phase 1: prove it catches things | Officer product, no new data access. In order: (1) items, typed to-dos and the today list; (2) reminders for unfinished work, then repeating work, then check-before-due; (3) notifications and usage counts; (4) rule-based ideas; (5) the Desk adapter with its mock. Then the pilot window with one officer | Officer acts on reminders unprompted. Section 10 checked |
| Phase 2: prove it connects | If the prototype and Phase 1 justify it: corporate mail and calendar, real Desk integration, background service in GCC, approved channels, feed, model-written ideas and dashboards, shared task library, handover | Found items from corporate sources are acted on. A successor takes over a handover |
| Phase 3: the full product, consolidated | Orchestrator combining items, chat, replays, MCP tools and knowledge. Move to Desk or Harness, Muninn if it fits, Assistant Desk governance | Transfer to an enduring owner, or scale agency by agency |

**Prototype track**, alongside Phase 1, on the author's personal accounts only:

| Step | Scope | What it shows |
|---|---|---|
| P1 | Mailbox connector, read only; follow-ups as proposals | Whether follow-ups from mail are accurate enough to rely on |
| P2 | Calendar connector; open items shown before a meeting with the same people | Whether meeting context helps |
| P3 | Background service and one messaging channel | The assistant working with the laptop closed |
| P4 | Public updates in the feed, model-written ideas, generated dashboards | The full experience, for the buy-in demo |

The prototype ends with a request to connect corporate sources, backed by its accuracy and noise figures, or with a decision not to ask.

**Order for one builder.** Phase 1 steps 1 to 3 come first, because the prototype uses the same item list. Then P1. Everything else follows in the order listed, one at a time.

**Already built, ahead of its place in this order:** record, review and replay; approval and audit trail; list runs; recovery; task notes and versioning; a chat screen on a stub route. These stay. New work on them is limited to safety and correctness fixes unless the pilot officer needs more.

Each phase ends in a decision: continue, narrow or stop, judged against Section 10.

## 12. Risks

| Risk | If it happens | Mitigation |
|---|---|---|
| Too much for one builder | A wide demo where nothing is reliable | Fixed order. The prototype pauses first. The 7 Dec ask covers Phases 0 and 1 |
| Thin signals in Phase 1 | Without connectors, the assistant sees only typed items and its own activity. It looks like a to-do app | Make unfinished and repeating work good. Test the "just a to-do list" criterion openly. The prototype tests the richer signals |
| Noise | The officer switches it off | Notification cap, proposals before reminders, auto-mute, noise measured as a kill signal |
| Missed or wrong reminders | The officer relies on it and something slips, or stops trusting it | Every item shows its reason and source. The assistant does not present its list as complete |
| Instructions hidden in mail or web content | A message tries to make the assistant act | Content can only create proposals. The extraction call has no tools. No action is chosen by free text |
| Government data in the prototype | Forwarded work mail reaches a personal route or channel | Exclusion filter before any model call, separate build and store, author checks the mailbox first |
| A channel leaks content | An item title reaches a third-party app or a locked screen | Per-channel classification list, titles and due times only, option to hide names |
| The prototype flatters | Personal mail differs from corporate mail, and the author is not a typical user | Prototype figures never count as officer evidence |
| Desk turf grows | A feed, ideas and chat look like a rival workspace | Brief the Desk team before 7 Dec. Position as a layer on Desk, with chat consolidating into it |
| Consumer agents set the expectation | The demo is judged against products with more features | State the difference plainly (Appendix B). Win on being approvable, with evidence from one officer |
| The interim build becomes permanent | GRL runs its own connectors, service and chat for good | Everything interim sits behind an adapter. Consolidation is part of the Phase 3 exit |
| Replay brittleness | Replays break and cost trust | Replay is optional to the product. Checks on every step, stop and ask |
| Sensitive data in recordings or model calls | Data kept or sent that should not be | Named inputs only, cleared route only, no stored screenshots, line-by-line human review |
| Owning governance | A companion-built audit trail falls short in review | Keep it minimal; move to Assistant Desk when reachable |

## 13. Open questions and decisions needed

Owners and dates are assigned on 7 December. A recommendation is the author's starting position, not a decision.

1. **First officer.** Which agency and officer, meeting the three tests in Section 2? This blocks the pilot window, not the build.
2. **Model route.** Which route is cleared for officer data: Bedrock in GCC, the Harness or another? Who owns the clearance, and up to which classification? This blocks real chat and any model feature in the officer product. It does not block Phase 1 reminders.
3. **Inner-source and Desk access.** Can GRL reuse Desk, Harness, GovBrain and Muninn code? Does Desk offer a way for another application to send chat requests or read an officer's own history and tasks?
4. **Install and permissions path.** What approves installing the companion with notifications on the pilot officer's device? Separately, what approves accessibility and input monitoring if the officer will use replay?
5. **Desk relationship.** Who on the Desk team owns the conversation, and is the end state the assistant inside Desk, beside Desk, or both calling a shared agent?
6. **Who re-records when an interface changes.** Needed only once tasks are shared.
7. **Success measure and bars.** Is "reminders acted on unprompted" the right primary measure, and what are the bars? Recommendation: adopt Section 10 and set the numbers before the pilot window.
8. **Prototype setup.** Which model route and account pay for and process personal mail? Where does the background service run? Which Mac runs the prototype? Recommendation: a route on the author's own account whose terms exclude training on the data; the service on the author's own Mac until step P3; then a small host in an account the author names.
9. **Channels.** Which channel does the prototype use, and which channel, if any, could carry government data later? Recommendation: a messaging bot for personal data only, carrying titles and due times.
10. **Watching more.** Should the assistant ever learn from activity in other applications? Recommendation: no. It would break the no-continuous-capture rule and widen the PDPA exposure.
11. **Corporate connectors.** Which mail and calendar system, who grants access, who clears the route for its content, and what does prototype evidence need to show?
12. **Does the 7 Dec approval cover the prototype?** It uses no government data, but it uses GRL time. Recommendation: ask for it to be noted and time-boxed.

A further decision, the relationship to the Legacy Exoskeleton bet, sits in Appendix A.

## Appendix A: Relationship to Legacy Exoskeleton and the GRL portfolio

### One bet or two

v2 recommended folding the two bets together, with the companion as the product and replay as its core capability. In v3 replay is no longer the core, so the case is weaker.

Recommendation for 7 December: keep them in one bet for now, with the replay already built serving as Exoskeleton's officer-facing evidence. If reviewers want the legacy-interface capability pursued as a priority, it needs a second owner, because the assistant will take this builder's time.

### Adjacent products

| Existing product | Relationship |
|---|---|
| Desk and Pair | The assistant builds on Desk for chat and drafting. It adds tracking, reminders and, optionally, replay. Pair remains the chat assistant |
| GovTech Harness | Target runtime for the orchestrator, background work and model routing |
| Muninn | Candidate store for items, tasks and wider memory |
| GovBrain | Candidate for institutional-knowledge research, decided at the Phase 2 gate |
| Transcribe X | Meeting actions could become follow-up items. Not a Phase 1 dependency |
| Agentic AOR and Prelude | No functional overlap. Shared Harness and observability patterns only |
| Agent observability | Logs and audit records use the portfolio's tooling where it fits |

## Appendix B: Market and reference notes

Three consumer agents launched between August and September 2026: SpaceXAI's Grok Bot, Meta's Muse and OpenAI's Dots. Together they set what a personal assistant is now expected to do: reach out first, show a feed and suggestions, track goals, connect to mail and calendar, message the user and keep working while their device is off. The notes below come from launch announcements, news coverage and the author's look at Muse, not vendor documentation, and not every product has every feature.

- **Grok Bot** (SpaceXAI, 11 August 2026). Each bot gets its own cloud computer, signs into the user's apps and websites, and works through them by vision. It keeps running when the user's device is off.
- **Muse** (Meta, 8 September 2026). A personal agent with a Mac app that works on the user's files, mail, calendar and notes from a cloud virtual machine. It asks before sensitive actions.
- **Dots** (OpenAI, 29 September 2026). Always-on agents inside ChatGPT that take tasks, connect to apps and can control the user's computer.

| Capability | The companion |
|---|---|
| Reaches out first | Phase 1, from typed items and its own activity. From mail and calendar in the prototype, then Phase 2 if approved |
| Feed, idea cards, generated dashboards | Today list and rule-based ideas in Phase 1; the rest in the prototype first |
| Messaging channels | Prototype. For officers, only an approved channel |
| Works with the laptop closed | Prototype, then Phase 2. Reads and prepares only. Replay waits for the laptop |
| Connectors | Personal mail and calendar in the prototype; corporate sources need approval |
| Operates applications | By replaying a recorded task. It does not do a task it was never shown |
| Signs in with the user's passwords on a vendor computer | No |
| Wallet and payments | No |
| Approval before a commit, with an audit trail | Yes |
| Data goes only to a cleared route | Required in the officer product |
| Handover to a successor | Phase 2 |

The position: the parts of a personal assistant officers would value, in a form an agency can approve. The companion will have fewer capabilities than these products, and for longer than a prototype demo suggests.

On replay, other vendors moved the same way in November 2026: Tencent's WorkBuddy entered public beta for computer use on 20 November, and Alibaba (QwenWork) and ByteDance (Doubao Work) made similar moves. A Katonic white paper of 21 November 2026 states the accountability model this PRD uses: the agent prepares and a named officer decides.

Inside GovTech, the Employee Digital HR Concierge is the reference for the Harness pattern: an officer-facing interface, an agent on the GovTech Harness and downstream systems reached through an MCP gateway. Desk is GovTech's AI workspace for drafting, deciding and delivering, with model routing by task and workflow automation. Pair is the chat assistant, with about 98,500 monthly users and clearance up to Restricted / Sensitive Normal. The Assistant Desk suite adds governance around agents.
