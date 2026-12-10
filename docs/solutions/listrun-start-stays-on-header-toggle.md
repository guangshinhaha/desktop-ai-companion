# List run: Start stays enabled on the old preview after the header box changes

**Problem:** On the list-run screen, ticking or unticking "first row is a header" keeps the previous preview and its Start button enabled until the new read returns. The old mapping stays live in that window.
**Cause:** `shell/ui/listrun.js` clears the preview on a path, task or version edit (`field()`), but the header box's `change` handler only calls `choose()`. The preview call also takes `header`, so the handler skips the clear that the other inputs get.
**Fix:** Every input passed to `listrun_preview` (path, taskId, version, header) must clear `s.preview` and `s.mapping` on change, as `field()` does, before the new read starts. When you add an argument to that call, add its input to the clear too. The `previewSeq` guard already drops late replies, so the clear is the only fix needed.
**Seen in:** #142, PR #232. The review found it and the Done when did not name the header box, so the PR merged with the gap. Not fixed there.
