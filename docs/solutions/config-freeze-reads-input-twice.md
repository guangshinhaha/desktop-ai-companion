# The frozen model config can still change after load when a check reads a field twice

**Problem:** `loadConfig` checks `ceiling` and `levels`, then copies them. An in-process caller can pass an object whose field is a getter or an array with a custom `Symbol.iterator`, so the value that passes the check is not the value stored. With a getter, the set gate ended up holding `"zzz"`.

**Cause:** The code reads the input more than once: `c.ceiling` is read in the check and again in the copy, and `levels` is checked by index but copied with the iterator (`[...accept]`).

**Fix:** Copy the input once, first (`Array.from`, a read into a local), then check and freeze the copy. Never validate a field and copy it from the original object. Add a test with a getter that returns a different value on the second read. Real input (`COMPANION_MODEL_CONFIG` JSON) is not reachable this way; the check is for in-process callers. See `model-adapter/src/config.ts`.

**Seen in:** #219, PR #237 (round 2 note at a871a7d; #87 was closed by that PR, so this gap is a follow-up).
