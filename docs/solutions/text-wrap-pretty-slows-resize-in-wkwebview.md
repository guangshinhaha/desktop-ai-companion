# Resizing the main window lags: `text-wrap: pretty` on chat bubbles is slow per frame

**Problem:** dragging the main window's edge is laggy, then the page jumps to the new size. The lag grows with the length of the chat log.

**Cause:** `text-wrap: pretty` makes WebKit run its slower whole-paragraph line breaker. It ran for every `#log p` bubble on every resize frame, including bubbles scrolled out of view. Measured in WebKit with 200 messages: 6.31 ms per resize step with `pretty`, 0.80 ms without.

**Fix:** do not set `text-wrap: pretty` on `#log` rules. `text-wrap: balance` is also costly on long lists, so keep it to short headings. The style test (`shell/ui/test/style.test.cjs`, "chat bubbles do not use text-wrap: pretty") fails if it comes back. Measure a resize fix on the bundled app before you call the Done when met: a headless WebKit harness gave the numbers, but not the drag itself.

**Seen in:** #287, PR #299.
