# 0022: Assistant tasks start only when the officer presses Start

Status: built for #171 (`risk:high`: approval gate and audit trail; line-by-line review pending in #195). Refs #171, TD sections 2A and 2I.

## Decisions

- **One closed table for `work`.** `not_started` to `working`; `working` to `ready`, `failed` or `waiting_approval`; `waiting_approval` to `working` or `failed`. Nothing else, and `ready` and `failed` are final. `next_work` in `store/items.rs` is that table, and a test walks all 25 pairs.
- **Start is a token.** `Store::start_work` takes a `UserStart`. Its field is private, and the one function that makes it is called in one place. A test reads `src/` and fails if a second caller appears (a text check that catches a plain second call, not a seal, #313). A rule, a notification, a sync, an accepted proposal, a launch or a wake has no way to get one. The history row is `work_started` with `via = shell`. **Amended by 0023 (#261):** the constructor is `UserStart::confirmed(StartedBy)`, called only by `assistant::begin`; the Start command passes `StartedBy::Button`, and a schedule the officer confirmed passes a store `Claim`. Start also now needs `work = not_started`, so it cannot resume a task waiting for an approval.
- **Accepting a proposal changes `state` only.** `work` stays `not_started`, so an accepted assistant item still waits for Start.
- **A crash shows failed.** At launch, every task still `working` becomes `failed` with a `work_interrupted` event. It is never put back to `not_started` and never resumed (#113: a task that ran twice). A panic or an adapter error during a run ends `failed` too.
- **The draft goes through the chat adapter alone.** The same service as chat, with the task's own classification and no tools. The task path imports no network, process, file, notification, executor or approval code (a test checks the imports). The reply's suggested to-do, if any, is ignored.
- **The draft lives in a new table, `assistant_output`,** linked to its item, in the encrypted store. It is deleted when the 90-day purge deletes the item. It is not in `chat`, which holds conversations.

## Calls made for Shin (all easy to undo)

- **`waiting_approval` is defined and labelled, but nothing in M1 produces it.** Nothing in M1 sends or changes anything outside the app. The first feature that does will produce it.
- **A failed task is final.** A second try is a new task. Letting Start run on `failed` later needs one more allowed move and its own history event; taking it away later would be harder.
- **"Wake" means the macOS wake notification the rules already listen to.** The test runs every path that wake, launch and the canvas opening run (the rule pass, the notification plan and the launch sweep) and shows `not_started` after each. The source scan shows none can build the token.

## Limits

- The Start command returns as soon as the task is `working`. The draft is made on a thread, and the canvas reads the list again on `items-changed`. If the app quits first, the next launch marks the task failed.
- A task with no classification chosen is stored as `unknown`, which the adapter refuses, so it ends `failed`. The canvas does not let one be added without a level.
- The launch sweep cannot tell a dead run from another running copy of the app. A second instance started while a task is working marks it failed, and the first instance's draft is then dropped. It fails safe and never runs twice. There is no single-instance guard today.
- Done or dismiss on a working task does not stop its run. The run ends on its own, and the closed item keeps its closing time for the purge.
