# A PR for a live-check issue closes it anyway, because the PR template starts with `Closes #`

**Problem:** After CLAUDE.md rule 10 said a PR for a live-check issue uses `Refs #N`, the build station's PR body still began `Closes #`, since `.github/pull_request_template.md` has that as its first line. Merging such a PR closes the issue before the live check has passed.
**Cause:** The rule text and the template default disagree. A worker who fills in the template unchanged gets `Closes #`. The rule only helps a worker who reads it and overrides the template.
**Fix:** When a PR-body rule changes (`Closes`, `Fixes`, `Refs`), change `.github/pull_request_template.md` in the same PR, so the default matches the rule. Until then, a PR for a `hands-on` or live-check issue must replace `Closes #` with `Refs #N` before it is opened, and a reviewer must check the body for it.
**Seen in:** #271, PR #295 (review round 1 noted the template still starts with `Closes #`, outside the issue's Done when; no follow-up issue was found). The same default closed #253 via PR #264.
