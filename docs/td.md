# Desktop AI Companion: Technical Design

| Field | Detail |
|---|---|
| Author | Shin, Pilot, Giant Robot Lab (GRL) |
| Date | 30 November 2026 |
| Status | Draft v2, revised 30 November, for review alongside PRD v3 |
| Product requirements | `docs/prd.md`. Requirement IDs (R-2, E-5 and so on) refer to it |

This document says how the companion is built: the item list and reminder rules, connectors, background work, the phone app, the chat engine, the recorded-task format and replay, where data goes, and what each milestone builds. Choices marked **Recommended** still need a decision record in `docs/decisions/` before code depends on them.

PRD v3 makes the product an assistant first. Sections 2A to 2I design the assistant. Sections 3 to 8 keep their numbers, because code and decision records cite them. Record and replay (Sections 4 to 6) is good to have. Its code is kept, with safety fixes only. Where Sections 4 to 11 name Phase 0, 1 or 2, they mean the earlier record-and-replay plan.

**Built today:** the shell, executor, local store, record and replay, approval and audit trail, list runs, recovery, task notes and versioning, and chat against a stub route. **Not built:** everything in Sections 2A to 2I and the background process they need, apart from Section 2A's tables, item states and purge in the store. Nothing in the app calls those yet. The prototype build (`--features prototype`) has its own store file and keychain key.

## 1. Design goals

1. **A reminder is explainable and arrives once.** The rules are fixed code with a stated reason, and running them again changes nothing.
2. **Replay is reliable on slow managed laptops.** Elements are found by what they are (role and label), not where they sit on screen. Every step waits for a verified state.
3. **Stored recordings hold no personal data.** Typed values become named inputs at capture. The recording keeps the name, never the value.
4. **The client costs nothing when idle.** No event taps, observers, timers or model calls while idle (no window open and no work the user started). Reminders are scheduled with the operating system (Section 2C).
5. **Every interim component sits behind an adapter.** Model route, chat engine, task store and audit store each change by configuration, so consolidation with Desk, Harness, Muninn or Assistant Desk is a swap, not a rewrite.
6. **One person can build it.** Few moving parts. M1 to M3 need no hosted server, and reminders need no model.

## 2. System overview

```
┌──────────────────────── user's Mac ───────────────────────────────┐
│  shell app (menu bar: chat, today, task list, approvals)          │
│    ├─ reminder rules ─▶ item list ─▶ OS notifications             │
│    ├─ local store (SQLite, encrypted)                             │
│    ├─ executor process (record and replay, good to have)          │
│    └─ local background process (started when needed)              │
│         chat engine adapter, model adapter, connectors (M2)       │
└────────────────────────────┬──────────────────────────────────────┘
                             │ HTTPS
          model route (the user's own API key) and connected accounts

M4:      the background process also runs on a hosted service ─▶ iOS app
Officer: the same parts, with the service in GCC and a cleared route
```

The app window never holds a model credential or a connector token. All model calls go through one model adapter, which enforces the classification ceiling. For officers the adapter runs in the companion service in GCC, which holds the route's credentials. In the prototype it runs in the local background process, with the user's own key (Section 3.3). That bends "the client never holds model credentials", so it needs a decision record before any key is used.

There are two versions, and they share code but no data:

| | Officer version | Prototype (main build) |
|---|---|---|
| Users | Officers | The author only |
| Data | Government data | Made-up data in M1. Then the author's personal accounts. No government data |
| Local store | Its own | A separate file and key, chosen by build profile |
| Service | GCC, once it exists | A local background process through M3. A hosted service from M4 (host not chosen) |
| Model route | A cleared route | Its own route and ceiling configuration, never shared with the officer version |
| Connectors, background work, phone app | None before approval | M2 and M4 |

Classification gains a `personal` value for the prototype. It is not a rung on the government ladder: the prototype route accepts `personal` and `synthetic` only, and an officer route refuses `personal`.

## 2A. Items: the one list

Everything the assistant raises is an item. To-dos, reminders, follow-ups, ideas and updates differ by `kind`, not by table or code path. A new source only has to produce items. A new view or channel only has to show them.

```
item
  id           integer row id
  kind         todo | task_due | unfinished | needs_check | follow_up | idea | update
  title        text, shown in lists and, unless hidden, in notifications
  why          text, one line: "You ran this the last 3 Mondays"
  rule         which rule or connector made it
  owner        me | assistant
  work         assistant's tasks only: not_started | working | waiting_approval | ready | failed
  account      the connection it came from or syncs with, or null
  external     provider ids and the last synced values, or null
  subject      what it is about: a task id, to-do series id, run id, thread id or feed URL
  dedupe_key   unique, e.g. todo:<id>, unfinished:run_51, check:run_51:8, due:tsk_8f2c:2026-12-07,
               idea:repeat:<title hash>, followup:gmail:<thread>:<message>
  state        proposed | open | snoozed | done | dismissed | expired
  due_at       time or null
  snooze_until time or null
  action       none | open_task | open_list_run | draft | open_link | build_dashboard | record_task | set_schedule, plus a reference
  classification   from the source; unknown is treated as above every ceiling
  created_at, updated_at

item_events    item, at, event, via (shell | rule | assistant | channel | sync). Append only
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

The 14 days are starting values. An update's 14 days count from when the card was added, whatever its state. An undo is an event (`undone`) like any other.

Rules the store enforces:

- An item the user typed, here or in Google Tasks, starts `open`. So do reminders about work the user started or scheduled. A learned schedule, a follow-up, an idea, an update and a task the assistant proposes start `proposed`. So does anything made from outside content.
- The assistant only proposes. The store refuses any item the assistant makes whose starting state is not `proposed` (a typed to-do, or a reminder about the user's own work), so what it creates always starts `proposed`. An assistant upsert on the `dedupe_key` of an item the officer typed (here, on the phone channel or in Google Tasks) is a no-op: it never changes the title, `due_at` or anything else. The assistant cannot snooze, dismiss or expire an officer's typed to-do. It can mark an officer's typed to-do done, with a reason, and close its own proposals.
- Sync never undoes a dismissal. It may reopen a `done` item, and only when Google Tasks un-completes it.
- A snooze needs a time ahead of now, and a wake before `snooze_until` is refused. The one exception is the officer undoing their own snooze from the list, which wakes the item early.
- The assistant works on its own task only after the user starts it, with a button. Accepting a proposal does not start it. What it prepares stays in the app. Anything that would send or change something outside the app shows an approval card first.
- A `proposed` item has no notification.
- Writing items is an upsert on `dedupe_key`. A rule can run any number of times, or crash halfway and run again, and the list ends up the same. A dismissed key stays dismissed unless the officer undoes it. A typed to-do with the same title as an open one prompts "you already have this" before it is added.
- An action is a button. No rule, notification, connector or channel runs one. `open_task` leads to the normal replay path, which asks for inputs and approval. `open_list_run` leads to the existing recovery screen (Section 6).
- The action type is chosen by code from the closed set above. Text from a model or a message never names it.

Items live in the encrypted local store. Done, dismissed and expired items are purged after 90 days, a starting value. Their `dedupe_key` is kept so they do not return.

A purged item stays as a row with its text blanked, holding that key. Its history and notifications are deleted, and undo ends there.

## 2B. Reminder rules

A rule is a pure function from a snapshot of the store and the current time to the items and notifications that should exist. It needs no model, no network and no new permission. Tests drive it with a fake clock. M1 builds `typed`, `task_due` for to-do series, delivery and mute. The rules that read runs (`unfinished_list`, `check_row`, `unfinished_run`, `repeat_offer`, `needs_check`) are good to have, with replay.

**When rules run:** at app launch, when a run ends, when a list-run row changes state, when a task is saved or its verification state changes, when an item changes, when the canvas opens and when the Mac wakes. They never run on a repeating timer. Anything due in the future is computed at the time of the event and scheduled (Section 2C).

**Scheduled assistant runs (#261, decision 0023, prototype).** A schedule the officer confirmed in chat is a standing instruction: each due occurrence starts its assistant task as the officer starting it, through the same one Start path, and makes a draft through the background model gate. It runs on these same events (no timer, no LaunchAgent): the reminder for the occurrence is held by the operating system (Section 2C), and the run starts at the next event after its time, marked late when that is more than 10 minutes on. One insert, unique on the schedule and the occurrence, claims a run, so a missed run runs once and never twice. A run that reaches a step needing approval pauses and waits; M1 has none.

| Rule | Fires when | Item | Closes when |
|---|---|---|---|
| `unfinished_list` | A list run has not ended, is not going, and rows remain | `open`: "Finish <task>: 3 of 12 rows left" | The list run ends |
| `check_row` | A list run that is not going has a row in `unknown` | `open`: "Check row 8 in the application first", ranked at the top. One per row. It can be snoozed, but not dismissed or muted | The officer answers the row on the recovery screen |
| `unfinished_run` | The latest single run of a task is `stopped`, or still `running` with no process behind it | `open`: "<task> did not finish", or "You stopped <task>" when the officer stopped or rejected it. Either says the run may have partly acted, and to check the application | A run of the task that ends later finishes, or the officer marks it done |
| `repeat_offer` | Finished runs on at least three dates show a weekly or monthly pattern | `proposed`: "You ran <task> on the last 3 Mondays. Remind you?" | Accepted (stores a schedule) or dismissed |
| `task_due` | A schedule exists, for a task or a to-do series | One `open` item for the next period, `due_at` set | For a task, a run finishes inside the window. For either, the officer marks it done |
| `needs_check` | A task is marked `needs_verification` (verification state, already stored) and is due within 3 days | `open`: "<task>'s application changed. Check it before Monday" | A run of a newer or re-verified version finishes |
| `typed` | The officer adds a to-do | `open`, with the date they confirmed | The officer marks it done |

**One reminder per task.** When several rules apply to one task, the highest shows, in this order: `check_row`, `unfinished_list` or `unfinished_run`, `needs_check`, `task_due`. The lower items stay in the store, hidden, and appear when the higher one closes. A hidden item keeps its state. The shown item sends the notifications for the task, and takes the earliest due time among them.

**A deliberate stop is quiet, but a due date is not.** When the user stopped a run or rejected an approval, the unfinished item appears in the list and sends no notification about the stop. Earlier steps may have acted, so the list still shows it. A divergence, an error or a crash sends one. Hiding an item never silences a due time: each new `task_due` period still notifies, through the shown item, even when that item is a quiet one. `check_row` always notifies.

**Schedules.** A schedule belongs to a task or to a to-do series. Setting one on a typed to-do creates the series from it. Each period has its own item, keyed by subject and date. A to-do series is stored as JSON in `rule_state.schedule` (with its title and classification), and the to-do it was made from expires into its series.

The patterns, exactly:

- **Weekly:** the two latest gaps between run dates are each 6 to 8 days. The next due date is the same weekday as most of those runs.
- **Monthly:** the two latest gaps are each 28 to 33 days. The next due date is the same day of the month, or the last day when the month is shorter.
- A due time defaults to 09:00. The officer can change it.
- A finished run that ended up to 2 days before the due date satisfies that period.
- Public holidays are not handled. The officer can snooze.

These numbers are starting values in one config file. They are guesses to be tuned in use.

Where the signals come from: `runs`, `run_items`, the verification tables and `tasks`. The tables exist today, but the run rules need three additions:

- **`runs.ended_at`.** A run stores only `started_at`, and a resumed list run keeps it. Every "finishes" and "ends later" test above uses `ended_at`, set each time a run stops. Older rows have none, so rules read `started_at` for them. The weekly and monthly patterns use the date a finished run ended.
- **`runs.end_reason`**: `officer_stop`, `rejected`, `diverged` or `error`. A single run is recorded today as `finished`, `refused` or `stopped`, and a rejected approval, an officer's stop, a divergence and a lost executor are all `stopped`. A `refused` run raises nothing. With no reason, a stopped run is treated as an error.
- **A lock for single runs.** List runs hold a file lock while they run. Single runs do not, so a crashed one stays `running`.

Whether a run is going is read while building the snapshot, not inside a rule. The only way to read the lock is to take it for a moment, so `lease_run` retries briefly before refusing. Otherwise a check could make a resume in another window fail. `runs.inputs_source` can name a file, so no rule copies it into an item. A run that diverged may already have acted, so the wording never says nothing happened (the same rule as `ReplayReport`).

**What M1 cannot see.** It knows only what the user typed or scheduled. A task done by hand elsewhere leaves no signal, so a `task_due` item can be wrong. The user marks it done, and the item never claims the work was not done. Until M2 connects mail, M1 is close to a to-do app (PRD Section 12).

**Mute.** Two dismissals in a row for the same rule and task (or to-do series) set `muted`, and a line in the list says so with an undo. Doing the item resets the count. Settings lists every muted rule. `check_row` cannot be muted, because the row may already have been submitted.

**Typed to-dos.** The one input already routes requests. A line that starts "remind me" or ends in a recognised date becomes a to-do. A local parser handles simple forms ("Friday", "tomorrow 3pm", "5 Dec"). The confirm card shows the title and the date it understood. Anything else gets a date picker. No model is involved.

## 2C. Delivering reminders without waking the laptop

**Decided** (decision 0010): the operating system holds and fires each reminder. On macOS this is `UNUserNotificationCenter` with a calendar trigger, called from the shell's Rust core. The companion schedules a notification when it computes a due time and cancels it when the item closes. No process timer runs, and a pending notification still fires if the app has quit.

What the spike found and the design must respect:

- The notification centre needs an app bundle, signed under its bundle identifier and run from a normal folder. Tauri's notification plugin cannot schedule on macOS.
- Past about 99 pending requests the system drops some silently, so only the soonest 64 are scheduled.
- A time already past fires at once, so only future times are scheduled.
- A new build of an ad hoc signed app cannot see or cancel what the old build scheduled, and those can still fire. Builds need one signing identity (decision 0010, open), and every launch reconciles requests with the store.
- Full banner permission, sleep across a fire time, restart and a click with the app quit are not yet measured (decision 0010, live check).

Limits:

- A morning summary at 09:00 on working weekdays that have something due: "3 things due today".
- At most two other nudges a day that the assistant chose. Times the officer set are outside the cap. The rest wait in the list.
- Quiet hours are configurable. The system's Focus modes apply as usual.
- A notification carries the item title and nothing else. With "hide names" on, it says "1 thing due".
- Clicking it opens the canvas on that item. A notification has no button that runs anything.
- Every change recomputes the schedule. The plan is capped per day when it is built, because no code runs when a notification fires.

**Built in #166.**

- `notify::plan` is a pure function from the list, the settings and the time to the notifications that should exist. `notify::reconcile` makes the OS hold exactly that, under one process-wide lock, and runs after the `task_due` pass on every event that runs the rules.
- A time is the officer's when the officer typed the to-do, scheduled the series or chose the snooze. In M1 every real item is the officer's, so the cap and the quiet-hour moves are proven with fixtures. Quiet hours (default 22:00 to 08:00) move only what the assistant chose.
- Summaries have no ledger row: they live only in the OS as `summary:DATE`, are planned fresh each run, and do not count as delivered. Item requests are `item:ID`. Requests with any other identifier are left alone.
- `notifications.delivered_at` marks a request whose time passed, set once, so the count runs once per row. A row is written only after the OS holds the request.
- The `settings` table (`key`, `value`) holds `hide_names` and `quiet_hours`. A value this build cannot read falls back to the default.
- `scripts/bundle-app.sh [--prototype]` assembles the signed app bundle. Without a bundle the app never touches the centre and `--notify-check` says `no app bundle: notifications off`.
- The click delegate is set before Tauri's event loop starts and kept for the life of the process. A click opens the canvas at `#item=ID`, or sends `focus-item` to an open canvas.

The usage log gains content-free events: `reminder_delivered`, `item_acted`, `item_snoozed`, `item_dismissed`, `rule_muted`. A reminder counts as delivered when its time passed and it was not cancelled. This overcounts when the system suppressed it, and any report of the figures says so. Usage days are Singapore days (UTC+8, #110); rows written before #166 keep their UTC day.

## 2D. Today, feed, ideas and dashboards

**Today** (M1) is a fixed ordering of items: unknown outcomes, overdue, due today, proposals. No model ranks it. The task list view shows the user's tasks and the assistant's, with the work status of each.

**Feed** (M3) is the same list plus `update` and `idea` items. Each card has act, snooze, dismiss and discuss. Discuss opens chat with the card's text, which sends that text to the model under the card's classification. For updates, the user picks public RSS or Atom sources. In the prototype the shell fetches them (decision 0020), when the Feed opens and at most once a day per source, from public https addresses only. It removes repeats by article URL, adds the feed's own excerpt (no model summary yet) and adds at most 5 updates a day across all sources. Topics and summaries come later. Open is the card's act: it opens the article in the browser and marks the card done. Discuss is its own conversation with no tools and no to-do suggestions. Updates never raise a notification and expire 14 days after they were added.

**Ideas.** Each idea offers one action from the closed set in Section 2A, so the assistant cannot offer what it cannot do. At most three are open.

| Idea (M3, rules) | Fires when | Action |
|---|---|---|
| Make it repeat | The user typed the same to-do title three times | `set_schedule` |
| Record it (with replay) | The user has marked a repeating to-do done three times, and no recorded task is linked to it | `record_task` |

"The same title" means equal after lowercasing and collapsing spaces. Noticing that a free-text request describes a task worth recording (O-3) needs a model, so it is not one of these rules.

In M3 the model may also propose ideas from connected items. Code checks the action type and its reference, and drops anything else. Built (#183, decision 0024): the officer presses "Look for ideas" in the Feed, one gated model call reads their open to-do titles with no tools, and a reply passes only if each idea has the fixed fields, an action from a short allowed list (today `set_schedule`) and a reference that was in the list sent. The three-card cap is shared with the rules above.

**Dashboards** (M3). The user asks in plain words. The model returns a view description, never HTML or code:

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
- Built (#184, decision 0025): the officer types a request in the Feed's Views block and presses once. One gated model call (the same host and gate as the idea cards) is sent the request and nothing else; the field list is in the fixed system text. A view is a title and one to four widgets over `items` or `runs`, each of `count`, `list`, `table` or `timeline` with a fixed set of filters and group-by fields. The process and the shell each check it against their own copy of the list, and the shell saves a description rebuilt from its own allowed words. A saved view is read back through the same check and drawn by code from local data. At most 12 views are kept.

## 2E. Connectors

Connectors exist only in the prototype until PRD Section 13 question 11 is answered. M2 builds Gmail first, then Google Calendar and Google Tasks.

```
connection     id, provider, type, address, label (personal | work), enabled
connector
  describe()    id, access requested, classification of what it returns
  sync(cursor)  candidates, new cursor
  push(change)  Google Tasks only
  disconnect()  revoke and delete the token, delete derived items
```

A connector returns candidate items. It writes through the same upsert as the rules.

**Several accounts.** One connector type holds any number of connections, each with its own token, cursor and label. A connection labelled `work` stays disabled until work access is approved. An account whose address the work-mail filter would block is refused whatever its label. An item records its account and never moves to another unless the user chooses it.

**Where they run.** In the background process, so the app window never holds a token. Through M3 it runs on the Mac. The performance rules forbid polling on the device, so M2 syncs on events: app launch, canvas open, wake and a manual refresh. Mail that arrives between those waits, so a morning summary can miss it. A scheduled sync of any kind needs a written performance exception. M4 moves sync to the hosted service.

**Sign-in.** The user signs in at the provider in the system browser (OAuth with PKCE). The companion never sees a password. Gmail and Calendar are requested read-only. Google Tasks needs the `tasks` scope, which can create, edit and delete. Google treats Gmail read access as a restricted scope. As the author understands it, an app left in testing mode can be used by listed test users without verification, and its refresh tokens expire after about 7 days. Check this at the start of M2.

**Mail to follow-up:**

1. Fetch messages since the cursor. The cursor starts at the day of connection, so no history is read. Attachments are never fetched.
2. Fixed filters, before any model call. Drop the whole thread if:
   - any sender or recipient, or any address in any message body, is under `gov.sg` or `edu.sg`, or on a domain list the user can edit (for example public healthcare clusters and other public bodies);
   - the subject or body carries a classification marking: Restricted, Official (Closed) or Sensitive. This also drops harmless mail that uses those words, which is the safe error.
   - Drop bulk mail too, identified by list headers and the provider's categories.
3. Before the first model call for a connection, show a preview of what would be sent. Nothing is sent until the user confirms it.
4. Send the remaining message text to the model adapter with the `personal` classification. The call has no tools.
5. The model must answer in a fixed shape: `owed_by` (`me`, `them` or `none`), `what` (up to 120 characters), `due` (a date or null) and `quote` (up to 200 characters).
6. Code validates the shape and requires the quote to appear in the message. A failure creates nothing.
7. Upsert a `proposed` follow-up item. Store the thread and message ids, the sender's display name, `what` and `quote`, encrypted. Discard the body.
8. A later reply in the same thread does not close the item. It adds "you replied, done?" or "they replied".

The filter is a guard, not a guarantee. Forwarded or pasted work text with no address or marking gets through. The author checks each mailbox before connecting it.

**How the sync runs on the Mac (#174, decision 0017 sections 2 and 5).** The sync is one request to a background process of its own, so it never holds up a chat. The process reads, filters and extracts, and asks the shell for the three things it cannot do itself. Lines are JSON, one per line, on stdin and stdout:

| Direction | Line | Meaning |
|---|---|---|
| shell to process | `{id, method: "gmail_sync", params}` | `connection` (opaque id), `self_hash` (a keyed hash of the account's own address), `since` (the read window: the start of the connect day), `after` (where the list starts: the cursor), `user_domains`, `confirmed`, `only_digests`, `threads` (threads that already have a follow-up), `limit` |
| process to shell | `{id, ask: {seq, line}}` | a Google request or `{hash: [...]}`, as `Relay::handle` takes it. The shell answers `{answer: seq, reply}`. The reply holds a status and body or a failure word, and hashes only |
| process to shell | `{id, ask: {seq, model: "begin"}}` | asks for one background model call. The shell asks `background::Gate::model_call`, and answers `{answer, go: true}` or `{answer, refused: stopped \| capped \| store, resumes_at}` |
| process to shell | `{id, ask: {seq, model: "end"}}` | the call is over. The shell answers `{answer, kept: true}`, or `{answer, refused: "stopped"}` if the switch was thrown meanwhile, and the process throws the reply away unread |
| shell to process | `{stop: true}` | the switch was thrown during a call: abort it, then say `end` |
| process to shell | `{id, result}` then `{id, done: true}` | proposals, notes on later replies, the cursor, counts, and why it stopped early, if it did |

The process holds no token and makes no model call of its own accord. Every model call goes through the gate, which counts it and refuses it when the switch is on or the cap is used. The shell reads the result again before anything is stored: exactly the nine fixed fields on a proposal, lengths and shapes, plain ids. A proposal that does not fit is counted and dropped. What is stored is a `proposed` follow-up with no action; the shell never takes an action, an address or a link from mail.

- **Preview.** While a connection has not confirmed its first batch, a sync makes no model call and returns up to five candidates: the exact text that would be sent, with the counts dropped by each filter. The text lives only in the shell's memory while the page shows it. On "Send these and start" the shell records the confirmation and runs the sync again, passing the digests of what was shown, and the process sends only those threads. Others wait for the next sync.
- **Later replies.** A thread that already has a follow-up never makes a second one. A later message in it adds a note ("You replied. Is this done?" or "They replied.") shown beside the item, and changes nothing else. Notes live in `item_notes`, apart from the item's history, so an undo never reads one.
- **Cursor.** Each sync lists mail after the newest message it fully handled (`after:`), never earlier than the connect day. It does not use Gmail's `historyId` yet; decision 0017 section 3 names the `after:` query as the fallback.
- **Triggers.** A manual refresh always runs. An event-triggered sync is skipped within five minutes of the last. Launch, canvas open and wake do not call it yet.

**Calendar (#176, decision 0017).** Read events for the next two days. Where an open item involves the same people, show it with the meeting. No model is needed, and none is reachable: the sync runs in the shell, beside the relay, and has no gate, process or adapter in it (a test checks the source).

- **Read.** One `GET calendars/primary/events` for now to now plus 48 hours, up to three pages of 100, with a `fields` mask so Google sends only ids, times, a title, the organizer, the creator and attendee addresses. No description, place, link or attendee name is asked for. All-day and cancelled events are left out: they are not meetings.
- **Filter.** The address filter runs on the organizer, the creator and every attendee. A meeting with any blocked address (`gov.sg`, `edu.sg`, the user's list) is dropped whole and never stored. There is no marking filter on a title, because the title is never sent to a model (decision 0017 section 2 asks for the address filter only).
- **Kept.** Event id, start, end, title and the keyed hash of each other attendee's address, per connection. The set is replaced at each sync, an event that has ended is not shown or kept, and a disconnect deletes the lot.
- **Match.** Made when the page asks, in the store, with no stored link: an open item of the same account whose sender hash (`external.from_hash`, put there by the mail sync) is among the meeting's attendees shows beside it, three at most. A proposed, snoozed or closed item does not. Items from Google Tasks (#177) will match the same way once they carry a person.
- **Triggers.** A manual refresh always runs. The Today page, when it opens, reads each calendar that is on, and the shell skips a read within five minutes of the last. Wake from sleep is not wired.

**Meeting notes (#262, decision 0023).** A meeting-notes source is one more place that raises `proposed` items, through the same upsert, filters, preview, gate and disconnect as mail. The shell offers the process a `NotesSource` (list notes after a time, read one) and the process asks for nothing else.

| Direction | Line | Meaning |
|---|---|---|
| shell to process | `{id, method: "notes_sync", params}` | `connection`, `since`, `after` (seconds), `user_domains`, `confirmed`, `only_digests`, `known` (notes already read, with their time), `limit` |
| process to shell | `{id, ask: {seq, line: {connection, notes: "list", after_ms}}}` or `{... notes: "get", id}` | a list of ids and times, or one note: title, time, attendees and text. The shell checks the connection, that the source is on and not paused, and refuses any other line |
| process to shell | `{id, ask: {seq, model: "begin" \| "end"}}` | the same gate as mail |
| process to shell | `{id, result}` then `{id, done}` | `proposals` (six fixed fields), `sources` (note id, title, time), `seen`, `cursor_ms`, counts, and why it stopped early |

- The filters read the title, the text and every attendee's name and address. The model sees the title, the day and the text, never an address. The reply is one object, `{items: [...]}`, at most eight items of `owed_by` (`me` or `them`), `who` (null for `me`; a name the note contains for `them`), `what`, `due` and `quote`. A quote not in the note, shorter than 12 characters, or a name the note does not contain drops that item.
- The shell reads the result again: exactly the six fields on a proposal, from a note the result names as a source, lengths and shapes. A `me` item becomes a `todo` and a `them` item a `follow_up`, both `proposed` with no action. The why line reads "from the 3 Dec Planning note" and then the quote. The note's text, its attendees and its summary are never stored.
- Disconnect deletes the items (found by the connection in `account` and in the dedupe key `notes:<connection>:<note>:<hash of what>`), the read-notes list and the cursor.

**Google Tasks, two-way from the start.** The companion's list is its own. Google Tasks syncs with it, so the list can later stand alone.

| Change | What happens |
|---|---|
| The user adds, edits or completes a task here or in Google Tasks | Syncs both ways, no question asked |
| The assistant or a rule creates or changes a synced task | Held here as a pending change. It reaches Google only after the user approves it |
| A delete that would reach Google, whoever started it | Asks first, every time |
| The user deletes a task in Google Tasks | The item here is dismissed, with undo |
| Both sides changed the same field since the last sync | The user picks one. Neither is overwritten silently |

- Synced fields are title, notes, due date and completion. The API stores only a date for `due`, so reminder times stay in the companion and a date change in Google keeps the local time.
- A task made here reaches Google only when the user picks an account and list for it. It keeps its `dedupe_key` when linked. A task pulled from Google uses `gtask:<account>:<list>:<id>`.
- A crash between creating a task in Google and saving its id must not make a second copy. The push is written down before it is sent, and the next sync matches an unlinked task against it. Test this on made-up lists before any real one.

**As built in #177.** The shell runs the sync through the relay with no model path (`connectors/tasks.rs`, a source-scan test pins this). Each link keeps the title, due date and completion both sides last agreed on. A side that differs from that has changed: one side changed is copied, the same change on both is adopted, different changes on both are a conflict left alone and counted (the picker is #178). Only inserts need a `pending_changes` row (a fingerprint of title and due date); recovery lists tasks updated since and matches them, one match links, none resends, several ask the user and send nothing. One list per account is linked, and only the user's own typed to-dos and edits are pushed. Notes are not synced yet (no item field), a task deleted in Google is dismissed here, and no DELETE is ever sent (that is #178). Task text is filtered before any model call, and a Google-made item is classed `unknown`. Each sync waits at least five minutes since the last, unless the user asks.

**As built in #178 (approval, delete and conflict).** Nothing a rule or the assistant did, and no delete, reaches Google without a yes. Waiting rows live in `task_changes` (kinds `update`, `create`, `delete`, `conflict`; one row per item, kind and field). The sync pushes a title or day only when it is what the officer last set with an edit (`task_user_edits`) and a completion only when the officer made the move; the same fields changed by a rule or the assistant, and to-dos they made, are queued with the values to send. A yes (`tasks::approve`) writes `external_change_approved` first (connection, provider, Google task id, kind, field names and who asked, never a value), then sends the stored values, with the same read-before-write as any push; if Google changed a field meanwhile, nothing is sent for it and the next sync raises a conflict. A no writes `external_change_rejected`; a rejected update or create stays as a rejected row, so the same proposal is not asked twice unless it changes. A delete from any asker (`request_delete`) only queues; the yes gives the relay a one-use approval for that task, sends one `DELETE`, then dismisses the item here, unlinked, with Undo. The page's "Delete in both places" is that same path in one press; "Delete here only" dismisses and unlinks and sends nothing. A task deleted in Google dismisses the item with the reason "Deleted in Google Tasks"; Undo brings it back here, unlinked, with no write. A field changed on both sides to different values becomes a `conflict` row with both values; "Keep Google's" takes the value here and sends nothing, "Keep here" reads the task, takes Google's value as the agreed one and sends only that field, audited as an approval. An item that has ever had a Google task is remembered (`task_once_linked`), so Undo brings it back here and no sync sends it again as new; a task deleted here only is remembered too (`task_ignored`) and the pull does not bring it back. The officer's last-set title and day are forgotten once Google's value replaces them. Rows go with the item, the link, the list and the connection. A different-field change merges without asking.
- Task text goes to a model only through the same address and marking filter as mail.

**Later.** Corporate mail and calendar use the same interface with their own route and clearance. Agency systems with APIs come through the MCP gateway. A wallet or payment connector is out of scope.

**Limits.** From M2, model calls made during sync have a daily cap, and one switch stops all background work. Extraction over the cap waits, and settings says so. The cap is 40 calls a Singapore day, a constant in the shell (`DAILY_SYNC_CAP`) that nothing at run time raises. The one switch is "Pause all" (#173): it also stops background model calls. Every background call goes through `background::Gate`, which checks the switch and the cap in one store transaction before the call, counts the call whether or not it succeeds, and throws away a reply that comes back after the switch was thrown. A store that cannot be read refuses. Chat is the officer's own turn and is not counted.

**Settings** lists every connection, its label, the access granted and the last sync, with "pause all" and "disconnect and delete". Disconnecting deletes the derived items here and changes nothing in the provider. Connecting, disconnecting and each approved or confirmed change to a connected system are audit events (`connector_connected`, `connector_refused`, `connectors_paused`, `connectors_resumed`, `connector_removed`, `external_change_approved`). The store's event list holds the first five; `external_change_approved` comes with two-way Google Tasks (#178).

## 2F. Work with the laptop closed (M4)

"Laptop closed" means the hosted service does the work. Nothing on the device runs.

| The service may | The service may not |
|---|---|
| Sync connectors on a schedule | Replay a task. Replay needs the user's device |
| Sync the user's own task edits to Google Tasks, and changes the user already approved | Make any other change in a connected system, or send mail |
| Extract follow-ups | Approve anything |
| Send due reminders to the phone | Sign in anywhere with the user's password |
| Fetch public updates | Start an assistant task |
| Prepare a draft for a task the user started, and store it | Send the draft |

An item that needs the laptop shows "ready when you open".

**Sync.** The device and the service each add to `item_events`. An item's state is the result of applying its events in time order through the state machine, skipping any that are not valid from the current state. Both sides reach the same state however late an event arrives. Event ids make a repeated delivery harmless. `done` and `dismissed` are final unless the user undoes them. Time order relies on the two clocks, which is acceptable for one user's list. This covers item state only. Field conflicts with Google Tasks follow Section 2E.

**Limits.** A daily cap on model calls, after which extraction waits for the next day and the settings screen says so. One switch stops all background work.

**Before it is built.** Choosing the host is a new decision: it will hold connector tokens, the model key and personal data. It needs its own decision record.

**Officer data.** Nothing in this section applies to the officer version until the service runs in GCC with a cleared route.

## 2G. Phone app and channels (M4)

The phone channel is the prototype's own iOS app. There is no messaging bot. A web app (PWA) may follow for people who cannot install the Mac app. It needs hosted data, so government use needs approval, and it cannot record or replay.

```
channel
  allowed        classifications it may carry; empty by default
  send(delivery) item id, title, due time
  on_reply       done | snooze (preset lengths) | dismiss
```

- The app cannot approve, start a replay, send mail or take free-text commands.
- Pairing uses a one-time code shown in the companion.
- A delivery is keyed by item, due time and channel, so a retry does not send twice.
- A push notification passes through Apple's service. By default it says only that something is due. Item names show on the phone only if the user turns them on. It never carries a quote, body or input value.
- The service checks the item's classification against the channel's list before sending. The list for the iOS app is `personal` and `synthetic`.
- Marking a synced task done on the phone is the user's own change, so it syncs.

Building it needs an Apple developer account, which is paid as far as the author knows. No channel carries government data until one is approved by name.

## 2H. Chat engine, and building toward Desk

The assistant owns items, reminders, connectors and actions. Desk, in the end, owns chat and drafting. Until then an open-source agent engine does that work behind one adapter, so Desk can replace it.

```
shell ─▶ background process ─▶ chat adapter ─┬─ mock (no API key; says it is a mock)
                                             ├─ open-source engine ─▶ model adapter ─▶ the user's route
                                             └─ Desk (only if access is confirmed)
```

The adapter's first method is `chat(messages, classification) -> stream`, which `POST /chat` already shapes.

**The prototype's background process (#219).** It is `service/`: the model adapter with a mock route, spoken to over stdin and stdout, one JSON object per line. It opens no port and reads no environment, so no `COMPANION_SERVICE_URL` is involved. The shell starts it on the first chat, from a Node path fixed when the shell is built (`COMPANION_NODE`, else `/opt/homebrew/bin/node`) with a cleared environment, and it stops when idle. There is no engine in it (decision 0011). Its gate accepts only `personal` and `synthetic`, and it refuses recovery requests, so a replay in the prototype asks the officer. The officer build keeps the HTTP path below.

**Choosing the engine.** M1 starts with a trial. Pi is tried first. It passed on 3 Dec 2026, but M1 takes no engine and calls the model adapter directly (decision 0011). opencode (MIT), Pi (MIT), Goose (Apache-2.0) and Codex (Apache-2.0) have suitable licences. An engine passes only if:

- its shell and file tools can be turned off, and a test proves a prompt cannot reach them;
- every model call it makes goes through the model adapter, with no call of its own;
- it streams replies, and costs nothing when idle;
- it can be swapped without changing the shell.

If none passes, M1 calls the model adapter directly.

**The user's own key.** The user can add an API key for an OpenAI-compatible endpoint, or an Anthropic API key. The GovTech AI platform says it offers OpenAI-compatible interfaces. Whether its keys may be used this way is not checked. The key is typed into a native prompt, not the web view, kept in the macOS keychain, read only by the background process and never logged. Without a key, chat answers with the mock. Signing in with a Claude.ai account is not planned, because Anthropic requires its prior approval for third-party products. A user's key does not clear work data: the route's classification ceiling still applies.

**Desk.** Nothing is known yet about what Desk lets another application do (PRD Section 13, questions 3 and 5). Ask the Desk team whether they plan proactive tracking and reminders (if they do, this product's case changes), whether another app can open Desk with a prefilled prompt, which model route and clearance they use and whether it can be shared, what mail and calendar connectors they plan, and who owns the conversation. No design here depends on the answers. The companion does not scrape Desk's web pages or reuse the user's browser session.

## 2I. Content the assistant did not write

Mail, calendar invites, task text from other people, feed articles and Desk text can all contain instructions aimed at the assistant.

- Model calls that process mail and other connected or fetched content have no tools and return a fixed shape that code validates. They do not go through the chat engine.
- The chat engine runs with shell and file tools off. When the user discusses a card in chat, that content gets no tools either.
- The content can only create `proposed` items.
- Code chooses the action type. Content cannot name a task to run, an address to send to or a link to open by itself.
- Everything is drawn as text. Links are shown in full and open only on a click.
- An input that came from outside content is shown to the user before a replay uses it, and the approval card still applies.
- A test set of synthetic injection messages checks that none of them produces anything but a proposal.

These rules limit what bad content can do. They do not stop a model from writing a misleading title or quote. The user reads the source before relying on it.

## 3. Components

### 3.1 Shell app

The shell is what the user sees: the menu-bar icon, chat, today's list, the task list, notifications settings, and for replay the progress view, approval card and review screen. It also runs the reminder rules (Section 2B) and schedules notifications. The rules are a Rust module over the local store, with no UI code in it.

**Prototype main window (decision 0018).** The officer build is the menu-bar popup described above and is unchanged. The prototype build runs as a normal Mac app: one window labelled `main` (`main.html`, 900 by 640, resizable), a Dock icon and a Cmd+Tab entry. It stays open when focus moves away. The red button and Cmd+W hide it, the Dock icon (`RunEvent::Reopen`) shows it again, and Cmd+Q, the Dock Quit and the tray Quit end the app. A clicked notification shows it on that item. Cmd+Shift+Space and the tray click open the quick-capture panel instead (`quick.html`, a 560 by 440 glass panel with one input, label `quick`), whose web view is destroyed on blur like the officer popup's: the page saves its line and date to Rust (`Session.quick`, memory only) on every change, a to-do added there makes Rust emit `items-changed` to the main window (allowed by `capabilities/main-events.json`, `core:event:allow-listen` for `main` only), and a waiting approval card is shown to it read-only, never answered (decision 0018). The pending to-do card is also held in Rust memory (`Session.card`, never on disk, never in chat history), so a rebuilt page asks the same question again. Which shell a build runs is `window::shell(PROFILE)`. The main window has a sidebar of Chat, Today, Tasks and Settings (`main.js`); Today, Tasks and Settings are the popup's list, drawn by the same `today.js` without its tab row. The main window is the prototype's written exception to the idle rule in Section 10.

**UI design.** The UI uses the design, animation and library-choice skills from `emilkowalski/skills` (MIT), copied into `.claude/skills/` (its README records the source commit). Each is read before it is added to this repo. The Swift and mobile ones are added when the iOS app starts. Where one overlaps a shinstack design skill, Emil's comes first for this app; this document and `CLAUDE.md` win over a skill's recipe.

**Recommended: Tauri v2** (Rust core, web UI). One UI codebase for macOS and Windows. Its idle memory is a fraction of Electron's, which matters on slow laptops. It runs the executor as a sidecar process. Alternatives considered:

- Electron: same cross-platform benefit, but it ships a full Chromium per app. It is too heavy for the target laptop.
- Native SwiftUI, then WinUI later: the best macOS fit, but two UIs to build and maintain for one person.

The recording indicator (R-1) is drawn by the executor.

### 3.2 Executor process

The executor is one native process for each operating system. It contains the recorder, the replay engine and the element resolver, and talks to the shell over JSON-RPC on stdio. The task format and the RPC protocol are the same on both operating systems.

| | macOS (built) | Windows (later, with replay) |
|---|---|---|
| Language | Swift | C# (.NET) |
| Read the UI | Accessibility API (`AXUIElement`, `AXObserver`) | UI Automation |
| Watch input while recording | Listen-only `CGEventTap` | Low-level hooks (`SetWindowsHookEx`) |
| Act during replay | Accessibility actions (`AXPress`, set `AXValue`) first; synthetic `CGEvent` input as fallback | UI Automation patterns (`Invoke`, `Value`) first; `SendInput` as fallback |
| Permissions | Accessibility, Input Monitoring. Screen Recording only if the vision fallback is on | Usually none, but managed policy may block hooks |

**Why native and not a browser extension.** Officer workflows cross applications: a spreadsheet into a web form, an email into a case system. A browser extension sees only the browser. The operating system's accessibility tree covers native apps and web pages alike, because Chrome, Edge and Safari expose page content through it, including the HTML `id` as `AXDOMIdentifier`. One executor covers every application the officer uses.

**Why accessibility actions before synthetic clicks.** `AXPress` on a button works wherever the window is, whether it is partly covered, and at any screen scale. A synthetic click at coordinates fails on all three. Synthetic input is the fallback for controls that do not support accessibility actions.

### 3.3 Companion service

**Recommended:** TypeScript on Node, to match the repo's gantry hooks. It runs in three places over time:

| Stage | Where | Does |
|---|---|---|
| M1 to M3 | A local background process on the Mac, started when needed and stopped when idle | Chat adapter, model adapter, then connectors (2E). The shell, not this process, fetches public feeds in the prototype (decision 0020), so this process stays without network access |
| M4 | A hosted service | The same, plus the background worker (2F) and the phone channel (2G) |
| Officer rollout | A thin service in GCC | Model adapter, audit sync, agent registration, and what officers are approved to use |

Reminders do not use it.

**The user's key (prototype).** The app window and web view never hold it. It is typed into a native prompt, kept in the macOS keychain and read only by the local background process (Section 2H). A decision record comes before any code that uses it.

In the prototype the model adapter sits behind stdin and stdout in `service/` (Section 2H) and serves chat only. For officers it serves `POST /chat` (streamed) and `POST /recover` over HTTP. It enforces the classification ceiling, and logs each call's metadata, never its content. In GCC it holds the route credentials. Audit sync stores the client's audit records where the owning team and auditors can read them (A-4). Agent registration is one record describing the companion, its owner and its tools, shaped to move to the Assistant Desk registry. Officer sign-in uses the officer's existing government identity. Which provider is an open question (Section 15).

### 3.4 Local store

SQLite on the device, in the user's application-support folder, encrypted at rest with a key in the operating system's keychain.

| Table | Holds |
|---|---|
| `tasks` | Recorded tasks (Section 4), one row per version |
| `runs` | One row per replay or list run: task version, inputs source, status |
| `run_items` | One row per list item: state (Section 6), last step reached |
| `audit` | Append-only, hash-chained records (Section 7) |
| `chat` | Chat history, kept on the device only |
| `items`, `item_events`, `rule_state`, `notifications` | The one list and its rules (Section 2A). Built: the tables and the store's item API. The run rules also need `ended_at` and `end_reason` on `runs`, to be added |
| `connections`, `sync_state`, `pending_changes` | Connected accounts, cursors, and Google Tasks changes waiting to be sent or approved. Tokens are not in these tables. M2, to be added |
| `feed_sources`, `update_texts` | The feeds the user follows, and each update's excerpt, which goes at 14 days. Prototype only. Built (#181) |
| `dashboards` | Saved view descriptions, prototype only. M3, to be added |

The store also holds task notes and verification state, which already exist.

## 4. The recorded-task format

The task format is the product's core asset. Version 1 is meant to let later work add fields without breaking tasks already recorded. It is defined as a JSON Schema in `schema/task.v1.json`.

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
7. A recording never outlives the shell. The recorder's input is a pipe the shell holds open, and the shell writes to it. A `.` goes in at spawn and then every 2 seconds, from the shell's main thread, so a shell that is stopped (Ctrl-Z) or whose event loop is hung stops beating. A `Q` goes in at quit, just before the pipe is closed. The recorder turns the tap and indicator off and writes nothing, even when a stop is already under way, when the pipe closes (the shell crashed or was killed), when it reads a `Q`, or when 30 seconds pass with no beat. The 30 seconds start at the first byte it receives, and each beat restarts them. When they pass, the recorder reads what is waiting before it decides, because a long accessibility read can leave beats unread. The limit is long on purpose: a managed laptop can delay a background app's timers, and a false stop throws away an officer's recording. A pipe or a socket on input is watched the same way. Run by hand with a terminal or `/dev/null` as input, or a pipe nobody writes to, the recorder stops on its menu item or a signal. Typing into such a pipe counts as a beat, and a typed `Q` stops it. The recorder runs in its own process group, so Ctrl-C or a closed terminal reaches it only through the pipe. Quitting the shell sends `Q`, closes the pipe, waits up to 6 seconds for the recorder to end, kills one that does not and waits 1 second more, so quit takes about 7 seconds at worst. The recorder gives each accessibility write a 2-second timeout, so its two writes that undo what it turned on fit inside the 6 seconds. A recorder killed after the quit bound can't turn the browser's accessibility attributes back off; the lifeline and the quit message leave SIGKILL only for a recorder that is truly hung. The shell deletes the recorder's file as soon as it has read it, so a draft under review is in memory only. A shell that dies between the write and that read can leave a file, which the next launch removes unless the app that made it is still running (a second instance).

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
- A task with no step that asks for approval cannot run over a list (#113): its rows would act without ever reaching `committing`. A step asks if `consequential` is not `no`, if it is a `press`, if it is a `set_value` not aimed at a text field, or if it is a `select` not aimed at a pop-up or combo box or whose option comes from row input (#143, decision 0012; a menu button is not a pop-up). This is the executor's rule without its commit-word checks (target label and fixed option), so the shell can only refuse more than the executor would. So a row reported `finished` without an accepted approval skipped the gate: it becomes `done` only from `committing`, and is otherwise `unknown` (#130, decision 0014). A step the shell cannot read refuses the whole task. Start and resume are refused before a run is made, the list-run slot is claimed or the executor starts, including for a run made before this rule. The officer can still answer its rows and end it.
- Approval is per item in Phase 1. Batch approval (E-7) is a later setting with a capped batch size, and still stops at the first divergence.

## 7. Approval gate and audit trail

### 7.1 Approval

Before a step with `consequential: "yes"` (or `"unknown"`), the executor pauses and the shell shows the approval card: the step's `approval.summary` filled with this run's inputs, the target app, and whether the action can be undone. Only an explicit approve or reject from the officer continues the run. No timeout counts as consent. The executor also pauses, whatever the flag says, before a press, before typing or choosing in something that is not a field, before every menu or pop-up choice taken from row input, and before a target label or fixed option that reads like a commit (#143, decision 0012).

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

Events: `run_started`, `approved`, `rejected`, `step_diverged`, `recovered`, `run_stopped`, `run_finished`, `item_marked_by_officer`, `task_saved`, `task_shared`, `task_handed_over`, and for connectors (prototype build, no values: the connection id, provider, label and counts) `connector_connected`, `connector_refused`, `connectors_paused`, `connectors_resumed`, `connector_removed`, `external_change_approved`, `external_change_rejected` (a change a rule or the assistant made, or a delete, that the officer approved or refused: the connection, the Google task id, the kind, the field names and who asked, never a value), and for scheduled assistant runs (prototype build, decision 0023: ids, the occurrence time, who set the schedule, whether it ran late and the outcome, never the task's words) `schedule_set`, `schedule_changed`, `schedule_run_started`, `schedule_run_ended`.

Each record carries the hash of the one before it, so a missing or edited record breaks the chain and shows up on verification, unless whoever changed it also recomputed the hashes (see the limits below).

**Decided (decision 0005):** the record stores the values the officer approved, encrypted, in the local audit store only. Retention defaults to 7 years (2555 days), as config. A central copy comes with #29.

How it is built. The shell owns the store and the officer's identity. The executor asks over the stdio JSON-RPC (`audit.append`, `approval.request`) and the shell writes the record through the store's API; the executor cannot set the officer, task, run, row or time. The `shown` of an `approved` record is the card the shell showed, as JSON, not the executor's text; a `rejected` record has no `shown`. The shell rebuilds the card from the fields the screen draws, with their types, and drops any other; a card that is missing or mistypes a field, or is over 16 KiB, is answered no and never shown. A yes covers one `approved` record for its step, and ends unused at any other record or when progress reports a step started or done. A run does not start if a step id is not as the task schema writes it. A refused `approved` marks its list row `unknown` whatever the executor then reports, and the run stops with an error if the mark cannot be saved (#130, decision 0014). Terminal `executor-macos replay` writes no trail, so only test builds run it: a release build refuses it with exit 2. `approved` is written before the action runs, and a failed write stops the run. `executor-macos verify-audit` reads the shell's JSONL export on stdin and exits 0 when the chain is intact, or 5 naming the sequence number of the first bad or missing record. Recovery (5.4) produces `recovered`. The `item_marked_by_officer`, `task_shared` and `task_handed_over` events are allowed by the store but have no producer yet.

Progress and stop (#28). The executor sends `run.progress` notifications (`started`, `done`, `paused`, `resumed`, with `step`, `say`, `index`, `total`); the shell draws them in a progress window. The shell sends `replay.pause`, `replay.resume` and `replay.stop` as notifications (no id, no reply), each a whole line written at once. The executor reads them without a second thread: it polls stdin between steps and every 0.1 s while a step waits, so a stop cancels a waiting step within 500 ms and leaves the app as it is. Pause holds between steps; end of input while paused means stop. A stop is written as `run_stopped` (the step it came at, what completed, what did not) and then `run_finished` "stopped", not as a rejection. If a stop was asked and the run ends diverged, `run_stopped` follows `step_diverged`, a step an action was tried on (by the step or by recovery) is not listed as not run, and `run_finished` stays "diverged". A stop while an approval card is open answers it no; an approval followed by a stop before the action is not recorded as approved. A stop never cancels an `audit.append` wait (only the officer's question): the record is written, then the run stops. A stop between `approved` and the action is recorded in `run_stopped` as "approval recorded, action not taken". The shell sends a stop pressed before the executor exists only after `replay.start`, and puts up no card once a stop is asked. A pause pressed while a card is open holds the approved step until resume. If the executor has not ended the run 2 s after a stop, the shell ends the process and writes `run_stopped` and `run_finished` itself, saying the executor was ended and naming the step in flight, whose effect is unknown. Both records name the list row, and that step, when there is one. Once the executor has recorded `run_finished`, the shell adds neither. The shell still accepts an `approved` that follows a real yes and then a stop (decision 0014). The stop shortcut (Cmd+Shift+Period) is registered only while a run is on.

Limits. The hashes use no secret. Anyone holding a plain-text export can edit it or cut its tail, recompute the hashes and rewrite the control line, with no key, so `verify-audit` shows only that an export is consistent with itself, not that it matches what was written. On the device (decision 0007), whoever holds the store key can rewrite the live trail, and someone with access to the files, even without the key, can restore an older copy of the store or delete it, and the check still passes. The off-device anchor is audit sync to the service (#29), a copy the device's key holder cannot rewrite. It is not built, and even then records changed before their first sync are outside what it can show. The device also does not defend against another local process: `executor-macos serve` does not check that the shell is its caller, so another caller can answer its approval and audit requests itself, and steps run with nothing written to the shell's store (decision 0013, to be revisited before any officer build).

## 8. Chat

Chat is deliberately thin: one conversation view, drafting and summarising, and documents dropped in from the user's machine. The shell sends the conversation to `POST /chat`, and the reply streams back through the chat adapter (Section 2H), so Desk can replace the interim engine. History stays on the device. Chat adds no shell or file tools, retrieval or memory. It can add a task or propose one through the same upsert as the rules.

## 9. Data handling

| Data | Where it lives | Leaves the device? |
|---|---|---|
| Recorded task (steps, descriptors, input names) | Local store; shared store at officer rollout | Yes, to the library store. Holds no values |
| Input values (typed at run time, list rows, `read` values) | Memory during a run | Only to the cleared model route during recovery, and masked unless the route is cleared for them |
| Values the officer approved | Encrypted local audit store (decision 0005), 7 years by default | Central copy later, via #29 |
| Screenshots | Memory only, vision fallback only | Only to the cleared route. Never stored |
| Chat content and dropped documents | Local chat history. A suggested to-do's title goes to the item list | To the model route. With no key, nowhere |
| The user's model API key | macOS keychain | Only to the provider, as its credential |
| Items typed or made by rules | Encrypted local store | To Google Tasks only for a linked task, under the rules in 2E. To the model only if the user discusses one in chat. In M4, to the hosted service |
| Notification text | The operating system's notification store | No. Titles only, or no names with "hide names" |
| Mail bodies (prototype) | Memory during extraction. The M4 service does the same | To the prototype route, after the filters in 2E. Never stored |
| Follow-up summary and quote (prototype) | Prototype store, encrypted. From M4 also the hosted service | The title and due time to the phone app. Quotes do not go. A title reaches Google Tasks only if the user approves |
| Connector tokens (prototype) | macOS keychain through M3, then the service's secret store | Only to the provider |
| Public feed articles (prototype) | Title, link and excerpt in the prototype store, encrypted. The excerpt goes at 14 days | To the prototype route, as `personal`, only if the user discusses a card. The shell fetches the feed itself from the public internet |
| Password fields | Never read | No |

The companion service checks each request against the route's classification ceiling. Each request carries a classification set by the task, or by the officer for chat. A request above the ceiling is refused, never downgraded. M1 is built and tested on made-up data. Before the author's own key is used on real information, he chooses the model account and checks its data terms. Real mail and Google Tasks also need the Mac chosen, GovTech device policy checked and GRL's data governance view on other people's mail. Before either, every review owed in issue #195 is done or has a follow-up issue (CLAUDE.md, Review rules). The repository is public. The prototype's code lives in it, but no mail content, token, key, screenshot of personal data or fixture taken from real data is ever committed.

## 10. Performance budget

| State | Allowed | Target |
|---|---|---|
| Idle | Shell process asleep; executor and background processes not running. Pending reminders are held by the operating system (2C) | 0.0% CPU on average over 60 s. Shell memory held at or under 20 MB physical footprint (`footprint <pid>`, canvas closed, no web view process). Set from #24: first Tauri build measured 11 MB on a dev Mac (RSS 61 MB, which counts shared system libraries). Canvas open adds a web content process of about 30 MB RSS and takes the shell to 17 MB footprint. #25 re-measures on a SEED Mac. 10 Dec 2026 (#166): not measured with a reminder pending. The first launch of the newly signed prototype bundle raised a keychain prompt for the store key, so the shell sat blocked reading it, and notification permission came back `off` with no one to answer, so no request could be held. Redo it by hand: allow the keychain prompt and the notification prompt once, then run `--notify-check --probe`, `top -l 61 -s 1 -stats pid,cpu -pid PID` and `footprint PID` |
| Recording | One listen-only event tap; accessibility queries on each event | No input lag the officer can notice on the target laptop |
| Replay | Accessibility observers on the target app only | Step overhead (resolve plus check, excluding the app's own response time) under 300 ms on SEED. Measured on a slower machine before the pilot |

The idle row describes the officer build. The prototype build keeps its main window, and so a web view, while the app runs (decision 0018). That window runs no timers or polling; a static test fails if one is added.

Rules run on events, so their budget is per run: under 50 ms over a store with 100 tasks and 10,000 runs, a target not yet measured.

A known risk: when an assistive technology is active, Chrome and Edge build the full accessibility tree for each page, which costs CPU on heavy pages. Measure it on the stand-in apps in Phase 0, and on the pilot's real application before the pilot window.

## 11. Testing

- **Stand-in apps** (`stand-in/`): small local web apps rebuilt from DXD workflow shapes, with synthetic data. Phase 0 starts with an account-provisioning form fed from a spreadsheet. Each app has perturbation switches: added latency, reordered lists, an extra confirmation dialog, a renamed button.
- **Reliability harness**: replays a task N times for each perturbation and reports the success rate, failed runs included. The Phase 0 replay bar comes from this report.
- **Unit tests**: schema validation, resolver ranking, list-run state transitions (including a crash during `committing`), the audit hash chain, and the classification ceiling.
- **Reminder rules**: table tests with a fake clock for each rule, the weekly and monthly edges, upsert after a crash, mute and undo, the daily cap, that a closed item's notification is cancelled, and that a quiet stopped item does not silence the next due date.
- **Items**: the state machine, sync events arriving late and twice.
- **Prototype guards**: the work-mail filter runs before any model call, nothing is sent before the preview is confirmed, a work account stays off, the injection set only creates proposals, the chat engine cannot reach a shell or file, no model call bypasses the adapter, the key never reaches the web view or a log, the dashboard validator rejects unknown parts, the phone channel rejects approve and run, and the officer route refuses `personal`, the spending cap holds and the stop switch stops background work. All fixtures are synthetic.
- **Google Tasks sync**: an assistant change waits for approval, a delete asks first, a conflict asks, and a crash during a push leaves one copy.
- **Tape** (good to have, no longer a gate): a screen recording of a verified replay on SEED made with the operating system's own recorder. It is not a feature of the companion.

## 12. What each milestone builds

Milestones run in order. PRD Section 11 has the exit checks. The section keeps its number.

**M1: Core.** Made-up data only until the model account is chosen.

1. Items with owner and work status, typed to-dos, the task list and the today view (2A, 2B).
2. To-do series, `task_due` and mute.
3. The notification spike and its decision record, then notifications, limits and usage events (2C).
4. The decision record for a local process holding the user's key. Then the background process, the model adapter route for that key, and the mock (2H, 3.3).
5. The chat engine trial and its decision record, then chat and drafting. Assistant tasks that start only on request.
6. The design skills, added before the first new UI work (3.1).

**M2: Connectors.** First the decision record on connector data. Connections and several accounts, with settings, disconnect and delete. Then the spending cap and the stop switch, before mail makes any model call. Then Gmail with the filters, preview and injection tests, then Calendar, then Google Tasks two-way. Before any real account: the checks in Section 9. The build ends with its UAT. The four-week window (PRD Section 10) then runs alongside M3 as a separate check.

**M3: Extras.** Public updates and the feed, rule-based and model-written ideas, dashboards.

**M4: Always on.** The host decision record, the hosted service and worker, item sync, then the iOS app and push.

**Good to have, built:** record, review and replay, approval and audit trail, list runs, recovery, task notes and versioning, chat against a stub route. This code gets safety fixes only. The run-based reminder rules, replay from a reminder, the Windows executor and a shared task library come after M4, if at all.

**Officer rollout, after the prototype and only with approval:** corporate connectors, Desk if available, the service in GCC with a cleared route, GCC sign-in and audit sync (#19, #20, #29), approved channels, task sync and handover.

## 13. Repository layout

```
executor-macos/     Swift package: recorder, replay, resolver, RPC
shell/              Tauri app; reminder rules in src-tauri/src/assistant/ (not yet created)
model-adapter/      Model adapter and classification ceiling, TypeScript
service/            Background process, later the hosted service: chat adapter, connectors, worker, TypeScript (not yet created)
ios/                iOS app, M4 (not yet created)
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
8. `0009-local-model-key.md`: the shell holds the user's model key and sends with it.
9. `0010-reminders-held-by-macos.md`: macOS holds and fires reminders, through a native call from the shell. Written.
10. `0011-chat-engine.md`: M1 chat calls the model adapter directly, with no chat engine.
11. `0012-select-from-input-asks.md`: a menu or pop-up option taken from row input asks first. Written.
12. `0013-serve-trusts-its-caller.md`: the device does not defend against another local process; revisited before any officer build.
13. `0014-approved-after-stop-is-kept.md`: an `approved` after a yes and a stop is kept; the rest of #130 is refused. Written.
14. `0017-connector-data-and-google-tasks.md`: what connectors store, the filters before a model call, sync timing, Google tokens, delete rules and two-way Google Tasks, with Google's rules checked. Proposed.

15. `0020-public-feed.md`: the prototype's public feed: the shell fetches public https addresses only, 5 updates a day, 14 days, Discuss with no tools. Written.

Still to write, each before the code that depends on it: the M4 host and the phone channel. Any performance exception gets its own record.

## 15. Open technical questions

| Question | How to find out | Blocks |
|---|---|---|
| Which open-source engine passes the tests in Section 2H? | Answered: Pi's agent core passes, and M1 uses no engine (decision 0011) | Nothing |
| How good is Excel for Mac's accessibility tree for reading cells? | Spike, if replay work resumes | Replay on spreadsheets |
| What does Chrome's full accessibility tree cost in CPU on the stand-in apps and a real app? | Measure | Any officer use of replay |
| Which identity provider does the companion service use for officer sign-in? | Ask the GCC and identity teams | A hosted officer service |
| Which model route is cleared for officer data, and which models? | PRD Section 13, question 2 | Model features for officers |
| What happens to a pending reminder across sleep and restart, and on a click with the app quit? | The live check in decision 0010 | M1 notifications live check |
| What does Desk let another application do? | Ask the Desk team (Section 2H) | Real Desk integration |
| Are the repeat patterns and nudge limits right? | Tune during the author's own use | The four-week window |
| Do Gmail testing-mode access and token expiry work as assumed? | Check Google's current rules | M2 |
| How often does follow-up extraction miss or invent? | Weekly review on the personal mailbox | Asking for corporate access |
| Can Google Tasks pushes be made safe to repeat? | Test on made-up lists | M2 Google Tasks |
| Do an officer's agency apps expose usable accessibility trees? | Inspect them with Accessibility Inspector or Inspect.exe | Any officer use of replay |
