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
| Decision sought on 7 Dec | Agree to continue the assistant prototype (M1 to M4) with a time limit and an end condition. It uses GRL time and the author's personal data, no government data. Confirm the relationship to the Legacy Exoskeleton bet. Name owners for the questions in Section 13. |

## What changed from v2

v2 led with record and replay: the officer teaches a task once and the companion does it. v3 leads with the assistant. Record and replay stays as one way the assistant gets work done, and is no longer the reason to adopt it.

1. **The product is a personal assistant that speaks first.** It keeps a list of what the officer has to do and what they left unfinished, and reminds them in time.
2. **Reminders about tasks come first**: work that repeats and work left half done. Follow-ups from mail and meetings come after.
3. **The full assistant includes** typed to-dos, a feed, idea cards, generated dashboards, connectors, an iOS app and work that continues with the laptop closed. A wallet and payments are out.
4. **The prototype is the main build.** It runs on the author's personal accounts, in four milestones: the core app, connectors, extras, then phone and laptop-closed work (Section 11).
5. **It builds toward Desk.** Chat and drafting belong to Desk in the end. Until Desk access is confirmed, an open-source engine, or a mock when there is no model key, sits behind an adapter.
6. **Record and replay is good to have.** The code built for it is kept, with safety fixes only. It no longer decides whether the product continues.
7. **The success measure changes** from "the officer returns to replay" to "the officer acts on what the assistant raises, without being chased".

## Executive summary

Officers carry many small obligations: the report that goes out every Monday, the batch of records stopped halfway, the reply they promised in a meeting. Today the officer's memory is the system that tracks them. Chat assistants such as Pair and Desk help once the officer asks. As far as the author knows, neither keeps track of these obligations and raises them first. The Desk team has not confirmed this (Section 13).

The Desktop AI Companion is a thin desktop app in the menu bar. It does three things, in this order:

1. **Keeps track.** One list holds what the officer typed, what repeats, what was left unfinished and, once connected, what mail and meetings left them owing.
2. **Speaks up.** It sends a reminder at the right time, says why, and lets the officer act, snooze or mute in one step. It stays quiet otherwise.
3. **Helps get it done.** From a reminder, the officer can hand the work to the assistant, for example to draft a reply. Chat builds toward Desk. Replaying a recorded task is an optional extra. Nothing consequential happens without approval.

There are two versions of one app, and they never share data:

- **The prototype** is the main build. It runs on the author's own accounts and never touches government data. It is built in four milestones: M1 the core app with chat, to-dos and reminders; M2 connectors for Gmail, Google Calendar and Google Tasks; M3 a feed, idea cards and dashboards; M4 a hosted service and an iOS app.
- **The officer version** is the same app for government data. It gets real mail, a model route and a phone channel only when each is approved by name.

The first test is the author's own use, once M2 is connected: does he act on reminders he did not type? That shows whether the assistant is worth taking further. It is not adoption evidence, because its only user is the author. Adoption evidence still needs a real officer.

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
| Officers lose track of repeating and unfinished work often enough to want reminders | No study or usage data | **Unproven. This is the central bet.** The prototype tests it on the author only, and a later officer pilot tests it for officers |
| An assistant that speaks first is what brings officers back | Author's product judgement; consumer agents are built this way | Unproven. An officer pilot tests it |
| Reminders are useful before any connector exists | No test yet | Unproven. M1 on its own is close to a to-do app (Section 12) |
| Desk and Pair do not raise an officer's obligations unprompted | Author's understanding | Assumed. Check with the Desk team before 7 Dec |
| Officers will record tasks and reuse each other's recordings | No test yet | Unproven. No longer the central bet |

No claim in this document should be read as a whole-of-government finding.

## 2. Target users

The primary user is a Singapore public officer who juggles recurring duties and follow-ups: periodic submissions, case processing, records checks, replies owed to colleagues and the public.

### Who first

**First: the author, on personal accounts only.** The prototype tests whether the assistant works: what it catches, what it gets wrong, and how often it interrupts.

**Then: one agency, one officer.** The officer must meet three tests:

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
| Remember what I have to do | One list for my tasks and the assistant's | M1 |
| Tell me before a repeating task slips | A schedule I set | M1 |
| Talk to the assistant | Chat on an interim engine, with Desk to follow | M1 (mock without a model key) |
| Draft and summarise | The assistant drafts when I ask. Desk takes over later | M1 |
| Tell me what I owe from mail | Gmail connector | M2 |
| Prepare me for meetings | Google Calendar connector | M2 |
| Keep one task list with the tools I use | Two-way sync with Google Tasks | M2 |
| Offer to help before I ask | Idea cards, each tied to an action the assistant can really do | M3 |
| Keep me current | A feed of my items and updates from public sources I choose | M3 |
| Show me where things stand | Dashboards generated from a plain request | M3 |
| Reach me away from my laptop | An iOS app | M4 |
| Keep working with the laptop closed | A hosted service | M4 |
| Tell me what I left half done in a recorded task | Unfinished and failed runs | Good to have |
| Do a repeated task in an application | Record once, replay with approval | Core built; good to have |
| Carry context across handovers | Items, notes and recorded tasks handed to a successor | Officer rollout |

A job counts as served only if the user's total effort falls, including checking and correcting what the assistant raises.

## 4. Goals and non-goals

### Goals

- Catch tasks, repeating work and promises before they slip.
- Make acting on a reminder one step.
- Learn cheaply whether the reminders are worth acting on, before asking for access to corporate data.
- Show the full assistant working on a consented personal mailbox, as the case for corporate connectors.
- Keep governance complete and out of the officer's way.

### Non-goals

- Not a wallet, in this plan. The assistant does not hold money, pay or buy.
- Not a permanent second Desk. Chat and drafting move to Desk when it is reachable.
- Not a team project-management or ticketing system. The list belongs to one officer.
- Not a new model. Models are reached through a cleared route.
- Not continuous screen watching. The assistant does not watch what the officer does in other applications.
- Not autonomous action. The assistant starts a task only when the user tells it to. It never sends or deletes outside the app without approval.
- Not a cloud computer that signs in with the officer's passwords.
- Not a rebuild of Harness, GovBrain or Muninn.
- Not a whole-of-government launch. No scale claim is made without evidence from a real officer.

## 5. Product principles

The principles are ordered. In a direct conflict, an earlier principle overrides a later one.

1. **It never acts without the user.** A reminder opens an action. It does not run it. The assistant starts a task only when told to. Anything it wants to send or change outside the app needs approval, given in the companion. The user's own edits to a synced task list sync without asking.
2. **Data goes only where it is cleared to go.** This covers models, connectors, channels and the background service. Data with no known classification goes nowhere.
3. **It speaks first, and rarely.** One morning summary and few other nudges. A noisy assistant gets switched off, and then it helps with nothing.
4. **Every nudge says why.** "You ran this the last three Mondays." The officer can act, snooze, dismiss or stop that kind of reminder in one step.
5. **It learns from work signals, not surveillance.** What the officer types, what happens inside the companion, and sources the officer connected. Nothing else.
6. **Companion first.** Opening it shows one input and a short list for today. The feed, ideas and dashboards are views the officer chooses to open. None is a workspace they must maintain.
7. **Experience first; sovereignty underneath.** Officers adopt tools because the work gets easier, not because the tool is sovereign.
8. **Designed for the slow laptop officers have.** The client costs nothing when idle. It does not poll.
9. **Prove value before integrating.** When a shared service is not reachable, build the thinnest version behind an adapter.
10. **Scope rule.** Until the 7 Dec review sets a time limit, and then within it, a feature is in scope only if it helps the assistant catch an item, remind the user about it or get it done, and belongs to M1 to M4. M1 to M4 are all must-have and are built in that order. Features that need data the officer version cannot yet reach exist only in the prototype.

## 6. User stories

Each story ends in an outcome the team can check.

**First open.** As a new officer, I open the companion and see one input and what is due today, so that I can start without setup.
Done when: with nothing yet to show, the screen says how to add a first item, and the officer adds one within two minutes.

**Add a to-do.** As a user, I type "remind me Friday to send the return", so that I do not have to hold it in my head.
Done when: the assistant shows the date it understood before saving, and the reminder arrives then.

**Be reminded of a repeating task.** As an officer, I am told a task is due because I usually run it that day.
Done when: the assistant first asks whether to remind me, says what pattern it saw, and stays quiet if I decline. A run before the due time cancels the reminder.

**Hand a task to the assistant.** As a user, I give the assistant a task, such as drafting a reply.
Done when: it starts only when I tell it to, the list shows where it has got to, and nothing leaves the app without my approval.

**Be told what is unfinished (with replay, good to have).** As an officer, I am told that yesterday's batch stopped partway, so that no row is forgotten.
Done when: the reminder says what is left, tells me to check any row whose outcome is unknown, and opens the run. It never reruns anything by itself.

**Quiet it.** As an officer, I stop a kind of reminder in one step.
Done when: it does not come back, and I can see and undo what I muted.

**Act from a reminder.** As an officer, I open a reminder and start the work: a draft, or a replay of a recorded task.
Done when: the action starts from the reminder, and every consequential step still asks for approval.

**Connect my accounts (M2).** As the prototype's user, I connect one or more accounts for each connector and label each personal or work.
Done when: I sign in myself in the browser, I can see what access each account granted, work accounts stay off, and disconnecting deletes what was derived from that account.

**Keep one task list (M2).** As the prototype's user, I edit a to-do here or in Google Tasks.
Done when: my change shows in both. A change the assistant suggests waits for my approval, and a delete in Google always asks first.

**Be told what I owe (M2).** As the prototype's user, I am told about a promise in a mail thread.
Done when: the card quotes the sentence it came from, and nothing is reminded until I accept it.

**Get an idea (M3).** As the prototype's user, I see an offer such as "draft a reply to this".
Done when: accepting it does the thing offered.

**Ask for a dashboard (M3).** As the prototype's user, I ask "show me what is overdue, by source".
Done when: a view appears that stays correct as items change, and no item contents were sent to a model to draw it.

**Get nudged away from the laptop (M4).** As the prototype's user, with the laptop closed, my phone shows a reminder and I tap "snooze".
Done when: the list on the laptop shows it snoozed when next opened. The phone cannot approve or run anything.

**Record and replay a task.** As an officer, I record a task once and replay it from a reminder or a request.
Done when: the replay checks each step before acting, completes or stops safely, and pauses for approval before anything consequential.

**Run a task over a list.** As an officer, I replay a recorded task over a spreadsheet of cases.
Done when: I approve each consequential step, the run stops at the first row that differs, and no row is submitted twice.

**Hand over to a successor.** As a departing officer, I hand over my recurring duties, open items and recorded tasks.
Done when: the successor sees what is due and why in their first week. This is an officer rollout test.

## 7. Functional requirements

"Must" means required for the milestone noted (Section 11). M1 to M4 are proven in the prototype. "Officer rollout" marks what the officer version needs when it handles government data. "With replay" marks what any record and replay offered has to meet, although replay is good to have. "Should" means required before scale beyond the pilot team. `docs/td.md` describes how each component is built.

### 7.1 Companion client

- **C-1 Must (M1).** Menu-bar or tray presence, dormant when idle: no screen capture, polling loop or background model work on the device while idle.
- **C-2 Must (M1).** On opening, one input and today's list. Chat history, tasks and other views are reached from there.
- **C-3 Must (with replay).** A live progress view while a replay runs, so the officer can watch, pause or stop.
- **C-4 Must (with replay).** One-action stop that reports what was and was not completed.
- **C-5 Should.** Keyboard invocation and return.
- **C-6 Must (M4).** An iOS app for reminders: done, snooze and dismiss. It does not drive applications. Approval from a phone is not in M4 and needs its own security design.

### 7.2 Items

An item is one thing the user may need to act on. To-dos, reminders, follow-ups, ideas and updates are all items. The list is the companion's own, so it can later replace outside task tools.

- **I-1 Must (M1).** Every item has a title, a reason it exists, a source, a state, an optional due time, an optional action and a data classification.
- **I-2 Must (M1).** The officer adds an item by typing it, with a date in plain words or from a picker. The assistant shows the date it understood.
- **I-3 Must (M1).** What the assistant infers (a learned schedule, a follow-up, an idea) and anything made from outside content starts as a proposal. It sends no reminder until accepted. Reminders about work the officer started or scheduled need no acceptance.
- **I-4 Must (M1).** Act, snooze, done, dismiss and mute are each one step.
- **I-5 Must (M1).** An item that the assistant can see is finished closes itself and says why.
- **I-6 Must (M1).** The same obligation never appears twice, and a dismissed one does not return.
- **I-7 Must (M1).** A task belongs to the user or to the assistant. The assistant starts its own task only when the user tells it to. It can propose tasks.

### 7.3 Reminders about tasks

M1 needs typed to-dos, schedules the user sets, delivery and mute. Reminders drawn from recorded tasks come with replay and are good to have. The rules are fixed and explainable. They need no model.

- **N-1 Should (with replay). Unfinished work.** A list run with rows left, or a run that stopped or failed with no later success, becomes an item. A row whose outcome is unknown is raised first, with an instruction to check it in the application, and always notifies. When the officer stopped the run or rejected a step themselves, the unfinished item sends no notification about the stop, but the task's due reminders still arrive. One task shows one reminder at a time.
- **N-2 Must (M1). Repeating work.** The user sets a schedule on a to-do. With replay, the assistant also offers a schedule when a recorded task has finished weekly or monthly at least three times.
- **N-3 Should (with replay). Check before it is due.** If a task's application changed and the task is due soon, say so early.
- **N-4 Must (M1). Delivery.** A system notification at the due time, a morning summary on days with something due, and a cap on other nudges. A time the officer set themselves is always honoured.
- **N-5 Must (M1).** A reminder about something already done is cancelled before it is sent.
- **N-6 Must (M1).** Two dismissals in a row of the same kind of reminder for the same task or repeating to-do mutes it, and the assistant says so. A reminder to check a row whose outcome is unknown cannot be dismissed or muted.
- **N-7 Must (M1).** The officer can hide item names from notifications, so a locked screen shows nothing sensitive.

A reminder built on companion activity only knows about work done through the companion. A task the officer did by hand is invisible to it. The officer marks the item done, and the assistant does not claim the task was not done.

### 7.4 Feed, ideas and dashboards

- **F-1 Must (M1).** A today list ordered by fixed rules: unknown outcomes, overdue, due today, proposals.
- **F-2 Must (M3).** A feed that adds updates from public sources the officer picks, and ideas. Each card can be discussed in chat.
- **F-3 Must (M3).** An idea card offers one action from a fixed set the assistant can perform, such as make this repeat, record this task, draft a reply or build a dashboard. At most three ideas are open at once.
- **F-4 Must (M3).** The officer asks for a dashboard in plain words. The model returns a description of the view from a fixed set of parts. The companion draws it from local data. The model never returns code, and does not see the rows.

### 7.5 Connectors

- **X-1 Must (M2).** Connectors for Gmail first, then Google Calendar and Google Tasks. The user signs in themselves. The companion never sees a password. Gmail and Calendar are read-only. One connector holds several accounts, each labelled personal or work. Work accounts stay off until approved.
- **X-2 Must (M2).** Propose follow-ups from mail: what the user owes and what they are owed, each with the sentence it came from. Message bodies are not stored.
- **X-3 Must (M2).** Exclude work mail before any model call: government and school addresses, a domain list the user can edit, and threads marked Restricted, Official (Closed) or Sensitive. Read only mail from the day of connection. Before the first model call, show what would be sent.
- **X-4 Must (M2).** A settings screen that lists each connected account and its access, pauses everything, and disconnects with deletion of derived data.
- **X-5 Must (all).** Content from a connector is untrusted. It can create a proposal. It cannot run, send, approve or open anything.
- **X-6 Must (officer rollout).** Corporate mail and calendar connectors, only after the owner and clearance are named (Section 13).
- **X-7 Should (consolidation).** Agency systems with APIs, through the MCP gateway.
- **X-8 Must (M2).** Google Tasks syncs both ways from the start. The user's own edits, in either place, sync without asking. A change the assistant makes or suggests needs approval before it reaches Google. Deleting a task in Google always asks first. An item never moves from one account to another without the user choosing it.

### 7.6 Background work and messaging channels

- **B-1 Must (M4).** A hosted service keeps working with the laptop closed: it syncs connectors, raises due reminders, fetches public updates and prepares drafts. It prepares a draft only for a task the user told it to start.
- **B-2 Must (all).** Background work only reads, prepares, and syncs the user's own task edits. It does not send mail, approve or replay, or make a change in a connected system that the user did not make or approve. Replay needs the device, so such items wait as "ready when you open".
- **B-3 Must (M2).** A spending cap on background model calls, and one switch that stops all background work.
- **G-1 Must (M4).** The phone channel is the iOS app. It sends reminders and accepts done, snooze and dismiss. Item names are hidden from phone notifications unless the user turns them on.
- **G-2 Must (all).** Each channel has a list of data classifications it may carry. The list starts empty. A push service outside government never carries government data.
- **G-3 Must (all).** A channel cannot approve a step or start a replay.

### 7.7 Chat, Desk and the router

- **O-1 Must (M1).** Route each request to a to-do, chat or a recorded task, and say which when asked.
- **O-2 Must (M1).** Ask a clarifying question when required inputs or a date are missing, instead of guessing.
- **O-3 Should (needs a model).** Offer to record a task the officer describes and the companion cannot yet do.
- **O-4 Must (consolidation).** Combine items, notes, MCP tools, knowledge and replays in one turn, following the Harness pattern (Appendix B).
- **O-5 Must (M1).** Chat and drafting sit behind a Desk adapter. Until Desk access is confirmed, an open-source agent engine runs behind it, with shell and file tools off. Nothing depends on Desk offering a particular interface, and the companion does not scrape Desk's web pages.
- **O-6 Must (M1).** The user brings their own model API key. Without a key, chat answers with a mock and says so. Signing in with a Claude.ai account is not planned, because Anthropic requires its prior approval.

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

- **L-1 Must (with replay).** Store tasks with owner, team, target application, version, last-verified date and history. On the device first, then shared at officer rollout.
- **L-2 Must (officer rollout).** Share a task with a named team. Recipients review it before replaying.
- **L-3 Must (officer rollout).** Version tasks and flag them when an interface changes.
- **L-4 Should.** Show reuse.

### 7.11 Approval and audit trail

- **A-1 Must (with replay).** Before a consequential step, show what will happen, where, with what data and what cannot be undone. Wait for approval or rejection.
- **A-2 Must (with replay).** Record approvals, rejections, runs and outcomes in an append-only audit trail. Connecting or disconnecting a source or channel is recorded too.
- **A-3 Must (with replay).** Keep the audit trail and agent registration in a shape that moves to Assistant Desk governance.
- **A-4 Must (with replay).** The owning team and auditors can retrieve it, without it becoming the officer's daily workflow.

### 7.12 Memory

- **M-1 Must (officer rollout).** Attach notes and decisions to tasks and items.
- **M-2 Must (officer rollout).** Hand over items, tasks and notes to a named successor, recorded in the audit trail.
- **M-3 Must (officer rollout).** Memory is scoped to the officer and team, never shared across agencies by default.
- **M-4 Should (consolidation).** Wider memory of the officer, on Muninn if it is reachable and covers human work.

### 7.13 Model access

- **P-1 Must.** Every model call goes through one adapter, so the route changes by configuration.
- **P-2 Must.** The route is cleared for the classification of the data sent. Nothing above its clearance is sent. The app never holds model credentials. A user's own key stays in the device keychain and is used only by the shell's native process, which checks each request against an allowlist before it sends it (`docs/td.md` Section 3.3, decision 0009). The app window and the background process never hold it. A user's own key does not clear work data.
- **P-3 Should.** Move to the Harness route when accessible.

The reminder rules need no model.

### 7.14 Knowledge

- **K-1 Must (officer rollout gate).** Decide whether research over institutional knowledge is in scope, through GovBrain if reachable. The companion builds no index of agency knowledge before that.

## 8. Architecture and integrations

```
 sources                          the assistant                          the officer
 typed to-dos ─────────────┐
 companion activity ───────┤── rules ──▶  items  ──▶ today, feed, notifications, channel
 connectors ───────────────┤── model ──▶  (one list)           │
 public updates ───────────┘                                   ▼  user chooses to act
                                          draft or chat (Desk adapter)  |  replay (approval gate, audit trail)
```

The one list is the centre. A new source adds a way to create items. A new surface adds a way to see them. Neither can act without the officer.

**Where it runs.** Through M3, the app and a small local background process run on the Mac. Reminders need no model or server. In M4 the background process moves to a hosted service, so it keeps going with the laptop closed. The officer version uses a government-hosted service and a cleared route. The technical design gives the detail.

### Build now, consolidate later

| Component | Now | Consolidation target |
|---|---|---|
| Item list, reminder rules, today view | Build (GRL) | Stays GRL |
| Notifications | Build (GRL) on the operating system's notifications | Stays GRL |
| Chat and drafting | Desk adapter, with an open-source engine or a mock behind it | Desk, or a shared Harness agent |
| Connectors | Build for the prototype only | The MCP gateway or an approved corporate connector |
| Background service and phone app | Build for the prototype only | Harness, or a GCC service and an approved channel |
| Recorder and replay | Core built (GRL) | Stays GRL; the Exoskeleton capability |
| Task library | On the device, then a shared store | Muninn, if it fits |
| Audit trail and agent registration | Minimal and append-only | Assistant Desk governance |
| Model access | A cleared route behind one adapter | Harness routing |
| Institutional knowledge | Not built before the officer rollout decision | GovBrain |

Where inner-source code for Desk, Harness, GovBrain or Muninn is accessible, the companion reuses it. No plan depends on that access until it is granted.

## 9. Constraints

- **Two versions, kept apart.** The prototype has its own build and its own data store. It uses only the author's personal accounts and synthetic data. No government data or officer data goes into it, and work accounts stay off until approved. The mail filter (X-3) reduces the risk of forwarded work mail but cannot remove it. With real data it runs on a personal Mac.
- **Before real data.** M1 is built and tested on made-up data. Before the author's own key is used on real information, he chooses the model account and checks its data terms. Real mail and Google Tasks also need the Mac, GovTech device policy and GRL's data governance view on other people's mail.
- **Public repository.** The prototype's code lives in this repository. No mail content, tokens, keys, real fixtures or screenshots of personal data are committed.
- **No COMET.** No milestone depends on the managed COMET laptop.
- **Permissions.** The core app needs notification permission. Accessibility and input monitoring are needed only for record and replay.
- **Slow-laptop rules.** No polling and no continuous capture on the device. Event-based capture only while recording. Breaking a rule needs a written exception in `docs/decisions/`.
- **Data.** Recordings store named inputs, not values. Connector message bodies are not stored. Live data goes only to a cleared route. Screenshots are never stored.
- **Capacity.** One builder. Building starts when the author approves the issue list and does not wait for the 7 Dec review. That spends GRL time before the review agrees to it, and the review may change the plan. Everything in this document cannot be built by 7 December.

## 10. Success metrics and kill criteria

Lines of code, features shipped and demo count are not success measures.

### The prototype bar

The window is four weeks, and starts once M2 reads real accounts. The author is the user. A "found" reminder is one for an item the user did not type here or in Google Tasks. Marking it done counts as acting, because work done by hand is invisible. These numbers are starting values with no evidence behind them.

| Result | Condition |
|---|---|
| Pass | At least 60% of found reminders are done or acted on by the end of the next working day; notifications stay on; at most one rule is muted; the app is opened on at least 3 of 5 working days in weeks 3 and 4 |
| Stop | Under 30% of found reminders are done or acted on by the end of the next working day |
| Narrow | Anything between |
| No result | Fewer than 10 found reminders were delivered |

A pass supports continuing and asking for corporate access. It is not adoption evidence. A reminder about a proposed follow-up counts only after the user accepts the proposal, so the weekly review also records how many proposals were rejected as wrong.

### Signals for an officer pilot

| Signal | What counts as success | Measured how |
|---|---|---|
| **Reminders acted on** (primary) | The officer acts on found reminders, unprompted | Same definition as above. Bars set before the pilot window |
| Noise | Few dismissals; notifications stay on | Share dismissed, rules muted, notifications switched off |
| Caught | The officer names items that would otherwise have been late or missed | Weekly check-in. Self-report, so it only supports the primary signal |
| Return | The officer opens or acts on most working days without being chased | Usage log. Stated enthusiasm does not count |
| Partner access | A named agency gives one officer | Before the pilot window starts |
| Install approval | The companion may run on the officer's device | Written approval, or a dated decision with conditions |
| Replay reliability | If the pilot uses replay, it meets the agreed bar with failed runs included | Replay log, and the harness on stand-in apps |

The usage log stays content-free: counts of events such as reminder delivered, acted, snoozed, dismissed and muted. "Delivered" is approximate, because the operating system can suppress a notification.

### Kill and narrowing criteria

- The prototype misses its bar, or its follow-ups are wrong or missed so often that the author would not rely on them. Then do not ask for corporate access.
- The only items acted on are ones the user typed, and their existing reminder or calendar app does the same. Then the product is a to-do list: stop.
- A pilot officer does not act on reminders unprompted, switches notifications off or mutes most rules.
- No agency provides an officer, or installing is refused with no alternative.
- Replay stays below its bar on real work. This drops replay from the offer. It does not end the product.

Stopping is a valid outcome. What survives a stop: evidence on whether proactive reminders get acted on, the item model, the approval pattern, the recorded-task format and an account of where replay breaks.

## 11. Phased rollout

The prototype is built in four milestones, in this order. All four are must-have. M4 is built last.

| Milestone | Scope | Exit check |
|---|---|---|
| M1: Core | Mac app with chat, one task list for the user and the assistant, today view, schedules and notifications. The user's own model key, with a mock without one. A trial of an open-source chat engine. Emil Kowalski's design skills for the UI | A reminder set in plain words arrives, and a task handed to the assistant starts only on request |
| M2: Connectors | Gmail first, then Google Calendar and Google Tasks (two-way). Several accounts per connector | The connectors work on the author's accounts. The four-week prototype bar (Section 10) then runs as a separate check |
| M3: Extras | Feed with public updates, idea cards, generated dashboards | Whether it is useful enough to show and take further |
| M4: Always on | Hosted background service and an iOS app | A reminder reaches the phone with the laptop closed |

The four-week window runs alongside M3, and M3 does not wait for it. Each milestone ends in a decision: continue, narrow or stop.

**After the prototype.** These need a decision backed by its evidence, and have no dates:

| Stage | Scope | Exit gate |
|---|---|---|
| Officer pilot | The officer version on one officer's device, first with no new data access | Section 10 officer signals |
| Officer rollout | Corporate mail and calendar, real Desk integration, a government-hosted service, approved channels, shared task library, handover | Found items from corporate sources are acted on |
| Consolidation | Orchestrator combining items, chat, replays, MCP tools and knowledge. Move to Desk or Harness, Muninn if it fits, Assistant Desk governance | Transfer to an enduring owner, or scale agency by agency |

**Good to have, already built:** record, review and replay; approval and audit trail; list runs; recovery; task notes and versioning. A chat screen on a stub route also exists. The recorder work stays, with safety fixes only. The earlier Phase 0 video of a replay no longer blocks any assistant work.

## 12. Risks

| Risk | If it happens | Mitigation |
|---|---|---|
| Too much for one builder | A wide demo where nothing is reliable | Fixed milestone order, one at a time. A time limit set at the 7 Dec review |
| Building before the review | Time is spent on a plan the review changes or declines | Accepted by the author. M1 is useful on its own. Show it on 7 Dec and ask to continue |
| M1 is only a to-do app | Nothing found by the assistant until mail connects | Judge the product from M2. Keep M1 small |
| Noise | The user switches it off | Notification cap, proposals before reminders, auto-mute, noise measured as a kill signal |
| Missed or wrong reminders | Something slips, or trust is lost | Every item shows its reason and source. The assistant does not present its list as complete |
| Two-way sync damages a task list | Tasks are changed or deleted wrongly | Deletes ask first, agent changes need approval, conflicts ask the user, sync is tested on made-up lists first |
| Instructions hidden in mail or web content | A message tries to make the assistant act | Content can only create proposals. The calls that read it have no tools. No action is chosen by free text |
| The chat engine can run commands | A prompt reaches the file system or a shell | Shell and file tools off, and a test that proves it |
| Government data in the prototype | Forwarded work mail reaches a personal route | Work-mail filter and a preview before any model call, work accounts off, separate build and store |
| A user's model key leaks | Cost, and access to the account | Keychain only, used by the shell's native process after an allowlist check, never logged |
| The phone channel leaks content | A title reaches a locked screen or a push service | Names hidden by default, titles and due times only, personal data only |
| The prototype flatters | Personal mail differs from corporate mail, and the author is not a typical user | Prototype figures never count as officer evidence |
| Desk turf grows | A feed, ideas and chat look like a rival workspace | Brief the Desk team. Keep chat behind the adapter so it can move to Desk |
| Consumer agents set the expectation | The demo is judged against products with more features | State the difference plainly (Appendix B). Win on being approvable |
| The interim build becomes permanent | GRL runs its own connectors, service and chat for good | Everything interim sits behind an adapter. Consolidation is a stated stage |
| Sensitive data in recordings or model calls | Data kept or sent that should not be | Named inputs only, cleared route only, no stored screenshots, line-by-line human review before any real account or data |

## 13. Open questions and decisions needed

Owners and dates are assigned on 7 December. A recommendation is the author's starting position, not a decision.

1. **First officer.** Which agency and officer, meeting the three tests in Section 2? This blocks the officer pilot, not the prototype.
2. **Model route.** Which route is cleared for officer data: Bedrock in GCC, the Harness, the GovTech AI platform or another? Who owns the clearance, and up to which classification? This blocks any model feature in the officer version.
3. **Inner-source and Desk access.** Can GRL reuse Desk, Harness, GovBrain and Muninn code? Does Desk offer a way for another application to send chat requests or read an officer's own history and tasks?
4. **Install and permissions path.** What approves installing the companion with notifications on an officer's device? Separately, what approves accessibility and input monitoring for replay?
5. **Desk relationship.** Who on the Desk team owns the conversation? Do they plan reminders, or mail and calendar connectors? Can another app open Desk with a prefilled prompt? Which model route are they cleared to use? Is the end state the assistant inside Desk, beside it, or both calling a shared agent?
6. **Who re-records when an interface changes.** Needed only once tasks are shared.
7. **Success measure and bars.** The author accepted the prototype bar in Section 10 on 30 November. The review may change it. Officer pilot bars are set before that pilot.
8. **Prototype setup.** Decided: the user's own API key, a local background process through M3, and a personal Mac for real data. Open: which model account processes personal mail, its retention and training terms, where the M4 service is hosted, and how wider bring-your-own-key and sign-in should work. Using a personal account is the author's explicit choice and is not yet made.
9. **Channels.** Decided: the prototype's phone channel is an iOS app in M4, and there is no messaging bot. Open: the Apple developer account, and which channel could ever carry government data.
10. **Watching more.** Should the assistant ever learn from activity in other applications? Recommendation: no. It would break the no-continuous-capture rule and widen the PDPA exposure.
11. **Corporate connectors.** Which mail and calendar system, who grants access, who clears the route for its content, and what does prototype evidence need to show?
12. **What does the 7 Dec review agree to?** Recommendation: continue the prototype with a time limit and the end condition in Section 10. Building starts when the issue list is approved, before this review.

A further decision, the relationship to the Legacy Exoskeleton bet, sits in Appendix A.

## Appendix A: Relationship to Legacy Exoskeleton and the GRL portfolio

### One bet or two

v2 recommended folding the two bets together, with the companion as the product and replay as its core capability. In v3 replay is good to have and is in none of M1 to M4, so the case for one bet is weaker.

Recommendation for 7 December: record them as one bet for now, with replay frozen at safety fixes and what is built serving as Exoskeleton's officer-facing evidence. If reviewers want the legacy-interface capability pursued, it needs a second owner.

### Adjacent products

| Existing product | Relationship |
|---|---|
| Desk and Pair | The assistant builds on Desk for chat and drafting. It adds tracking, reminders and, optionally, replay. Pair remains the chat assistant |
| GovTech Harness | Target runtime for the orchestrator, background work and model routing |
| Muninn | Candidate store for items, tasks and wider memory |
| GovBrain | Candidate for institutional-knowledge research, decided at officer rollout |
| Transcribe X | Meeting actions could become follow-up items. Not a dependency of M1 to M4 |
| Agentic AOR and Prelude | No functional overlap. Shared Harness and observability patterns only |
| Agent observability | Logs and audit records use the portfolio's tooling where it fits |

## Appendix B: Market and reference notes

Three consumer agents launched between August and September 2026: SpaceXAI's Grok Bot, Meta's Muse and OpenAI's Dots. Together they set what a personal assistant is now expected to do: reach out first, show a feed and suggestions, track goals, connect to mail and calendar, message the user and keep working while their device is off. The notes below come from launch announcements, news coverage and the author's look at Muse, not vendor documentation, and not every product has every feature.

- **Grok Bot** (SpaceXAI, 11 August 2026). Each bot gets its own cloud computer, signs into the user's apps and websites, and works through them by vision. It keeps running when the user's device is off.
- **Muse** (Meta, 8 September 2026). A personal agent with a Mac app that works on the user's files, mail, calendar and notes from a cloud virtual machine. It asks before sensitive actions.
- **Dots** (OpenAI, 29 September 2026). Always-on agents inside ChatGPT that take tasks, connect to apps and can control the user's computer.

| Capability | The companion |
|---|---|
| Reaches out first | From the user's own tasks in M1, and from mail and calendar in M2 |
| Feed, idea cards, generated dashboards | M3 |
| Messaging channels | An iOS app in M4 instead. For officers, only an approved channel |
| Works with the laptop closed | M4. Reads, prepares and syncs the user's own edits. Replay waits for the laptop |
| Connectors | Personal Gmail, Google Calendar and Google Tasks in M2; corporate sources need approval |
| Operates applications | By replaying a recorded task. It does not do a task it was never shown |
| Signs in with the user's passwords on a vendor computer | No |
| Wallet and payments | No |
| Approval before a commit, with an audit trail | Yes |
| Data goes only to a cleared route | Required in the officer version |
| Handover to a successor | Officer rollout |

The position: the parts of a personal assistant officers would value, in a form an agency can approve. The companion will have fewer capabilities than these products, and for longer than a prototype demo suggests.

On replay, other vendors moved the same way in November 2026: Tencent's WorkBuddy entered public beta for computer use on 20 November, and Alibaba (QwenWork) and ByteDance (Doubao Work) made similar moves. A Katonic white paper of 21 November 2026 states the accountability model this PRD uses: the agent prepares and a named officer decides.

Inside GovTech, the Employee Digital HR Concierge is the reference for the Harness pattern: an officer-facing interface, an agent on the GovTech Harness and downstream systems reached through an MCP gateway. Desk is GovTech's AI workspace for drafting, deciding and delivering, with model routing by task and workflow automation. Pair is the chat assistant, with about 98,500 monthly users and clearance up to Restricted / Sensitive Normal. The Assistant Desk suite adds governance around agents.
