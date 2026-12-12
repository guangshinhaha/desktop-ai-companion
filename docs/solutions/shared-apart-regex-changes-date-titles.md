# Tightening a regex used by two paths changes to-do titles on the other path

**Problem:** After a fix for a relative time, `remind me tomorrow morning, a call with Ben` saved the title `morning, a call with Ben`. Main saved `a call with Ben`. The time was still asked for, so no wrong time was saved, but the title was wrong.
**Cause:** `APART` in `shell/ui/dates.js` decides what follows a time word on two paths: the leading relative time and the date path's vague time (`morning`, `at 3`). Changing it for one path changed the other.
**Fix:** Don't edit a pattern that more than one path uses. Give the path you are changing its own pattern (as `APART_REL` does for a leading relative time). Then check that `APART` still matches main's line by line (a `grep` of both files is enough), and add a test with a vague date-path line like `remind me tomorrow morning, 2 copies to print`.
**Seen in:** #288, PR #300 (review round 2 at 0cdf868, fixed at 41b7105).
