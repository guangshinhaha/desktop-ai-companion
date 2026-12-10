# An issue has the `ready` label but its body says "Not ready"

**Problem:** The issue carries `ready` and `risk:high`, but its body still ends "Not ready: needs Shin's permission." Intake and build both read the same issue and had to choose which to believe.
**Cause:** The body line was not removed when the label was added, so the two disagree. Nothing in the factory checks for this.
**Fix:** `ready` is Shin's permission to build (CLAUDE.md, rule 1). When a station finds a "Not ready" line on a `ready` issue, it proceeds on the label and says the conflict in its comment, as intake and build did. Whoever adds `ready` should delete the stale "Not ready" line from the body in the same step.
**Seen in:** #89, PR #225 (intake and build both flagged it; the label was taken as the permission).
