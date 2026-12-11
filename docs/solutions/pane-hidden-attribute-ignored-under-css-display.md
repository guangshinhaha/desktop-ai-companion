# A pane with the `hidden` attribute still shows, and the suite stays green

**Problem:** A pane marked `hidden` stays on screen. In headless Chrome the chat log (298 px tall) stayed visible under Today, and after deleting the `[hidden]` rule `shell/ui` still printed `pass 204`, `fail 0`.
**Cause:** A stylesheet `display` rule on the element (for example `#today` or `[data-pane="chat"]` in `shell/ui/main.css`) overrides the browser's default `[hidden] { display: none }`. No test reads computed style, so a test that only checks the attribute passes either way.
**Fix:** Keep an explicit `[hidden]` rule at least as specific as any `display` rule on that element (`[data-pane="chat"][hidden], #today[hidden] { display: none; }`). Test the hidden state with `getComputedStyle(el).display`, not only the attribute.
**Seen in:** #258, PR #274.
