# A "0700 folder" in a decision is wrong when the folder already exists

**Problem:** decision 0016 said the store's key folder is 0700, but a folder that already existed kept its old mode (0755 and 0777 were both left as they were).
**Cause:** `DirBuilder::new().recursive(true).mode(0o700).create(dir)` applies the mode only to directories it creates. An existing directory keeps its permissions.
**Fix:** when a doc or comment states a mode for a folder, say whether it applies to a folder the code creates or to any folder. To make an existing folder private, call `set_permissions` on it explicitly. Don't rely on `mode()` from `DirBuilder`.
**Seen in:** #249, PR #289. The reviewer found the overstated wording in decision 0016 and `keyfile.rs`. The wording in `keyfile.rs` (the `KeyFile` doc comment, "in a 0700 folder") still has no qualifier.
