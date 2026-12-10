# A chat turn hangs forever after a child process stops reading its stdin

**Problem:** The prototype's chat turn never returns once the background service stops reading stdin (e.g. SIGSTOP, or a child that is alive but stuck). A request bigger than the pipe buffer (about 64 KB) blocks in `write_all`, the service mutex stays held, and every later `chat_send` waits too until the app restarts. Read timeouts did not cover it.

**Cause:** `chunk_timeout` only bounded reads (`read_reply`). The request was written with a plain `write_all` while the service lock was held, so a full pipe had no deadline.

**Fix:** Any write to a child's stdin under a lock must have a deadline. Write from a helper thread and wait with `recv_timeout(chunk_timeout)`. On timeout, kill the child and return `Unreachable` with no retry. Keep a test next to `a_service_that_goes_quiet_is_ended_in_time` that stops the child and checks the next turn gets the lock back. See `write_line` in `shell/src-tauri/src/service.rs`.

**Seen in:** #219, PR #237 (round 1 blocking finding, fixed in round 2 at a871a7d).
