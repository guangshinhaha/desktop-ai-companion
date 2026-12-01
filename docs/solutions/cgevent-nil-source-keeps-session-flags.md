# Typed test steps dropped at random: CGEvent flags come from the machine's keyboard state

**Problem:** A recorder test that types text passes or fails depending on which keys are held. The step is dropped, and `isTextKey` rejects the key. A run that fails only on some machines or some runs points here.
**Cause:** A `CGEvent` made with a nil source doesn't start with empty flags. In a standalone probe it started at `0x20000100`, which includes a bit from the session's current keyboard state. If Command or Control is among those bits, `isTextKey` (`Classifier.swift`) rejects the key.
**Fix:** Any test helper that builds a `CGEvent` must set `e.flags` explicitly, even to `[]`. `keyEvent` in `RecorderTests.swift` does this now. Add a test that asserts the flags are empty, so the helper can't regress. Don't rely on the default.
**Seen in:** #194, PR #202. The cause of the original failed run is not proven: the issue didn't show that a held key caused it.
