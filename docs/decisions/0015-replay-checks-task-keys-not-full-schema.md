# 0015: Replay refuses unknown task keys; it does not run the full schema validator

Status: built for #76 (`risk:high`: approval gate, redaction); line-by-line review pending. Refs #76, #27, decision 0012, TD section 4. Number 0013 belongs to open pull request #221 and 0014 is on main.

## Context

The Fable review of the replay path (24 Nov) asked that replay run the task schema validator. `ReplayTask.load` already refuses most things, but a probe found one real gap: it ignored keys it did not read, so a step could carry an extra literal (`"text": "Alex Example Tan"`, the schema's `step-extra-literal-field` mutation) that no card or review screen would show.

## Decision

- **No JSON Schema engine in the executor.** That would be a new Swift dependency, against CLAUDE.md's "no new dependency without need".
- **`ReplayTask.load` stays a strict parser.** It refuses every action, check kind and value form it cannot run safely, and now also refuses any key outside task/v1 at the top level, app, input, precondition, step, approval and check (`ReplayTask.allowedKeys`). The error names the key, never its value. Descriptors were already strict.
- **A test keeps the allow-list equal to `schema/task.v1.json`.** A schema change that adds a key fails that test until the executor allows it.
- **The shell checks the full shape at save** (`shell/src-tauri/src/review.rs` `check_task`, built from the same schema file) and then sends the saved body unchanged (`approval.rs:85`).
- **The schema-only rules the executor skips** (id pattern, version, author, created format) have no bearing on replay safety.
- **Terminal replay runs in test builds only** (`TerminalReplayPolicy`).
- **The card says the undo flag is the task's claim** ("Task claims it can be undone (not checked)"). The shell's card already says the companion cannot check it, so it is unchanged.

## What it costs

- A task saved before `check_task` existed, with a key outside task/v1, is now refused at replay.
- Two checks can drift: the schema and the Swift list. The drift test is the guard.

## Limits

- **Item 4 (redaction).** A person's name in a button label outside a link or a row cannot be caught by a pattern. The review screen (#26) is where the officer sees every label. So the recorder drops labels on links and on presses inside rows, keeping only labels made entirely of plain control words (Delete, Edit, Read more). Every press is still gated, and the card shows the live element's label.
- **Item 7 (inputs file).** A file owned by another user is refused, but that case cannot be tested without root.
