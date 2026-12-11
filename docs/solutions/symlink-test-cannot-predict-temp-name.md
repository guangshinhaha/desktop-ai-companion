# A test can't plant a symlink at the temporary key file's name

**Problem:** to test that `KeyFile::add` refuses a symlink planted at its temporary path, the test would have to know that path. The name is `store.tmp<pid>-<CALLS>`, and `CALLS` is a process-wide counter shared by the other parallel keyfile tests, so the name can't be predicted.
**Cause:** the temporary name is generated inside `add()`, and the test can reach it only through `add()`.
**Fix:** move the file write into a helper that takes the path (`write_new_private(path, data)`). `add()` calls it, and the test calls it directly with a path it chose, and plants a symlink there. The test then asserts `AlreadyExists` and that the target is untouched. Check the test once by hand: swap `create_new(true)` for `create(true)` and confirm it fails. The helper test does not cover a caller that bypasses the helper; add a test through `add()` if that matters.
**Seen in:** #249, PR #289.
