# The thinking orb is black in dark mode, and its unit test still passes

**Problem:** the orb paints black dots on the dark reply card. In WKWebView, `ctx.fillStyle = "currentcolor"` on a canvas reads back `#000000` when the colour comes only from the stylesheet (`canvas[data-orb]` in `main.css`). The orb test asserted the literal string `currentcolor`, so it passed with the bug.

**Cause:** WebKit resolves `currentcolor` on a canvas from the element's inline `style` only. A colour set in a stylesheet is ignored and the fallback is black. A fake DOM in a unit test cannot show this, so only a render in the real web view shows it.

**Fix:** read the ink with `getComputedStyle(el).color` while the canvas is in the page, and read it again on each frame so a theme change mid-reply is followed. Test the computed value (for example `rgb(143, 176, 169)`), not the literal `currentcolor`. Check light and dark in WKWebView before you call a canvas colour done.

**Seen in:** #269, PR #294.
