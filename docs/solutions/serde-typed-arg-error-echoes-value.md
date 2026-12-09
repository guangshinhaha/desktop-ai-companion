# A typed Tauri argument's serde error quotes the value it rejected

**Problem:** A wrong-typed value sent to a typed Tauri command argument fails before the command body runs, with a serde message that quotes the value: `invalid type: string "Ann Test", expected usize at line 1 column 15`. For list runs, that value can be a cell from the user's file.
**Cause:** serde's type error includes the rejected value, and the command's own error text never runs, so a check written in the function body cannot keep the value out of the message. The PR's `listrun_start` took `mapping: BTreeMap<String, usize>` directly.
**Fix:** For a command argument that can carry user data, take it as `serde_json::Value` and convert it with a checked function that names no value in its error (here `csv::positions`). Probe the command boundary with a wrong-typed value and confirm the error holds no data. Function-level tests never reach the deserializer, so they cannot catch this.
**Seen in:** #132, PR #238. The verify station's probe found the leak. The shipped code kept the typed argument, so a non-UI caller can still trigger it.
