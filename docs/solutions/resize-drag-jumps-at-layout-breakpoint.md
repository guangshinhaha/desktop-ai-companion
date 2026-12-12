# Dragging the main window across 760 px makes the chat jump 205 px in one frame

**Problem:** while the main window is dragged narrower, the chat jumps about 205 px in one frame once the width crosses 760 px. Fixing the lag did not remove it.

**Cause:** the `@media (max-width: 760px)` rule in `shell/ui/main.css` hides `[data-panel]`. A drag steps through every width, so the thread widens in one frame when it crosses the breakpoint.

**Fix:** keep the main window's minimum width above every layout breakpoint. The main window's minimum is 780 × 480 (`shell/src-tauri/src/window.rs`), and `shell/src-tauri/tests/window.rs` checks it stays above 760. When you add or change a breakpoint in `main.css`, check the window minimum is still above it, and test the crossing in the bundled app, not only the CSS.

**Seen in:** #287, PR #299 (review round 1).
