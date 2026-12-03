# 0012: A menu or pop-up option taken from row input asks first

Status: built for #143 (`risk:high`: approval gate); line-by-line review pending. Refs #143, #33, #113, decision 0006, TD sections 6 and 7.1. Numbers 0010 and 0011 belong to other open pull requests.

## Context

Whether a menu or pop-up step asked for approval depended on the control's label and the task's flag, never on the option chosen. With the option taken from row input, a step marked not consequential could choose "Delete record" before any approval card. The messages for the stopped row then said nothing had been done, although earlier steps had run.

## Decision

- **Every menu or pop-up choice taken from row input asks for approval** (Shin, triage, 1 Dec), whatever the task's flag and the control's label say. It is decided from the task file alone, so the gate reads no run value to decide it, and the shell can count it before a run.
- **A fixed option that reads like a commit asks too** (`looksLikeCommit`). A fixed option is known when the task loads. This is in the executor only. Any other fixed option does not ask, so plain field steps are not gated.
- **A menu button is no longer a choice control.** Its items are commands, and the recorder already records it as a press. A `select` on `AXMenuButton` always asks.
- **No message says nothing was done after a step acted.** The terminal names the steps already done, and says to check the app when an action was tried. A rejected list row says it was not submitted and that fields filled before may still show in the app. The two "a dialog is open" stop reasons now speak only of the dialog and the step's own action.
- **Retry on a `rejected` row still goes to `pending`.** A row ends `rejected` only when the officer said no at its first card. Before that card only steps that do not ask have run: typing into a text field, or a fixed choice that does not read like a commit. Running them again sets the same field to the same value.

## What it costs

- In list runs, the test provisioning task takes its School and Role from the row, so each row shows three cards instead of one. The first approved card moves the row to `committing` and the screen then shows "Being submitted". A no at a later card leaves the row `unknown`, and the run stops until the officer checks the app. This is decision 0006's never-twice rule as written. It is not loosened here.
- A recorded choice step has no approval summary, so its card says the task gives none. It still shows what will be chosen where, and this run's values.

## Limits

- The fixed-option rule catches only the words in `looksLikeCommit` (`ReplayTask.swift`). A fixed option such as "Suspended", "Archive" or "Cancel" does not ask.
- A `set_value` from input into an `AXComboBox` still does not ask. It types text and does not pick from the menu, so a combo box whose typed text sets off an action is not caught.
- The shell's count leaves out the commit-word rules, so it can count fewer steps than the executor asks for, never more.
- Recovery treats a menu button as no field, so it no longer reads or sends its value.
- Tried against a fake host and made-up data, not against a real app.
