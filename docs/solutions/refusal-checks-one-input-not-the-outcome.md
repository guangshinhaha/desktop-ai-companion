# A new refusal is bypassed by another input that reaches the same state

**Problem:** Review of PR #266 failed at head 8d1b02c: an assistant draft with `Origin::UserScheduled` and kind `todo` was stored as `open`, even though the new check refused `Origin::Typed`. A repro test printed `Open`.
**Cause:** The check in `shell/src-tauri/src/store/items.rs` tested one input value (`Origin::Typed`). The rule it was meant to enforce was about the outcome: an assistant-made item must start `proposed`. Other origins and kinds reached `open` through `start_state`, and nothing tested them.
**Fix:** Write a guard on the state or effect the rule names, not on one input value. Then sweep every input combination that can reach that state (for items: every `Kind` × `Origin` through `Via::Assistant`), and assert the row and event count are unchanged on each refusal. Word the matching docs line by the outcome too.
**Seen in:** #201, PR #266 (round 1 review FAIL at 8d1b02c; fixed in 9341d2f, which refuses any assistant draft whose starting state is not `proposed`).
