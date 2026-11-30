# Desktop AI Companion: Technical Design

| Field | Detail |
|---|---|
| Author | Shin, Pilot, Giant Robot Lab (GRL) |
| Date | 30 November 2026 |
| Status | Draft v2, for review alongside PRD v3 |
| Product requirements | `docs/prd.md`. Requirement IDs (R-2, E-5 and so on) refer to it |

This document says how the companion is built: the item list and reminder rules, connectors, background work, channels, the recorded-task format and replay, where data goes, and what each phase builds. Choices marked **Recommended** still need a decision record in `docs/decisions/` before code depends on them.

PRD v3 makes the product an assistant first. Sections 2A to 2I design the assistant. Sections 3 to 8 keep their numbers, because code and decision records cite them. Record and replay (Sections 4 to 6) is one way the assistant gets work done.

**Built today:** the shell, executor, local store, record and replay, approval and audit trail, list runs, recovery, task notes and versioning, and chat against a stub route. **Not built:** everything in Sections 2A to 2I, and the companion service as a deployed service.

## 1. Design goals

1. **A reminder is explainable and arrives once.** Phase 1 rules are fixed code with a stated reason, and running them again changes nothing.
2. **Replay is reliable on slow managed laptops.** Elements are found by what they are (role and label), not where they sit on screen. Every step waits for a verified state.
3. **Stored recordings hold no personal data.** Typed values become named inputs at capture. The recording keeps the name, never the value.
4. **The client costs nothing when idle.** No event taps, observers, timers or model calls while the officer is not recording or replaying. Reminders are scheduled with the operating system (Section 2C).
5. **Every interim component sits behind an adapter.** Model route, chat backend, task store and audit store each change by configuration, so consolidation with Harness, Muninn or Assistant Desk is a swap, not a rewrite.
6. **One person can build Phase 0 and Phase 1.** Few moving parts. Phase 0 has no server and no model, and Phase 1 reminders need neither.

## 2. System overview

```
┌──────────────────────── officer's machine ────────────────────────┐
│                                                                    │
│  shell app (menu bar, one input, today list, progress, approvals)  │
│     │  reminder rules ─▶ item list ─▶ OS notifications              │
│     │  JSON-RPC over stdio                                         │
│  executor process (native: recorder + replay + resolver)           │
│     │  accessibility API + input events                            │
│  target apps (browser, spreadsheet, mail, agency desktop clients)  │
│                                                                    │
│  local store (SQLite): items, tasks, run log, audit, chat history  │
└────────────────────────────┬───────────────────────────────────────┘
                             │ HTTPS, officer's sign-in (Phase 1)
┌────────────────────────────┴───────────── GCC ─────────────────────┐
│  companion service: model adapter, chat backend, audit sync,       │
│  agent registration; later task and item sync, connectors,         │
│  background worker, channels                                       │
│     │                                                              │
│  cleared model route (Bedrock in GCC, or Harness)                  │
└────────────────────────────────────────────────────────────────────┘
```

The client never holds model credentials. All model calls go through the companion service, which holds the route's credentials and enforces the classification ceiling.

There are two deployments, and they share code but no data:

| | Officer product | Prototype |
|---|---|---|
| Users | Officers | The author only |
| Data | Government data | The author's personal mail and calendar, and synthetic data. No government data |
| Local store | Its own | A separate file and key, chosen by build profile |
| Service | GCC, once it exists | The author's own Mac, then a small host (PRD Section 13, question 8) |
| Model route | A cleared route | Its own route and ceiling configuration, never shared with the officer product |
| Connectors, channels, background work | None before approval | Yes |

Classification gains a `personal` value for the prototype. It is not a rung on the government ladder: the prototype route accepts `personal` and `synthetic` only, and an officer route refuses `personal`.

## 2A. Items: the one list

Everything the assistant raises is an item. To-dos, reminders, follow-ups, ideas and updates differ by `kind`, not by table or code path. A new source only has to produce items. A new view or channel only has to show them.

```
item
  id           text
  kind         todo | task_due | unfinished | needs_check | follow_up | idea | update
  title        text, shown in lists and, unless hidden, in notifications
  why          text, one line: "You ran this the last 3 Mondays"
  rule         which rule or connector made it
  subject      what it is about: a task id, to-do series id, run id, thread id or feed URL
  dedupe_key   unique, e.g. todo:<id>, unfinished:run_51, check:run_51:8, due:tsk_8f2c:2026-12-07,
               idea:repeat:<title hash>, followup:gmail:<thread>:<message>
  state        proposed | open | snoozed | done | dismissed | expired
  due_at       time or null
  snooze_until time or null
  action       none | open_task | open_list_run | draft | open_link | build_dashboard | record_task | set_schedule, plus a reference
  classification   from the source; unknown is treated as above every ceiling
  created_at, updated_at

item_events    item, at, event, via (shell | rule | channel). Append only
rule_state     rule, subject (task id or to-do series id), schedule, dismiss_streak, muted
notifications  item, fire_at, state (scheduled | cancelled)
```

States:

| From | To | When |
|---|---|---|
| proposed | open | Accepted |
| proposed | dismissed, expired | Dismissed, or unanswered for 14 days |
| open | snoozed | Snoozed |
| snoozed | open | The snooze time passes |
| open, snoozed | done | The officer marks it done, or a rule sees it finish |
| open, snoozed | dismissed | Dismissed |
| open, snoozed | expired | The next period's item replaces a `task_due` item, or an update is 14 days old |
| done, dismissed | its earlier state | Undo, offered in the list until the item is purged |

The 14 days are starting values. An undo is an event (`undone`) like any other.

Rules the store enforces:

- An item the officer typed starts `open`. So do reminders about work the officer started or scheduled: unfinished, needs-check and due items. A learned schedule, a follow-up, an idea and an update start `proposed`. So does anything made from outside content.
- A `proposed` item has no notification.
- Writing items is an upsert on `dedupe_key`. A rule can run any number of times, or crash halfway and run again, and the list ends up the same. A dismissed key stays dismissed unless the officer undoes it. A typed to-do with the same title as an open one prompts "you already have this" before it is added.
- An action is a button. No rule, notification, connector or channel runs one. `open_task` leads to the normal replay path, which asks for inputs and approval. `open_list_run` leads to the existing recovery screen (Section 6).
- The action type is chosen by code from the closed set above. Text from a model or a message never names it.

Items live in the encrypted local store. Done, dismissed and expired items are purged after 90 days, a starting value. Their `dedupe_key` is kept so they do not return.

## 2B. Reminder rules

This is the core of Phase 1. A rule is a pure function from a snapshot of the store and the current time to the items and notifications that should exist. It needs no model, no network and no new permission. Tests drive it with a fake clock.

**When rules run:** at app launch, when a run ends, when a list-run row changes state, when a task is saved or its verification state changes, when an item changes, when the canvas opens and when the Mac wakes. They never run on a repeating timer. Anything due in the future is computed at the time of the event and scheduled (Section 2C).

| Rule | Fires when | Item | Closes when |
|---|---|---|---|
| `unfinished_list` | A list run has not ended, is not going, and rows remain | `open`: "Finish <task>: 3 of 12 rows left" | The list run ends |
| `check_row` | A list run that is not going has a row in `unknown` | `open`: "Check row 8 in the application first", ranked at the top. One per row. It can be snoozed, but not dismissed or muted | The officer answers the row on the recovery screen |
| `unfinished_run` | The latest single run of a task is `stopped`, or still `running` with no process behind it | `open`: "<task> did not finish", or "You stopped <task>" when the officer stopped or rejected it. Either says the run may have partly acted, and to check the application | A run of the task that ends later finishes, or the officer marks it done |
| `repeat_offer` | Finished runs on at least three dates show a weekly or monthly pattern | `proposed`: "You ran <task> on the last 3 Mondays. Remind you?" | Accepted (stores a schedule) or dismissed |
| `task_due` | A schedule exists, for a task or a to-do series | One `open` item for the next period, `due_at` set | For a task, a run finishes inside the window. For either, the officer marks it done |
| `needs_check` | A task is marked `needs_verification` (verification state, already stored) and is due within 3 days | `open`: "<task>'s application changed. Check it before Monday" | A run of a newer or re-verified version finishes |
| `typed` | The officer adds a to-do | `open`, with the date they confirmed | The officer marks it done |

**One reminder per task.** When several rules apply to one task, the highest shows, in this order: `check_row`, `unfinished_list` or `unfinished_run`, `needs_check`, `task_due`. The lower items stay in the store, hidden and with no notification, and appear when the higher one closes. A hidden item keeps its state. When `needs_check` or an unfinished item hides a due item, it takes the earlier due time.

**A deliberate stop is quiet.** When the officer stopped a run or rejected an approval, the unfinished item appears in the list and sends no notification. Earlier steps may have acted, so the list still shows it. A divergence, an error or a crash sends one.

**Schedules.** A schedule belongs to a task or to a to-do series. Setting one on a typed to-do creates the series from it. Each period has its own item, keyed by subject and date.

The patterns, exactly:

- **Weekly:** the two latest gaps between run dates are each 6 to 8 days. The next due date is the same weekday as most of those runs.
- **Monthly:** the two latest gaps are each 28 to 33 days. The next due date is the same day of the month, or the last day when the month is shorter.
- A due time defaults to 09:00. The officer can change it.
- A finished run that ended up to 2 days before the due date satisfies that period.
- Public holidays are not handled. The officer can snooze.

These numbers are starting values in one config file. They are guesses to be tuned in the pilot.

Where the signals come from: `runs`, `run_items`, the verification tables and `tasks`. The tables exist today, but Phase 1 has to add three things:

- **`runs.ended_at`.** A run stores only `started_at`, and a resumed list run keeps it. Every "finishes" and "ends later" test above uses `ended_at`, set each time a run stops. Older rows have none, so rules read `started_at` for them. The weekly and monthly patterns use the date a finished run ended.
- **`runs.end_reason`**: `officer_stop`, `rejected`, `diverged` or `error`. A single run is recorded today as `finished`, `refused` or `stopped`, and a rejected approval, an officer's stop, a divergence and a lost executor are all `stopped`. A `refused` run raises nothing. With no reason, a stopped run is treated as an error.
- **A lock for single runs.** List runs hold a file lock while they run. Single runs do not, so a crashed one stays `running`.

Whether a run is going is read while building the snapshot, not inside a rule. The only way to read the lock is to take it for a moment, so `lease_run` retries briefly before refusing. Otherwise a check could make a resume in another window fail. `runs.inputs_source` can name a file, so no rule copies it into an item. A run that diverged may already have acted, so the wording never says nothing happened (the same rule as `ReplayReport`).

**What Phase 1 cannot see.** These rules know only about typed items and work run through the companion. A task done by hand leaves no signal, so a `task_due` item can be wrong. The officer marks it done, and the item never claims the work was not done. An officer who records nothing gets typed to-dos only. This is the main product risk in Phase 1 (PRD Section 12).

**Mute.** Two dismissals in a row for the same rule and task (or to-do series) set `muted`, and a line in the list says so with an undo. Doing the item resets the count. Settings lists every muted rule. `check_row` cannot be muted, because the row may already have been submitted.

**Typed to-dos.** The one input already routes requests. A line that starts "remind me" or ends in a recognised date becomes a to-do. A local parser handles simple forms ("Friday", "tomorrow 3pm", "5 Dec"). The confirm card shows the title and the date it understood. Anything else gets a date picker. No model is involved.

## 2C. Delivering reminders without waking the laptop

**Recommended:** the operating system holds and fires each reminder. On macOS this is `UNUserNotificationCenter` with a calendar trigger. The companion schedules a notification when it computes a due time and cancels it when the item closes. No process timer runs, and a pending notification still fires if the app has quit.

This needs a spike first, ending in a decision record:

- The app runs unbundled today. The notification centre needs an app bundle, and signing may matter.
- Check whether Tauri's notification plugin schedules future notifications on macOS. If it does not, add a small native call.
- Check how many pending notifications the system keeps, and what happens after a restart and a missed time.

**Fallback** if the spike fails: one one-shot timer set to the next due time, reset on every change and on wake. It does not poll, but it breaks "no timers while idle", so it needs a written performance exception. Reminders would then fire only while the app runs.

Limits:

- A morning summary at 09:00 on working weekdays that have something due: "3 things due today".
- At most two other nudges a day that the assistant chose. Times the officer set are outside the cap. The rest wait in the list.
- Quiet hours are configurable. The system's Focus modes apply as usual.
- A notification carries the item title and nothing else. With "hide names" on, it says "1 thing due".
- Clicking it opens the canvas on that item. A notification has no button that runs anything.
- Every change recomputes the schedule. The plan is capped per day when it is built, because no code runs when a notification fires.

The usage log gains content-free events: `reminder_delivered`, `item_acted`, `item_snoozed`, `item_dismissed`, `rule_muted`. A reminder counts as delivered when its time passed and it was not cancelled. This overcounts when the system suppressed it, and the pilot report says so.

## 2D. Today, feed, ideas and dashboards

**Today** (Phase 1) is a fixed ordering of items: unknown outcomes, overdue, due today, proposals. No model ranks it.

**Feed** (prototype) is the same list plus `update` and `idea` items. Each card has act, snooze, dismiss and discuss. Discuss opens chat with the card's text, which sends that text to the model under the card's classification. For updates, the user picks public RSS or Atom sources and topics. The service fetches them, removes repeats by URL, summarises with the model and adds a limited number a day. Updates never raise a notification.

**Ideas.** Each idea offers one action from the closed set in Section 2A, so the assistant cannot offer what it cannot do. At most three are open.

| Idea (Phase 1, rules) | Fires when | Action |
|---|---|---|
| Make it repeat | The officer typed the same to-do title three times | `set_schedule` |
| Record it | The officer has marked a repeating to-do done three times, and no recorded task is linked to it | `record_task` |

"The same title" means equal after lowercasing and collapsing spaces. Noticing that a free-text request describes a task worth recording (O-3) needs a model, so it is not a Phase 1 rule.

In the prototype the model may also propose ideas from connected items. Code checks the action type and its reference, and drops anything else.

**Dashboards** (prototype). The user asks in plain words. The model returns a view description, never HTML or code:

```json
{ "title": "Overdue by source",
  "widgets": [
    { "kind": "count", "from": "items", "where": { "state": "open", "overdue": true } },
    { "kind": "table", "from": "items", "where": { "state": "open", "overdue": true }, "group_by": "rule" }
  ] }
```

- Widgets are `count`, `list`, `table` and `timeline`, over `items` and `runs`, with a fixed list of fields and filters.
- The model gets the request and the field list. It gets no rows. The request text itself can hold personal data, so it follows the classification rules.
- The service and the shell each validate the description and reject anything unknown.
- The shell draws it from local data with text nodes only. It is saved and redraws without a model.

## 2E. Connectors

Connectors exist only in the prototype until PRD Section 13 question 11 is answered.

```
connector
  describe()    id, access requested (read only), classification of what it returns
  sync(cursor)  candidates, new cursor
  disconnect()  revoke and delete the token, delete derived items
```

A connector returns candidate items. It writes through the same upsert as the rules.

**Where they run.** In the companion service, so they keep working with the laptop closed and so the client process never holds a token or a model key. In prototype steps P1 and P2 the service runs on the author's own Mac. Credentials then sit on the same machine as the client, in a different process. That bends the intent of "the client never holds model credentials", so it needs a decision record before P1.

**Sign-in.** The user signs in at the provider in the system browser (OAuth with PKCE). The companion never sees a password. The prototype asks for Gmail and Google Calendar read-only access. Google treats Gmail read access as a restricted scope. As the author understands it, an app left in testing mode can be used by listed test users without verification, and its refresh tokens expire after about 7 days. Check this when building P1.

**Mail to follow-up:**

1. Fetch messages since the cursor. Attachments are never fetched.
2. Fixed filters, before any model call:
   - Drop the whole thread if any sender or recipient, or any address in any message body, is under `gov.sg`.
   - Drop bulk mail, identified by list headers and the provider's categories.
3. Send the remaining message text to the model adapter with the `personal` classification. The call has no tools.
4. The model must answer in a fixed shape: `owed_by` (`me`, `them` or `none`), `what` (up to 120 characters), `due` (a date or null) and `quote` (up to 200 characters).
5. Code validates the shape and requires the quote to appear in the message. A failure creates nothing.
6. Upsert a `proposed` follow-up item. Store the thread and message ids, the sender's display name, `what` and `quote`, encrypted. Discard the body.
7. A later reply in the same thread does not close the item. It adds "you replied, done?" or "they replied".

The `gov.sg` filter is a guard, not a guarantee. Forwarded or pasted work text with no government address gets through. The author checks the mailbox before connecting it.

**Calendar.** Read events for the next two days. Where an open item involves the same people, show it with the meeting. No model is needed.

**Later.** Corporate mail and calendar use the same interface with their own route and clearance. Agency systems with APIs come through the MCP gateway in Phase 3. A wallet or payment connector is out of scope.

**Settings** lists every connection, the access granted and the last sync, with "pause all" and "disconnect and delete". Connecting and disconnecting are audit events (`connector_connected`, `connector_removed`), which the store's event list must be extended to allow.

## 2F. Work with the laptop closed

"Laptop closed" means the companion service does the work. Nothing on the device runs.

| The service may | The service may not |
|---|---|
| Sync connectors on a schedule | Replay a task. Replay needs the officer's device |
| Extract follow-ups | Write to a connected system, or send mail |
| Send due reminders to a channel | Approve anything |
| Fetch public updates | Sign in anywhere with the user's password |
| Prepare a draft and store it | Send the draft |

An item that needs the laptop shows "ready when you open".

**Sync.** The device and the service each add to `item_events`. An item's state is the result of applying its events in time order through the state machine, skipping any that are not valid from the current state. Both sides reach the same state however late an event arrives. Event ids make a repeated delivery harmless. `done` and `dismissed` are final unless the officer undoes them. Time order relies on the two clocks, which is acceptable for one user's list.

**Limits.** A daily cap on model calls, after which extraction waits for the next day and the settings screen says so. One switch stops all background work.

**Officer data.** Nothing in this section applies to the officer product until the service runs in GCC with a cleared route. Until then, Phase 1 items never leave the device. The one exception to "never leave" is text the officer chooses to send to chat.

## 2G. Messaging channels

```
channel
  allowed        classifications it may carry; empty by default
  send(delivery) item id, title, due time
  on_reply       done | snooze (preset lengths) | dismiss
```

- A channel cannot approve, start a replay, send mail or take free-text commands. Any other reply is answered with the list of three.
- Pairing uses a one-time code shown in the companion. Messages from any other account are ignored.
- A delivery is keyed by item, due time and channel, so a retry does not send twice.
- A message carries the title and due time only. It carries no quote, body or input value.
- The service checks the item's classification against the channel's list before sending.

For the prototype, a Telegram bot is the easy candidate. Bot chats are not end-to-end encrypted and the content reaches a third party, so it may carry `personal` and `synthetic` items only. Email to the user's own address is the alternative. The choice is PRD Section 13 question 9. No channel carries government data until one is approved by name.

## 2H. Building on Desk

The assistant owns items, reminders, connectors and actions. Desk, in the end, owns chat and drafting.

```
shell ─▶ companion service ─▶ assistant backend adapter ─┬─ mock Desk (synthetic replies)
                                                         ├─ model adapter ─▶ stub route today, a cleared route later
                                                         └─ Desk (only if access is confirmed)
```

Phase 1 needs one method, `chat(messages, classification) -> stream`, which `POST /chat` already shapes. The mock may also offer `open_asks()`, returning synthetic unfinished requests, to show how Desk work could become items.

Nothing is known yet about what Desk lets another application do (PRD Section 13, question 3). No design here depends on it. The companion does not scrape Desk's web pages or reuse the officer's browser session. If Desk offers nothing, chat stays on the interim route and the assistant still works.

## 2I. Content the assistant did not write

Mail, calendar invites, feed articles and Desk text can all contain instructions aimed at the assistant.

- Model calls that read such content have no tools and return a fixed shape that code validates.
- The content can only create `proposed` items.
- Code chooses the action type. Content cannot name a task to run, an address to send to or a link to open by itself.
- Everything is drawn as text. Links are shown in full and open only on a click.
- An input that came from outside content is shown to the officer before a replay uses it, and the approval card still applies.
- A test set of synthetic injection messages checks that none of them produces anything but a proposal.

These rules limit what bad content can do. They do not stop a model from writing a misleading title or quote. The officer reads the source before relying on it.

## 3. Components

### 3.1 Shell app

The shell is what the officer sees: the menu-bar icon, the one-input canvas with today's list, the replay progress view, the approval card and the review screen. It also runs the reminder rules (Section 2B) and schedules notifications. The rules are a Rust module over the local store, with no UI code in it.

**Recommended: Tauri v2** (Rust core, web UI). One UI codebase for macOS and Windows. Its idle memory is a fraction of Electron's, which matters on slow laptops. It runs the executor as a sidecar process. Alternatives considered:

- Electron: same cross-platform benefit, but it ships a full Chromium per app. It is too heavy for the target laptop.
- Native SwiftUI, then WinUI later: the best macOS fit, but two UIs to build and maintain for one person.

Phase 0 needs only the recording indicator (R-1) and a terminal approval prompt. The executor draws the indicator itself, so the shell starts in Phase 1.

### 3.2 Executor process

The executor is one native process for each operating system. It contains the recorder, the replay engine and the element resolver, and talks to the shell over JSON-RPC on stdio. The task format and the RPC protocol are the same on both operating systems.

| | macOS (Phase 0) | Windows (after Phase 1) |
|---|---|---|
| Language | Swift | C# (.NET) |
| Read the UI | Accessibility API (`AXUIElement`, `AXObserver`) | UI Automation |
| Watch input while recording | Listen-only `CGEventTap` | Low-level hooks (`SetWindowsHookEx`) |
| Act during replay | Accessibility actions (`AXPress`, set `AXValue`) first; synthetic `CGEvent` input as fallback | UI Automation patterns (`Invoke`, `Value`) first; `SendInput` as fallback |
| Permissions | Accessibility, Input Monitoring. Screen Recording only if the vision fallback is on | Usually none, but managed policy may block hooks |

**Why native and not a browser extension.** Officer workflows cross applications: a spreadsheet into a web form, an email into a case system. A browser extension sees only the browser. The operating system's accessibility tree covers native apps and web pages alike, because Chrome, Edge and Safari expose page content through it, including the HTML `id` as `AXDOMIdentifier`. One executor covers every application the officer uses.

**Why accessibility actions before synthetic clicks.** `AXPress` on a button works wherever the window is, whether it is partly covered, and at any screen scale. A synthetic click at coordinates fails on all three. Synthetic input is the fallback for controls that do not support accessibility actions.

### 3.3 Companion service

A thin service in GCC. **Recommended:** TypeScript on Node, to match the repo's gantry hooks, deployed as a small container or function.

Phase 1 reminders do not use it. It has three jobs for the officer product's first pilot:

1. **Model adapter**: `POST /chat` (streamed) and `POST /recover`. It holds route credentials, enforces the classification ceiling, and logs each call's metadata, never its content.
2. **Audit sync**: receives the client's audit records and stores them where the owning team and auditors can read them (A-4).
3. **Agent registration**: one record describing the companion, its owner and its tools, shaped to move to the Assistant Desk registry.

Phase 1 adds the assistant backend adapter with its mock (2H). Reminders do not wait for it. The prototype adds the connectors (2E), the background worker (2F) and channels (2G). Phase 2 adds task and item sync. Sign-in uses the officer's existing government identity. Which provider is an open question (Section 15).

### 3.4 Local store

SQLite on the device, in the user's application-support folder, encrypted at rest with a key in the operating system's keychain.

| Table | Holds |
|---|---|
| `tasks` | Recorded tasks (Section 4), one row per version |
| `runs` | One row per replay or list run: task version, inputs source, status |
| `run_items` | One row per list item: state (Section 6), last step reached |
| `audit` | Append-only, hash-chained records (Section 7) |
| `chat` | Chat history, kept on the device only |
| `items`, `item_events`, `rule_state`, `notifications` | The one list and its rules (Section 2A). To be added. `runs` also gains `ended_at` and `end_reason` |
| `dashboards` | Saved view descriptions, prototype only. To be added |

The store also holds task notes and verification state, which already exist.

## 4. The recorded-task format

The task format is the product's core asset. Version 1 covers everything up to Phase 2 so later phases add fields without breaking tasks already recorded. It is defined as a JSON Schema in `schema/task.v1.json` (written in Phase 0).

```json
{
  "format": "task/v1",
  "id": "tsk_8f2c",
  "version": 3,
  "name": "Provision a school staff account",
  "description": "Create a staff account and assign a role in the admin portal.",
  "author": "officer-id",
  "created": "2026-12-02T10:14:00+08:00",
  "platform": "macos",
  "apps": [
    { "key": "sheet", "bundle": "com.microsoft.Excel" },
    { "key": "portal", "bundle": "com.google.Chrome", "url": "https://admin.example.gov.sg/*" }
  ],
  "preconditions": [
    { "app": "portal", "check": { "kind": "window_title", "matches": "Admin Portal*" } }
  ],
  "inputs": [
    { "name": "full_name", "type": "text", "source": "ask" },
    { "name": "email", "type": "email", "source": "ask" },
    { "name": "role", "type": "choice", "choices": ["Teacher", "Admin"], "source": "ask" }
  ],
  "steps": [
    {
      "id": "s4",
      "say": "Type the officer's name into Full name",
      "app": "portal",
      "action": "set_value",
      "target": {
        "role": "AXTextField",
        "label": "Full name",
        "dom_id": "fullName",
        "path": ["AXWebArea", "AXGroup:form", "AXTextField:1"],
        "anchors": ["Create staff account"]
      },
      "value": { "input": "full_name" },
      "expect": [{ "kind": "value_equals", "input": "full_name" }],
      "consequential": "no"
    },
    {
      "id": "s9",
      "say": "Press Create account",
      "app": "portal",
      "action": "press",
      "target": { "role": "AXButton", "label": "Create account", "dom_id": "submit" },
      "expect": [{ "kind": "appears", "target": { "role": "AXStaticText", "label_matches": "Account created*" } }],
      "consequential": "yes",
      "approval": { "summary": "Create a staff account for {full_name} ({email}) with role {role}", "undoable": false }
    }
  ],
  "provenance": { "recorded_on_app_versions": { "portal": "Chrome 131" }, "last_verified": "2026-12-05" }
}
```

Rules the format enforces:

- A typed value is always `{ "input": name }` unless the officer marks it as a constant in review. A constant is stored only after the officer confirms it holds no personal data.
- `consequential` is `"yes"`, `"no"` or `"unknown"`. The executor treats `"unknown"` as `"yes"`.
- Every step has at least one `expect` check. A step without one fails schema validation.
- Inputs have a `source`: `ask` (the officer types it at run time), `column` (a list-run column) or `read` (a value read from the screen in an earlier step, for copy-between-systems tasks). A `read` value lives only in memory during the run.

Supported actions in v1: `press`, `set_value`, `select`, `type_keys`, `focus_app`, `open_url`, `read_value`, `wait_for`.

Supported check kinds in v1: `exists`, `appears`, `disappears`, `value_equals`, `window_title`, `focused`.

## 5. Recording and replay

### 5.1 Recording

1. The officer presses record. The executor turns on a listen-only event tap and shows the recording indicator (R-1).
2. For each click or keystroke run, the executor asks the accessibility API which element is under the pointer or focused. It saves an element descriptor: role, label (from the title, description, placeholder or the label element linked to the field), `AXDOMIdentifier` for web content, the path from the window, and nearby label text as anchors.
3. Keystrokes into one field merge into one `set_value` step. The typed text becomes an input slot, named from the field label. The text itself stays in memory only until the officer saves or discards the review.
4. After each action, the executor compares the focused window's accessibility tree before and after, and proposes the most specific stable change as the step's `expect` check. An example is "a static text matching 'Account created' appeared".
5. Password fields (`AXSecureTextField`, or a UI Automation `IsPassword` element) are never read. A step into one becomes a precondition, such as "officer is signed in".
6. The officer presses stop. The event tap turns off. The review screen (R-4) shows each step's `say` line, the inputs, steps flagged `unknown`, and pre-flagged consequential steps (button labels such as Submit, Send, Delete, Approve, Confirm, Create).

### 5.2 Finding an element during replay

The resolver tries locators in order and stops at the first single, confident match:

1. `dom_id` or the platform identifier, if recorded.
2. Role plus exact label, within the expected window.
3. Role plus label, with a fuzzy match, scoped by anchors.
4. The recorded path from the window.
5. Vision fallback (Phase 1, optional): a screenshot of the window and the descriptor are sent to the cleared model route, which returns a point. This needs Screen Recording permission. It stays off unless an app needs it.

Two or more equal matches count as a divergence, never as a guess.

### 5.3 Waiting without fixed delays

The executor waits on events, not timers. Before acting, it subscribes to accessibility notifications on the target app (created, value changed, focus changed, title changed) and re-evaluates the step's checks on each one. Each step has a ceiling, 30 seconds by default and set per step. Reaching the ceiling is a divergence, not a retry.

Some applications do not send notifications reliably. For those apps only, and only while a step is waiting, the executor re-checks with a backoff that starts at 100 ms and stops at 2 s. This is the one place the client polls. It never polls while idle. Record the exception in `docs/decisions/` when the first such app appears.

### 5.4 Divergence and recovery (Phase 1)

When a step's target is not found, or its check fails at the ceiling, the executor builds a recovery request:

- the step's action, index, consequence flag and descriptor (under the tree's rules); not its `say` line, id or checks;
- why it diverged, as a fixed code;
- a pruned accessibility tree of the focused window: roles and structure, labels only for control chrome, plus field values only if the route is cleared for them (otherwise masked);
- a screenshot, only if the vision fallback is on and the route is cleared. It is never written to disk.

The model returns one of three answers:

- `act`: type the step's own input into the step's own field (`set_value`). Recovery never presses anything (#34, round 6): no structure or text in the tree can tell a harmless press from a commit, so a dialog in the way goes to the officer.
- `retry`: wait for the step again.
- `ask_officer`: with a reason.

The executor rejects any press, any `act` that targets a consequential element, types a value other than the step's own input, or leaves the recorded app. After three recovery attempts on one step, it asks the officer.

How it is built (#34). One function builds the request (`RecoveryRequest.build` in `executor-macos/Sources/ExecutorCore/Replay/Recovery.swift`), following decision 0003's table. Password fields are never read. Roles and structure always go. Text goes only where it names a control: a label or dom id is sent only for buttons, tabs, toggles, form fields, the window, a sheet or dialog, and a heading inside a dialog. Static text, rows, cells, list items, links and every other role go as role and structure only (`text_omitted`), so other people's data shown on screen does not leave. An unknown role goes as `AXUnknown`, and only known subroles are sent. A dialog subrole counts only on a group, window or sheet. The step's own target follows the same rules: its path goes as roles only, and its anchors (page text recorded near it) go only as a count. The step's `say` line, id and checks are task text and are not sent; the step goes as its index, action, consequence flag, target and input name (an identifier only). Why it diverged goes as a fixed code (`not_found`, `dialog`, `check_failed:<kind>`, `refused` and a few more), never the reason text, which can quote a check's target or a window title pattern. The full reason stays in the local trail. Field values are masked unless `replay.start` says the route is cleared (`values_cleared`, which nothing sets before #19). As a second layer, any sent label holding one of the run's input values goes as `[masked]`. Values are compared as letters and digits only, so case, accents, spacing, punctuation, curly quotes and zero-width characters don't hide them. Each word of a value and an email's local part are checked too. A value of two or more characters in a script without spaces, such as Chinese, is matched anywhere in the text. A table, list or outline goes without its rows (`rows_omitted`). A run with no `classification` in `replay.start` sends nothing, because unknown counts as above the ceiling. The request goes over RPC as `recover.request {request}`. The shell passes only masked requests to the service's `POST /recover` (`model-adapter/src/recover.ts`), which checks the ceiling before the route and passes on only a well-formed answer. Today's only route is the stub, and it answers `ask_officer`.

The executor checks every answer itself, whatever the service sent:

- A malformed answer fails closed: the officer is asked at once.
- A press answer, of any element (a dialog's Close, a disclosure triangle, anything), is refused, recorded as `step_diverged`, and the officer is asked at once. Six rounds of review found a harmless-looking press that commits (a Close that closes a case, in a row, a drawer, a record page marked as a dialog, or a nested dialog that hides the question), so there is no press path at all. The model service refuses press answers too.
- The only `act` is typing the step's own input into the step's own field, when that step does not need approval and the field is a text field the step's own target resolves to. It is checked against the window as it is now.
- It is refused if the element reads like a commit, or could be the target of any step that needs approval (same role and the same label or dom id; any candidate the resolver finds, ambiguous ones included; and, when that step's target has neither an exact label nor a dom id, anything of its role). It is also refused if it is a link or a password field, or if the answer names another app.
- A refusal is recorded as `step_diverged` and counts as an attempt. One step has one budget of three attempts, shared by finding its element and checking its result.
- `recovered` is recorded before the action, and a failed write stops the run.
- A step that needs approval is never recovered once it has acted, because its action may have taken effect. Recovery never answers an approval card.
- A Stop before, during or after the request is honoured, and the answer is then never acted on. A pause holds before each request, after each answer, before acting and after recovering, however late it is read, so nothing is acted on while paused.

## 6. List runs (E-5)

A list run executes one task once per row of a spreadsheet (CSV, read locally; Excel is out for now, see decision 0006). The officer maps columns to inputs before the run starts. Each row moves through these states:

```
pending ─▶ running ─▶ awaiting_approval ─▶ committing ─▶ done
              │               │                 │
              ▼               ▼                 ▼
           diverged        rejected          unknown
```

- The executor writes `committing` to `run_items` before it performs a consequential action, and `done` after the action's check passes. This order is what prevents a double submit.
- A crash or stop during `committing` leaves the row `unknown`. On resume, the officer must check that row in the target app and mark it done or not done before the run continues. The executor never re-submits an `unknown` row by itself.
- The run stops at the first `diverged` row by default. The officer can skip the row, fix it by hand, or end the run.
- Built in `shell/src-tauri/src/listrun.rs` (see decision 0006). `skipped` is the officer's answer to a `diverged` row. A row that reached `committing` and then ended any way but `finished` (a divergence, a stop, a dead executor) is `unknown`, not `diverged`: the action may have happened. A rejected row is left as `rejected` and the run goes on.
- A run is held by one lock for as long as it goes (a file next to the store); recovering rows, running and the officer's answers all need it, so a second shell or window cannot act on a live run. A task has one unfinished list run at a time: the same version and file again picks it up, and any other start is refused until the officer resumes or ends it (where a store holds more than one, none starts or continues until all but one are ended). The screen lists unfinished runs after a restart. Continuing from a `diverged` or `rejected` row is recorded as an officer act. Each row has the progress window and Stop (#28). The first row of a file is data until the officer says it holds column names. The run store holds no values; the `shown` text of an `approved` record does (decision 0005).
- A task with no step that asks for approval cannot run over a list (#113): its rows would act without ever reaching `committing`. A step asks if `consequential` is not `no`, if it is a `press`, or if it is a `set_value` or `select` not aimed at a text field or a pop-up. This is the executor's rule without its commit-word label check, so the shell can only refuse more than the executor would. A step the shell cannot read refuses the whole task. Start and resume are refused before a run is made, the list-run slot is claimed or the executor starts, including for a run made before this rule. The officer can still answer its rows and end it.
- Approval is per item in Phase 1. Batch approval (E-7) is a later setting with a capped batch size, and still stops at the first divergence.

## 7. Approval gate and audit trail

### 7.1 Approval

Before a step with `consequential: "yes"` (or `"unknown"`), the executor pauses and the shell shows the approval card: the step's `approval.summary` filled with this run's inputs, the target app, and whether the action can be undone. Only an explicit approve or reject from the officer continues the run. No timeout counts as consent.

### 7.2 Audit records

Each record is appended to the local `audit` table and synced to the companion service when one exists:

```json
{
  "seq": 1042,
  "at": "2026-12-05T15:02:11+08:00",
  "officer": "officer-id",
  "event": "approved",
  "task": "tsk_8f2c@3",
  "run": "run_51",
  "item": 7,
  "step": "s9",
  "shown": "Create a staff account for <full_name> (<email>) with role Teacher",
  "prev_hash": "9c1e…",
  "hash": "4b7a…"
}
```

Events: `run_started`, `approved`, `rejected`, `step_diverged`, `recovered`, `run_stopped`, `run_finished`, `item_marked_by_officer`, `task_saved`, `task_shared`, `task_handed_over`.

Each record carries the hash of the one before it, so a missing or edited record breaks the chain and shows up on verification, unless whoever changed it also recomputed the hashes (see the limits below).

**Decided (decision 0005):** the record stores the values the officer approved, encrypted, in the local audit store only. Retention defaults to 7 years (2555 days), as config. A central copy comes with #29.

How it is built. The shell owns the store and the officer's identity. The executor asks over the stdio JSON-RPC (`audit.append`, `approval.request`) and the shell writes the record through the store's API; the executor cannot set the officer, task, run, row or time. The `shown` of an `approved` record is the card the shell showed, as JSON, not the executor's text; a `rejected` record has no `shown`. Terminal `executor-macos replay` writes no trail, so only test builds run it: a release build refuses it with exit 2. `approved` is written before the action runs, and a failed write stops the run. `executor-macos verify-audit` reads the shell's JSONL export on stdin and exits 0 when the chain is intact, or 5 naming the sequence number of the first bad or missing record. Recovery (5.4) produces `recovered`. The `item_marked_by_officer`, `task_shared` and `task_handed_over` events are allowed by the store but have no producer yet.

Progress and stop (#28). The executor sends `run.progress` notifications (`started`, `done`, `paused`, `resumed`, with `step`, `say`, `index`, `total`); the shell draws them in a progress window. The shell sends `replay.pause`, `replay.resume` and `replay.stop` as notifications (no id, no reply), each a whole line written at once. The executor reads them without a second thread: it polls stdin between steps and every 0.1 s while a step waits, so a stop cancels a waiting step within 500 ms and leaves the app as it is. Pause holds between steps; end of input while paused means stop. A stop is written as `run_stopped` (the step it came at, what completed, what did not) and then `run_finished` "stopped", not as a rejection. If a stop was asked and the run ends diverged, `run_stopped` follows `step_diverged`, a step an action was tried on (by the step or by recovery) is not listed as not run, and `run_finished` stays "diverged". A stop while an approval card is open answers it no; an approval followed by a stop before the action is not recorded as approved. A stop never cancels an `audit.append` wait (only the officer's question): the record is written, then the run stops. A stop between `approved` and the action is recorded in `run_stopped` as "approval recorded, action not taken". The shell sends a stop pressed before the executor exists only after `replay.start`, and puts up no card once a stop is asked. A pause pressed while a card is open holds the approved step until resume. If the executor has not ended the run 2 s after a stop, the shell ends the process and writes `run_stopped` and `run_finished` itself, saying the executor was ended and naming the step in flight, whose effect is unknown. Both records name the list row, and that step, when there is one. The stop shortcut (Cmd+Shift+Period) is registered only while a run is on.

Limits. The hashes use no secret. Anyone holding a plain-text export can edit it or cut its tail, recompute the hashes and rewrite the control line, with no key, so `verify-audit` shows only that an export is consistent with itself, not that it matches what was written. On the device (decision 0007), whoever holds the store key can rewrite the live trail, and someone with access to the files, even without the key, can restore an older copy of the store or delete it, and the check still passes. The off-device anchor is audit sync to the service (#29), a copy the device's key holder cannot rewrite. It is not built, and even then records changed before their first sync are outside what it can show.

## 8. Chat (Phase 1)

Chat is deliberately thin: one conversation view, drafting and summarising, and documents dropped in from the officer's machine. The shell sends the conversation to `POST /chat`, and the service streams the reply back through the assistant backend adapter (Section 2H), so Desk can replace the interim route. History stays on the device. Chat adds no tools, retrieval or memory in Phase 1.

## 9. Data handling

| Data | Where it lives | Leaves the device? |
|---|---|---|
| Recorded task (steps, descriptors, input names) | Local store; shared store in Phase 2 | Yes, to the library store. Holds no values |
| Input values (typed at run time, list rows, `read` values) | Memory during a run | Only to the cleared model route during recovery, and masked unless the route is cleared for them |
| Values the officer approved | Encrypted local audit store (decision 0005), 7 years by default | Central copy later, via #29 |
| Screenshots | Memory only, vision fallback only | Only to the cleared route. Never stored |
| Chat content and dropped documents | Local chat history | To the cleared model route |
| Items typed or made by Phase 1 rules | Encrypted local store | No. Titles can name a task or hold what the officer typed |
| Notification text | The operating system's notification store | No. Titles only, or no names with "hide names" |
| Mail bodies (prototype) | Memory during extraction | To the prototype route, after the filters in 2E. Never stored |
| Follow-up summary and quote (prototype) | Prototype store and service, encrypted | Item titles and due times to an allowed channel. Quotes do not go |
| Connector tokens (prototype) | The service's secret store | Only to the provider |
| Public feed articles (prototype) | Service cache | To the prototype route |
| Password fields | Never read | No |

The companion service checks each request against the route's classification ceiling. Each request carries a classification set by the task, or by the officer for chat. A request above the ceiling is refused, never downgraded. Phase 0 uses synthetic data only. The repository is public: no mail content, token or fixture taken from real data is ever committed.

## 10. Performance budget

| State | Allowed | Target |
|---|---|---|
| Idle | Shell process asleep; executor process not running. Pending reminders are held by the operating system (2C) | 0.0% CPU on average over 60 s. Shell memory held at or under 20 MB physical footprint (`footprint <pid>`, canvas closed, no web view process). Set from #24: first Tauri build measured 11 MB on a dev Mac (RSS 61 MB, which counts shared system libraries). Canvas open adds a web content process of about 30 MB RSS and takes the shell to 17 MB footprint. #25 re-measures on a SEED Mac |
| Recording | One listen-only event tap; accessibility queries on each event | No input lag the officer can notice on the target laptop |
| Replay | Accessibility observers on the target app only | Step overhead (resolve plus check, excluding the app's own response time) under 300 ms on SEED. Measured on a slower machine before the pilot |

Rules run on events, so their budget is per run: under 50 ms over a store with 100 tasks and 10,000 runs, a target not yet measured.

A known risk: when an assistive technology is active, Chrome and Edge build the full accessibility tree for each page, which costs CPU on heavy pages. Measure it on the stand-in apps in Phase 0, and on the pilot's real application before the pilot window.

## 11. Testing

- **Stand-in apps** (`stand-in/`): small local web apps rebuilt from DXD workflow shapes, with synthetic data. Phase 0 starts with an account-provisioning form fed from a spreadsheet. Each app has perturbation switches: added latency, reordered lists, an extra confirmation dialog, a renamed button.
- **Reliability harness**: replays a task N times for each perturbation and reports the success rate, failed runs included. The Phase 0 replay bar comes from this report.
- **Unit tests**: schema validation, resolver ranking, list-run state transitions (including a crash during `committing`), the audit hash chain, and the classification ceiling.
- **Reminder rules**: table tests with a fake clock for each rule, the weekly and monthly edges, upsert after a crash, mute and undo, the daily cap, and that a closed item's notification is cancelled.
- **Items**: the state machine, sync events arriving late and twice.
- **Prototype guards**: the `gov.sg` filter runs before any model call, the injection set only creates proposals, the dashboard validator rejects unknown parts, a channel rejects approve and run, and the officer route refuses `personal`. All fixtures are synthetic.
- **Tape**: the Phase 0 artefact, a screen recording of a verified replay on SEED made with the operating system's own recorder. It is not a feature of the companion.

## 12. What each phase builds

**Phase 0 (no server, no model, no shell):**

1. A stand-in account-provisioning web app and a spreadsheet of 5 synthetic rows.
2. `schema/task.v1.json`, the format in Section 4.
3. A Swift executor command line with `record` and `replay`, the recording indicator, the resolver locators 1 to 4, event-based waits and checks.
4. A minimal approval stop: the executor pauses before a consequential step and asks for `y` or `n` in the terminal.
5. The reliability harness and its first report.
6. The tape.

**Phase 1 (officer product, on the device), in build order:**

1. Items, item events, typed to-dos and the today list (2A, 2B).
2. Run end time, end reason and the single-run lock. Then reminder rules in this order: `check_row`, `unfinished_list` and `unfinished_run`, then `repeat_offer` and `task_due`, then `needs_check`. Mute.
3. The notification spike and its decision record, then notifications, limits and usage events (2C).
4. Rule-based ideas (2D).
5. The assistant backend adapter with the Desk mock (2H). It needs the companion service only as far as chat does.
6. Install on the pilot officer's device, then the pilot window.

Steps 1 to 3 need no model, server or accessibility permission. The record and replay work from the earlier Phase 1 is built. If the pilot officer will use replay, finish its live checks, the accessibility approval and the measurement on their real application. A real cleared route, GCC sign-in and audit sync (#19, #20, #29) are needed before the officer product sends real data anywhere.

**Prototype (alongside, author only), after Phase 1 steps 1 to 3:**

- **P1:** decision record for the local service; mail connector; follow-up extraction; the filters and injection tests; settings with disconnect and delete.
- **P2:** calendar connector.
- **P3:** hosted service, worker, item sync, one channel.
- **P4:** public updates and the feed, model-written ideas, dashboards.

**Phase 2:** corporate connectors (only after approval), Desk if available, the service in GCC with background work and approved channels, the feed, model-written ideas and dashboards for officers, task sync and the shared library, handover, mobile view and approvals, Windows executor.

## 13. Repository layout

```
executor-macos/     Swift package: recorder, replay, resolver, RPC
shell/              Tauri app; reminder rules in src-tauri/src/assistant/ (not yet created)
model-adapter/      Model adapter and classification ceiling, TypeScript
service/            Companion service, connectors, worker, channels, TypeScript (not yet created)
schema/             task.v1.json and fixtures
stand-in/           Stand-in apps, spreadsheets, perturbation switches
harness/            Reliability harness
docs/               PRD, this TD, decisions/
```

## 14. Decision records

1. `0001-interim-drafting-in-companion.md`: build drafting and summarising in the companion; the consolidation target and trigger.
2. `0002-native-accessibility-executor.md`: native executor on the accessibility tree instead of a browser extension.
3. `0003-model-route-and-data-ceiling.md`: the cleared route, the classification ceiling, and what leaves the device during recovery.
4. `0004-tauri-shell.md`: Tauri over Electron and native UIs.
5. `0005-audit-stores-approved-values.md`: the Section 7.2 decision. It needs Shin's review.
6. `0006-list-run-never-twice.md` and `0007-local-audit-chain-limit.md`: written.
7. `0008-assistant-first.md`: the product leads with the assistant; record and replay is optional. It changes the scope rule behind 0001.

Still to write, each before the code that depends on it: reminder delivery (after the spike); the prototype's setup, including a service holding credentials on the author's Mac; each messaging channel; connector data handling. Any performance exception gets its own record.

## 15. Open technical questions

| Question | How to find out | Blocks |
|---|---|---|
| How good is Excel for Mac's accessibility tree for reading cells? | Spike in week 1 of Phase 0. If it is poor, read the spreadsheet file directly instead of the app | Phase 0 task choice |
| What does Chrome's full accessibility tree cost in CPU on the stand-in apps and the pilot app? | Measure in Phase 0 | Pilot readiness |
| Which identity provider does the companion service use for officer sign-in? | Ask the GCC and identity teams | A hosted officer service |
| Is Bedrock in GCC cleared for the pilot workflow's data, and which models? | PRD Section 13, question 2 | Real chat and recovery for officers |
| Can the OS hold and fire scheduled notifications for this app? | The spike in Section 2C | Phase 1 step 3 |
| What does Desk let another application do? | Ask the Desk team (PRD Section 13, question 3) | Real Desk integration, not the mock |
| Are the repeat patterns and nudge limits right? | Tune on the author's own runs, then in the pilot | Pilot window |
| Do Gmail testing-mode access and token expiry work as assumed? | Check Google's current rules at P1 | P1 |
| How often does follow-up extraction miss or invent? | Weekly review on the personal mailbox | Asking for corporate access |
| Do the pilot officer's agency apps expose usable accessibility trees? | Inspect them with Accessibility Inspector or Inspect.exe once the workflow is named | Pilot window |
