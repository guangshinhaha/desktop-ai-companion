# 0013: `executor-macos serve` trusts whoever drives it

Status: accepted limit for the prototype (Shin, triage, 1 Dec, the Decided item on #136). To be revisited before any officer build. Refs #136, #131, #29.

## Decision

The device does not defend against another local process. `executor-macos serve` does not check that the shell is its caller, in debug or release builds, and we add no check now.

## What this allows

`serve` takes `replay.start` from whatever process holds its standard input, and sends `approval.request` and `audit.append` back to that same process. So another local process can start the executor, give it a task and inputs of its own, answer yes to each approval and return a sequence number for each audit append. Consequential steps then run with no officer asked and nothing written to the shell's store.

The approval gate and the audit trail therefore cover runs the shell starts, and no others. A passing `verify_audit` says nothing about runs another caller started. Audit sync (#29) would not show them either, because it copies records from the shell's side and there are none.

The release-build refusal of terminal `replay` (#131) does not close this. The shell itself uses `serve`, so the same refusal cannot apply to it.

The executor still needs macOS Accessibility permission to act. Which process that permission is checked against when something other than the shell starts the executor has not been tested here, and this decision does not rely on it.

## Before any officer build

Reopen this before an officer build goes to anyone. The call then is how `serve` knows its caller is the shell, or an explicit decision to keep the limit for officers. A check on the caller is likely to need code signing, which the repo does not set up today.
