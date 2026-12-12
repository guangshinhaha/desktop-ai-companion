# A time-phrase fix in the to-do parser changes lines main already parsed

**Problem:** A new relative-time form (`in 20 minutes`, `in an hour`) passes its own tests, but lines main already handled come out wrong. Example: `remind me tomorrow 9am to check the oven in 20 minutes` became Thu 10:20 am, title `tomorrow 9am to check the oven`. Main gave Fri 9:00 am. The review found it, not the tests.
**Cause:** `relativeOf` in `shell/ui/dates.js` runs before the date match, and the guard only looks for a date (`LEADING`, `TRAILING`). A clock time, `next Friday`, `tonight` or a date in the middle of the line does not stop the relative time from winning.
**Fix:** Before you push a change to `parseTodo`, run main's and your head's `parseTodo` on the same lines, with a fixed clock and `TZ=Asia/Singapore`. Include the lines the parser already handles (dates, clock times, vague times), not only the new phrases. Every line whose result differs from main must be an intended change. Add a test for each line that changes.
**Seen in:** #288, PR #300 (review rounds 1 and 2 at 494d68d and 7aed0a0; the same check caught the regressions in later rounds).
