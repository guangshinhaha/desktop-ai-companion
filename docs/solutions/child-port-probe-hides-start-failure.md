# Test panics "the stand-in did not start" with no reason, or the port is already in use

**Problem:** A listrun test panics with `the stand-in did not start` after about 20s and shows no stderr. Sometimes another process already holds the port.

**Cause:** The helper bound `127.0.0.1:0`, released the port, then passed the number to `node`. Another process can take the port in that gap. The child's stderr went to null and the wait loop never checked whether the child had exited, so it polled for the full 100 attempts and gave no reason.

**Fix:** Don't pick a port and release it. Start the child with `PORT=0`, have it log the port it actually bound, and read that line. Check `try_wait()` on every poll. On a failed start, panic with the exit status and the child's stderr. Use the same handoff for any test that starts a server. The harness has the same probe pattern (#121).

**Seen in:** #154, PR #203.
