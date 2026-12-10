# A UI test that sets state directly passes when the change handler is broken

**Problem:** `shell/ui/test/listrun.test.cjs` stayed at 25/25 when the dropdown's change handler stored `sel.value` (a string) instead of `Number(sel.value)`. Every column chosen by hand would then break Start, and no test caught it.
**Cause:** The tests assign `ui.state.mapping` directly and never fire the select's `change` event, so the handler code never runs.
**Fix:** For a control that writes state, start from the state the real preview produces (`suggested: {}`), dispatch the control's `change` event, and assert the value `listrun_start` receives is a number. Before calling the suite a gate, run one mutation on the handler (for example, drop the `Number(...)` conversion) and confirm a test fails.
**Seen in:** #132, PR #238. The verify station's mutation probe survived 25/25 (PASS+NOTES).
