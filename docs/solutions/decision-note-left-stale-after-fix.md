# A decision note still says a fixed bug is a follow-up

**Problem:** Verify failed PR #228 at head e2dee9a with "BLOCKING: docs/decisions/0006-list-run-never-twice.md:26 still says the real executor's `rejected` record carries `shown` text and names it as a follow-up." The code fix was correct; the docs line was not updated, so the verdict was FAIL and one round was lost.
**Cause:** The fix commit changed code and tests but no file under `docs/`. Decision records and `docs/td.md` state what is true when they are written, and nothing forces an edit when a later PR makes one of those claims false.
**Fix:** In the same PR that fixes something a `docs/decisions/` note or `docs/td.md` names as a gap, a follow-up or a known issue, edit or delete that line in the same commit. Before opening the PR, `grep -rn` the fixed behaviour's key terms across `docs/` and update every hit that now reads as false. A reviewer finding a stale claim counts as a failed round.
**Seen in:** #96, PR #228 (round 1 verify FAIL at e2dee9a; fixed in 2d49882).
