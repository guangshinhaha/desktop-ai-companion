// The main window's design tokens and the scan that keeps its look in them (#254). Static: the UI tests have no
// layout engine, so nothing here measures pixels. It reads files with node:fs and parses CSS with a small parser
// below (no dependency). Made-up data only; nothing here runs the page.
//
// Tests named `tokens:` check shell/ui/tokens.css. Tests named `scan:` check what the main window loads against it.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");

const ui = (f) => path.join(__dirname, "..", f);
const text = (f) => fs.readFileSync(ui(f), "utf8");

// ---- what is scanned, and what is not -------------------------------------------------------------------------------

const MAIN_HTML = "main.html";
const MAIN_CSS = "main.css";
const QUICK_HTML = "quick.html";
const QUICK_CSS = "quick.css";
const scriptsOf = (html) => [...html.matchAll(/<script\s+src="([^"]+)"/g)].map((m) => m[1]);
const MAIN_SCRIPTS = scriptsOf(text(MAIN_HTML));
const QUICK_SCRIPTS = scriptsOf(text(QUICK_HTML));
// The quick-capture panel (#255) takes its look from the same tokens, so it is scanned like the main window.
const SCANNED = [...new Set([MAIN_HTML, MAIN_CSS, ...MAIN_SCRIPTS, QUICK_HTML, QUICK_CSS, ...QUICK_SCRIPTS])];
// Out of scope by the issue: the windows that are risk:high surfaces keep their own look, and the officer popup shares
// style.css and a hash-pinned index.html with the officer build (decision 0018).
const EXCLUDED = [/^approval\./, /^review\./, /^listrun\./, /^progress\./, /^task\./, /^index\.html$/, /^style\.css$/, /^canvas\.js$/];

// ---- a small CSS parser ---------------------------------------------------------------------------------------------

/** Rules in order: { selector, ctx: [enclosing at-rule preludes], decls: [{ prop, value }] }. Comments are dropped. */
function parseCss(src) {
  src = src.replace(/\/\*[\s\S]*?\*\//g, "");
  let i = 0;
  function body(selector, ctx) {
    const rule = { selector, ctx, decls: [] };
    const rules = [rule];
    while (i < src.length) {
      while (i < src.length && /\s/.test(src[i])) i++;
      if (src[i] === "}") { i++; return rules; }
      let j = i;
      let depth = 0;
      while (j < src.length) {
        const c = src[j];
        if (c === "(") depth++;
        else if (c === ")") depth--;
        else if (depth === 0 && (c === ";" || c === "{" || c === "}")) break;
        j++;
      }
      const head = src.slice(i, j).trim();
      if (src[j] === "{") {
        i = j + 1;
        rules.push(...body(head, head.startsWith("@") ? [...ctx, head] : ctx));
      } else {
        const colon = head.indexOf(":");
        if (colon > 0) rule.decls.push({ prop: head.slice(0, colon).trim().toLowerCase(), value: head.slice(colon + 1).trim() });
        i = src[j] === ";" ? j + 1 : j;
      }
    }
    return rules;
  }
  return body("", []).filter((r) => r.decls.length || r.selector);
}

const selectorsOf = (rule) => rule.selector.split(",").map((s) => s.trim()).filter(Boolean);
const withoutVars = (v) => v.replace(/var\([^()]*\)/g, " ");
const words = (v) => withoutVars(v).split(/[\s,]+/).filter(Boolean).map((w) => w.toLowerCase());
const isLength = (w) => /^-?(\d+\.?\d*|\.\d+)(px|em|rem|%|deg)?$/.test(w);

// ---- the scanners: each returns the problems it finds, so a unit case can feed it bad CSS ----------------------------

const COLOUR_PROP = /^(color|background|background-color|background-image|border(-(top|right|bottom|left))?(-color)?|outline(-color)?|box-shadow|text-shadow|fill|stroke|accent-color|caret-color|text-decoration(-color)?)$/;
const COLOUR_WORDS = new Set(["none", "transparent", "currentcolor", "inherit", "initial", "unset", "solid", "dashed", "dotted", "auto", "no-repeat", "repeat", "center", "contain", "cover"]);
const RADIUS_PROP = /^border(-(top|bottom)-(left|right))?-radius$/;
const SHADOW_PROP = /^(box|text)-shadow$/;
const TIMED_PROP = /^(transition|animation)(-(duration|delay|timing-function))?$/;
const EASING = /^(ease|ease-in|ease-out|ease-in-out|linear|step-start|step-end)$|^(cubic-bezier|steps)\(/;
const ANIMATED = new Set(["transform", "opacity", "color", "background-color"]);

function scanDecl({ prop, value }) {
  const found = [];
  const ws = words(value);
  if (prop.startsWith("--")) found.push(`${prop} is defined outside tokens.css`);
  // `var(--text, #f00)` hides a raw value behind a token name; the token is always defined, so no fallback is needed.
  if (/var\(\s*--[\w-]+\s*,/.test(value)) found.push(`${prop}: ${value} (a var() fallback)`);
  if (COLOUR_PROP.test(prop)) {
    for (const w of ws) if (!(COLOUR_WORDS.has(w) || isLength(w) || /^url\(/.test(w))) found.push(`${prop}: ${value} (raw colour "${w}")`);
  }
  if (RADIUS_PROP.test(prop)) {
    for (const w of ws) if (!["0", "none", "inherit", "initial"].includes(w)) found.push(`${prop}: ${value} (raw radius)`);
  }
  if (SHADOW_PROP.test(prop)) {
    for (const w of ws) if (!["0", "none", "inherit", "initial"].includes(w)) found.push(`${prop}: ${value} (raw shadow)`);
  }
  if (prop === "font-size") {
    for (const w of ws) if (!["0", "inherit", "initial"].includes(w)) found.push(`${prop}: ${value} (raw font size)`);
  }
  if (prop === "font" && value.trim() !== "inherit") found.push(`font: ${value} (use font-family and font-size tokens)`);
  if (TIMED_PROP.test(prop)) {
    for (const w of ws) if (/^-?[\d.]+m?s$/.test(w) || EASING.test(w)) found.push(`${prop}: ${value} (raw duration or easing "${w}")`);
  }
  return found;
}

function scanTransition({ prop, value }) {
  if (prop === "transition-property") return value.split(",").map((p) => p.trim()).filter((p) => !ANIMATED.has(p)).map((p) => `transition-property: ${p}`);
  if (prop !== "transition") return [];
  if (value.trim() === "none") return [];
  const found = [];
  // Split on commas outside parentheses.
  for (const part of value.split(/,(?![^()]*\))/)) {
    const first = withoutVars(part).trim().split(/\s+/)[0] || "";
    if (!ANIMATED.has(first)) found.push(`transition: ${part.trim()} (names "${first || "nothing"}", not a property that may animate)`);
  }
  return found;
}

/** Problems in one stylesheet's rules, other than the variables it reads. */
function scanCss(rules) {
  const found = [];
  for (const r of rules) {
    for (const ctx of r.ctx) if (/prefers-(color-scheme|reduced-motion)/.test(ctx) && !found.includes(`${ctx} outside tokens.css`)) found.push(`${ctx} outside tokens.css`);
    for (const d of r.decls) for (const p of [...scanDecl(d), ...scanTransition(d)]) found.push(`${r.selector} { ${p} }`);
  }
  return found;
}

/** Every `var(--x)` a stylesheet reads that is not a semantic or component token. */
function scanVars(css, allowed, primitives) {
  const found = [];
  for (const m of css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/var\(\s*(--[\w-]+)/g)) {
    if (primitives.has(m[1])) found.push(`${m[1]} is a primitive`);
    else if (!allowed.has(m[1])) found.push(`${m[1]} is not defined`);
  }
  return found;
}

/** Problems in an HTML page or a script: anything that sets a look from outside the stylesheet. */
function scanSource(src, file) {
  const s = file.endsWith(".html")
    ? src.replace(/<!--[\s\S]*?-->/g, "")
    : src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:"'\\])\/\/.*$/gm, "$1");
  const found = [];
  const ban = (re, why) => { const m = s.match(re); if (m) found.push(`${file}: ${why} (${m[0].trim()})`); };
  ban(/<style\b/i, "a style element");
  ban(/\sstyle\s*=/i, "a style attribute");
  ban(/\.style\b/, "an element's .style");
  ban(/["']style["']/, "a style attribute set by name");
  ban(/\bstyle\s*:/, "a style key");
  ban(/cssText/, "cssText");
  ban(/\.animate\(/, "the Web Animations API");
  ban(/#[0-9a-fA-F]{3,8}\b/, "a hex colour");
  ban(/\b(rgb|rgba|hsl|hsla|hwb|oklch|oklab|color-mix)\(/i, "a colour function");
  return found;
}

// ---- tokens.css -----------------------------------------------------------------------------------------------------

const tokenRules = parseCss(text("tokens.css")).filter((r) => r.decls.length);
const names = (rule) => rule.decls.map((d) => d.prop);
const valueMap = (...rules) => Object.fromEntries(rules.flatMap((r) => r.decls.map((d) => [d.prop, d.value])));
const [PRIMITIVES, SEMANTIC, COMPONENT, DARK, REDUCED] = tokenRules;
const COLOURS = ["--bg", "--sidebar", "--raised", "--text", "--text-secondary", "--text-tertiary", "--line", "--accent", "--on-accent", "--bubble-user", "--chip", "--accent-soft", "--overdue", "--due-soon", "--done", "--shadow-card", "--focus-ring"];

test("tokens: three layers in order, then the two remaps", () => {
  assert.equal(tokenRules.length, 5);
  for (const r of [PRIMITIVES, SEMANTIC, COMPONENT]) assert.deepEqual([r.selector, r.ctx], [":root", []]);
  assert.deepEqual([DARK.selector, DARK.ctx], [":root", ["@media (prefers-color-scheme: dark)"]]);
  assert.deepEqual([REDUCED.selector, REDUCED.ctx], [":root", ["@media (prefers-reduced-motion: reduce)"]]);
  assert.deepEqual(names(COMPONENT), ["--sidebar-width", "--panel-width", "--chat-measure", "--quick-query", "--quick-row"]);
  assert.equal(valueMap(COMPONENT)["--quick-query"], "56px");
  assert.equal(valueMap(COMPONENT)["--quick-row"], "42px");
  assert.equal(valueMap(COMPONENT)["--sidebar-width"], "172px");
  assert.equal(valueMap(COMPONENT)["--panel-width"], "190px");
  assert.equal(valueMap(COMPONENT)["--chat-measure"], "68ch");
});

test("tokens: the primitives are the issue's table", () => {
  const p = valueMap(PRIMITIVES);
  assert.deepEqual([8, 12, 16, 22].map((n) => p[`--radius-${n}`]), ["8px", "12px", "16px", "22px"]);
  assert.equal(p["--radius-pill"], "999px");
  assert.deepEqual([4, 8, 12, 16, 24].map((n) => p[`--space-${n}`]), ["4px", "8px", "12px", "16px", "24px"]);
  assert.deepEqual([11, 13, 15, 17, 22].map((n) => p[`--type-${n}`]), ["11px", "13px", "15px", "17px", "22px"]);
  assert.deepEqual([400, 500, 600, 700].map((n) => p[`--weight-${n}`]), ["400", "500", "600", "700"]);
  assert.deepEqual([120, 200, 280].map((n) => p[`--ms-${n}`]), ["120ms", "200ms", "280ms"]);
  assert.equal(p["--ease-out"], "cubic-bezier(0.23, 1, 0.32, 1)");
  assert.match(p["--font-system"], /^-apple-system,.*system-ui/);
});

test("tokens: the semantic colours are the issue's table, light and dark, bar the four changed for contrast", () => {
  const light = valueMap(SEMANTIC);
  const dark = valueMap(DARK);
  const want = {
    light: { "--bg": "#f4f8f7", "--sidebar": "#e9f1ef", "--raised": "#ffffff", "--text": "#17302c", "--line": "#d6e4e1", "--accent": "#0f766e", "--on-accent": "#ffffff", "--bubble-user": "#0f766e", "--chip": "#dcece9", "--overdue": "#b42318", "--due-soon": "#9a5b00", "--done": "#1b7a46",
      // Changed from the approved mock (#58736e, #8aa29d), which miss 4.5:1; see the PR.
      "--text-secondary": "#4f6a65", "--text-tertiary": "#5a7570" },
    dark: { "--bg": "#0f1a18", "--sidebar": "#0b1412", "--raised": "#16231f", "--text": "#e6f2ef", "--text-secondary": "#8fb0a9", "--line": "#22332f", "--accent": "#2bb3a6", "--on-accent": "#04201d", "--chip": "#1d302b", "--overdue": "#ff8a80", "--due-soon": "#f0b429", "--done": "#4cc68a",
      // Changed from the mock (#5f807a, #1d8f85); see the PR.
      "--text-tertiary": "#7a9b94", "--bubble-user": "#1f978c" },
  };
  assert.deepEqual(Object.fromEntries(Object.keys(want.light).map((k) => [k, light[k]])), want.light);
  assert.deepEqual(Object.fromEntries(Object.keys(want.dark).map((k) => [k, dark[k]])), want.dark);
  assert.match(light["--accent-soft"], /^color-mix\(in srgb, var\(--accent\) 10%, transparent\)$/);
  assert.match(dark["--accent-soft"], /^color-mix\(in srgb, var\(--accent\) 15%, transparent\)$/);
  assert.match(light["--focus-ring"], /^0 0 0 3px color-mix\(in srgb, var\(--accent\) 25%, transparent\)$/);
  assert.match(dark["--focus-ring"], /^0 0 0 3px color-mix\(in srgb, var\(--accent\) 40%, transparent\)$/);
  assert.match(light["--shadow-card"], /^0 0 0 1px .*, 0 1px 2px .*, 0 4px 12px/, "a hairline plus a soft drop");
  assert.equal(dark["--shadow-card"].split(",").length, 1, "dark: a hairline only, no drop");
});

test("tokens: dark remaps semantic names only, and every colour of them", () => {
  const semantic = new Set(names(SEMANTIC));
  for (const n of names(DARK)) assert.ok(semantic.has(n), `${n} is remapped in dark but is not semantic`);
  for (const n of COLOURS) {
    assert.ok(semantic.has(n), `${n} is missing from the semantic layer`);
    assert.ok(names(DARK).includes(n), `${n} has no dark value`);
  }
  assert.deepEqual(names(REDUCED), ["--press-scale", "--rise", "--drop"]);
  for (const n of names(REDUCED)) assert.ok(semantic.has(n));
  assert.match(valueMap(SEMANTIC)["color-scheme"], /^light dark$/);
});

test("tokens: the semantic layer reads the primitives it names, and the numbers the issue gives", () => {
  const s = valueMap(SEMANTIC);
  const prim = new Set(names(PRIMITIVES));
  for (const [k, v] of Object.entries(s)) for (const m of v.matchAll(/var\((--[\w-]+)/g)) {
    assert.ok(prim.has(m[1]) || k in s && m[1] in s, `${k} reads ${m[1]}, which is not defined before it`);
  }
  assert.equal(s["--hit"], "40px");
  assert.equal(s["--press-scale"], "0.96");
  assert.equal(s["--rise"], "6px");
  assert.equal(s["--drop"], "-8px");
  assert.equal(s["--hold-time"], "1500ms");
  assert.equal(s["--chip-delay"], "100ms");
  assert.equal(s["--ease"], "var(--ease-out)");
  // Concentric corners: card 16, a chip inside it with a 6 px gap, the composer's controls 12.
  assert.equal(s["--radius-card"], "var(--radius-16)");
  assert.equal(s["--radius-chip"], "calc(var(--radius-16) - 6px)");
  assert.equal(s["--radius-control"], "var(--radius-12)");
  assert.equal(s["--radius-round"], "var(--radius-pill)");
});

test("tokens: Memo's three colours equal the ones in the SVG", () => {
  const svg = text("character/memo-idle.svg");
  const p = valueMap(PRIMITIVES);
  for (const k of ["--sticky", "--sticky-fold", "--sticky-ink"]) assert.ok(svg.includes(`fill="${p[k]}"`), `${k} ${p[k]} is not in memo-idle.svg`);
});

// ---- contrast ---------------------------------------------------------------------------------------------------------

const hex = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
function colourOf(token, vals) {
  const v = vals[token];
  const mix = /^color-mix\(in srgb, var\((--[\w-]+)\) (\d+)%, transparent\)$/.exec(v);
  if (mix) return { rgb: hex(vals[mix[1]]), alpha: Number(mix[2]) / 100 };
  assert.match(v, /^#[0-9a-f]{6}$/, `${token} is not a plain colour: ${v}`);
  return { rgb: hex(v), alpha: 1 };
}
const over = (top, bottom) => top.rgb.map((c, i) => c * top.alpha + bottom[i] * (1 - top.alpha));
const lum = ([r, g, b]) => 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
const lin = (c) => ((c /= 255) <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
const ratio = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };

/** [text token, surface token, optional token laid over the surface]. */
const PAIRS = [
  ...["--text", "--text-secondary"].flatMap((t) => ["--bg", "--sidebar", "--raised", "--chip"].map((s) => [t, s])),
  ...["--bg", "--raised"].map((s) => ["--text-tertiary", s]),
  ["--on-accent", "--accent"], ["--on-accent", "--bubble-user"],
  ...["--bg", "--raised"].map((s) => ["--accent", s]),
  ...["--overdue", "--due-soon", "--done"].flatMap((t) => ["--bg", "--raised", "--sidebar"].map((s) => [t, s])),
  // The focused row, and the notice, which lay the soft accent over a surface.
  ...["--text", "--text-secondary", "--overdue", "--due-soon", "--done", "--accent"].map((t) => [t, "--raised", "--accent-soft"]),
  ["--text", "--bg", "--accent-soft"],
];

for (const mode of ["light", "dark"]) {
  test(`tokens: every text pair is at least 4.5:1 in ${mode}`, () => {
    const vals = { ...valueMap(PRIMITIVES, SEMANTIC, COMPONENT), ...(mode === "dark" ? valueMap(DARK) : {}) };
    const low = [];
    for (const [fg, bg, overlay] of PAIRS) {
      const surface = overlay ? over(colourOf(overlay, vals), colourOf(bg, vals).rgb) : colourOf(bg, vals).rgb;
      const r = ratio(colourOf(fg, vals).rgb, surface);
      if (r < 4.5) low.push(`${fg} on ${bg}${overlay ? ` with ${overlay}` : ""}: ${r.toFixed(2)}`);
    }
    assert.deepEqual(low, []);
  });
}

// ---- the scan: unit cases first, so a scanner that finds nothing cannot pass -----------------------------------------

const bad = (css) => scanCss(parseCss(css));

test("scan: the scanner finds each kind of raw value", () => {
  assert.equal(bad("a { color: #123456 }").length, 1);
  assert.equal(bad("a { color: rgb(1 2 3) }").length > 0, true);
  assert.equal(bad("a { color: red }").length, 1);
  assert.equal(bad("a { background: Canvas }").length, 1);
  assert.equal(bad("a { border: 1px solid GrayText }").length, 1);
  assert.equal(bad("a { color: color-mix(in srgb, red 10%, transparent) }").length > 0, true);
  assert.equal(bad("a { border-radius: 8px }").length, 1);
  assert.equal(bad("a { border-radius: var(--radius-card) }").length, 0);
  assert.equal(bad("a { box-shadow: 0 1px 2px black }").length > 0, true);
  assert.equal(bad("a { font-size: 13px }").length, 1);
  assert.equal(bad("a { font: 13px sans-serif }").length, 1);
  assert.equal(bad("a { transition: transform 120ms var(--ease) }").length, 1);
  assert.equal(bad("a { transition: transform var(--press-time) ease-out }").length, 1);
  assert.equal(bad("a { transition: all var(--press-time) var(--ease) }").length, 1);
  assert.equal(bad("a { transition: var(--press-time) }").length, 1);
  assert.equal(bad("a { transition: box-shadow var(--press-time) var(--ease) }").length, 1);
  assert.equal(bad("a { animation: enter 280ms var(--ease) }").length, 1);
  assert.equal(bad("a { --mine: 1px }").length, 1);
  assert.equal(bad("a { color: var(--text, #f00) }").length, 1, "a var() fallback hides a raw colour");
  assert.equal(bad("a { border-radius: var(--radius-card, 9px) }").length, 1);
  assert.equal(bad("@media (prefers-color-scheme: dark) { a { color: var(--text) } }").length, 1);
  assert.equal(bad("@media (prefers-reduced-motion: reduce) { a { color: var(--text) } }").length, 1);
  assert.deepEqual(bad("a { color: var(--text); background: transparent; border: 0; outline: none; box-shadow: var(--shadow-card), var(--focus-ring); border-radius: var(--radius-card); font-size: var(--size-body); font: inherit; transition: transform var(--press-time) var(--ease), color var(--press-time) var(--ease); animation: enter var(--ui-time) var(--ease) both; background-image: url(\"character/x.svg\") }"), []);
  assert.deepEqual(bad("/* #123456 and 120ms in a comment */ a { color: var(--text) }"), []);
  assert.equal(bad("@keyframes k { from { opacity: 0 } to { color: #fff } }").length, 1, "keyframes are scanned too");
});

test("scan: variables must be semantic or component tokens", () => {
  const allowed = new Set([...names(SEMANTIC), ...names(COMPONENT)]);
  const prim = new Set(names(PRIMITIVES));
  assert.deepEqual(scanVars("a { color: var(--text); width: var(--sidebar-width) }", allowed, prim), []);
  assert.deepEqual(scanVars("a { border-radius: var(--radius-16) }", allowed, prim), ["--radius-16 is a primitive"]);
  assert.deepEqual(scanVars("a { color: var(--mine) }", allowed, prim), ["--mine is not defined"]);
  assert.deepEqual(scanVars("/* var(--mine) */ a { color: var(--text) }", allowed, prim), []);
});

test("scan: html and scripts set no look of their own", () => {
  assert.equal(scanSource('<p style="color:red">', "x.html").length, 1);
  assert.equal(scanSource("<style>a{}</style>", "x.html").length, 1);
  assert.equal(scanSource("el.style.color = x", "x.js").length, 1);
  assert.equal(scanSource("el.style.cssText = x", "x.js").length > 0, true);
  assert.equal(scanSource("el.animate([], 100)", "x.js").length, 1);
  assert.equal(scanSource('el("div", "", { class: "card", style: "color: red" })', "x.js").length > 0, true, "a style key");
  assert.equal(scanSource('node.setAttribute("style", "font-size: 9px")', "x.js").length > 0, true, "setAttribute by name");
  assert.equal(scanSource('el.setAttribute("x", "#123456")', "x.js").length, 1);
  assert.equal(scanSource('x = "rgb(1, 2, 3)"', "x.js").length, 1);
  assert.deepEqual(scanSource("// fixes #163 and #1a2b3c\n/* #fff */ const id = '#today';\n", "x.js"), [], "comments are stripped, and #today is not a colour");
  assert.deepEqual(scanSource("<!-- #fff --><p>hi</p>", "x.html"), []);
});

// ---- the scan, on the real files -----------------------------------------------------------------------------------------

test("scan: every stylesheet, page and script in shell/ui is scanned or excluded by name", () => {
  const files = fs.readdirSync(ui(".")).filter((f) => /\.(css|html|js)$/.test(f));
  const loose = files.filter((f) => f !== "tokens.css" && !SCANNED.includes(f) && !EXCLUDED.some((re) => re.test(f)));
  assert.deepEqual(loose, [], "a file the scan neither covers nor excludes: add it to SCANNED or EXCLUDED on purpose");
  assert.ok(SCANNED.every((f) => fs.existsSync(ui(f))));
  assert.ok(!SCANNED.some((f) => EXCLUDED.some((re) => re.test(f))), "a file cannot be both");
  assert.deepEqual(MAIN_SCRIPTS, ["dates.js", "router.js", "dashboard.js", "today.js", "main.js", "orb.js", "panel.js", "chat.js"]);
});

test("scan: quick.html links tokens.css before quick.css, and not style.css or main.css", () => {
  const links = [...text(QUICK_HTML).matchAll(/<link rel="stylesheet" href="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(links, ["tokens.css", "quick.css"]);
  assert.deepEqual(QUICK_SCRIPTS, ["dates.js", "panel.js", "quick.js"]);
});

test("scan: main.html links tokens.css before main.css, and not style.css", () => {
  const links = [...text(MAIN_HTML).matchAll(/<link rel="stylesheet" href="([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(links, ["tokens.css", "main.css"]);
  for (const f of fs.readdirSync(ui(".")).filter((f) => EXCLUDED.some((re) => re.test(f)) && f.endsWith(".html"))) {
    assert.ok(!text(f).includes("tokens.css"), `${f} is out of scope and does not load the tokens`);
  }
});

for (const sheet of [MAIN_CSS, QUICK_CSS]) {
  test(`scan: ${sheet} uses tokens for every colour, radius, shadow, font size and duration`, () => {
    assert.deepEqual(scanCss(parseCss(text(sheet))), []);
  });

  test(`scan: ${sheet} reads only semantic and component variables`, () => {
    const allowed = new Set([...names(SEMANTIC), ...names(COMPONENT)]);
    assert.deepEqual(scanVars(text(sheet), allowed, new Set(names(PRIMITIVES))), []);
  });

  test(`scan: no dark or reduced-motion rule outside tokens.css (${sheet})`, () => {
    assert.doesNotMatch(text(sheet).replace(/\/\*[\s\S]*?\*\//g, ""), /prefers-(color-scheme|reduced-motion)/);
  });
}

for (const f of SCANNED.filter((f) => !f.endsWith(".css"))) {
  test(`scan: ${f} sets no colour, style or animation of its own`, () => {
    assert.deepEqual(scanSource(text(f), f), []);
  });
}

test("scan: transition names a property, never all", () => {
  const found = parseCss(text(MAIN_CSS)).flatMap((r) => r.decls.filter((d) => d.prop.startsWith("transition")).map((d) => ({ r, d })));
  assert.ok(found.length > 0, "main.css has transitions to check");
  for (const { r, d } of found) {
    assert.doesNotMatch(d.value, /\ball\b/, `${r.selector}: ${d.prop}: ${d.value}`);
    assert.deepEqual(scanTransition(d), [], `${r.selector}: ${d.prop}: ${d.value}`);
  }
  assert.doesNotMatch(text(MAIN_CSS), /transition:\s*all/);
});

// ---- the hit area ----------------------------------------------------------------------------------------------------------

const INTERACTIVE = ["button", "select", "input", "textarea", "label[for]"];

test("scan: hit area: one base rule gives every interactive element 40 px each way", () => {
  const hit = Number.parseInt(valueMap(SEMANTIC)["--hit"], 10);
  assert.ok(hit >= 40, `--hit is ${hit}`);
  const rules = parseCss(text(MAIN_CSS));
  const base = rules.find((r) => INTERACTIVE.every((t) => selectorsOf(r).includes(t)) && r.decls.some((d) => d.prop === "min-height"));
  assert.ok(base, "a rule naming every interactive tag sets min-height");
  const get = (p) => base.decls.find((d) => d.prop === p);
  assert.equal(get("min-height").value, "var(--hit)");
  assert.equal(get("min-width").value, "var(--hit)");
  // Every interactive tag the page and its scripts can put on screen is in the list.
  const used = new Set();
  for (const m of text(MAIN_HTML).matchAll(/<(button|select|input|textarea|a|label)\b/g)) used.add(m[1]);
  for (const f of MAIN_SCRIPTS) for (const m of text(f).matchAll(/(?:\bel|createElement)\(\s*"(button|select|input|textarea|a|label)"/g)) used.add(m[1]);
  assert.ok(used.size >= 3, "the scan sees the page's controls");
  for (const tag of used) assert.ok(tag === "label" ? true : INTERACTIVE.includes(tag), `<${tag}> is interactive and not in the hit-area rule`);
});

/** Selectors that size an interactive element to under 40 px. Returns the problems, so a unit case can feed it bad CSS. */
function scanHit(rules) {
  const small = [];
  for (const r of rules) {
    if (r.ctx.some((c) => c.startsWith("@keyframes"))) continue;
    for (const sel of selectorsOf(r)) {
      if (!/\b(button|select|input|textarea)\b|label\[for\]|\[data-send\]/.test(sel) || /::(before|after)/.test(sel)) continue;
      for (const d of r.decls) {
        if (!/^(min-|max-)?(width|height)$/.test(d.prop)) continue;
        const px = /^(\d+(?:\.\d+)?)px$/.exec(d.value.trim());
        if (px && Number(px[1]) < 40) small.push(`${sel} { ${d.prop}: ${d.value} }`);
      }
    }
  }
  return small;
}

test("scan: hit area: nothing shrinks an interactive element below 40 px", () => {
  assert.deepEqual(scanHit(parseCss(text(MAIN_CSS))), []);
  assert.deepEqual(scanHit(parseCss(text(QUICK_CSS))), []);
  // The scanner itself, run on bad CSS.
  assert.deepEqual(scanHit(parseCss("nav button { min-height: 26px }")), ["nav button { min-height: 26px }"]);
  assert.deepEqual(scanHit(parseCss("select { max-width: 170px } input::before { width: 8px }")), []);
});

test("scan: selects are drawn by us, because a native menulist ignores min-height in WebKit", () => {
  const select = parseCss(text(MAIN_CSS)).find((r) => r.selector === "select");
  assert.ok(select, "a bare select rule");
  const get = (p) => select.decls.find((d) => d.prop === p)?.value;
  assert.equal(get("appearance"), "none");
  assert.equal(get("-webkit-appearance"), "none");
  assert.equal(get("background-image"), "var(--select-arrow)");
  assert.match(valueMap(SEMANTIC)["--select-arrow"], /^linear-gradient\(45deg, .*var\(--text-secondary\).*linear-gradient\(135deg, /);
});

test("scan: a ring is not lost to a later box-shadow rule", () => {
  const rules = parseCss(text(MAIN_CSS));
  const has = (sel) => rules.some((r) => r.selector === sel && r.decls.some((d) => d.prop === "box-shadow" && /var\(--focus-ring\)/.test(d.value)));
  assert.ok(has('nav button[aria-pressed="true"]:focus-visible'), "the selected sidebar item shows focus");
  assert.ok(has(".card input:focus-visible"), "the to-do card's title field shows focus");
  // Every rule that sets a box-shadow on a control must have a :focus-visible twin of at least its specificity.
  assert.ok(rules.some((r) => r.selector === "button:focus-visible"));
});

test("scan: scroll boxes keep room at the sides for card edges, shadows and the focus ring", () => {
  const rules = parseCss(text(MAIN_CSS));
  for (const sel of ["#today", "#log"]) {
    const r = rules.find((x) => x.selector === sel);
    assert.ok(r, sel);
    const get = (p) => r.decls.find((d) => d.prop === p)?.value;
    assert.equal(get("margin"), "0 calc(-1 * var(--gap-m))", `${sel} pulls its edges back out`);
    assert.match(get("padding"), /^var\(--gap-l\) var\(--gap-m\)/, `${sel} pads the sides by --gap-m`);
  }
});

test("scan: hit area: the Settings switch is a 40 px box with its track and thumb drawn inside", () => {
  const css = parseCss(text(MAIN_CSS));
  const box = css.find((r) => selectorsOf(r).some((s) => /input\[type="checkbox"\]$/.test(s)) && r.decls.some((d) => d.prop === "appearance"));
  assert.ok(box, "an appearance: none rule for the checkbox");
  assert.ok(css.some((r) => selectorsOf(r).some((s) => /input\[type="checkbox"\]::before$/.test(s))));
  assert.ok(css.some((r) => selectorsOf(r).some((s) => /input\[type="checkbox"\]::after$/.test(s))));
});

// ---- rules the other windows' tests pin in style.css, kept here for the main window --------------------------------------

test("scan: a long title wraps and the focused row is marked, as in the popup", () => {
  const css = text(MAIN_CSS);
  assert.match(css, /#today p \{[^}]*overflow-wrap: anywhere/);
  assert.match(css, /#today li\[data-focus="true"\]/);
});

test("scan: the details the issue names are there", () => {
  const css = text(MAIN_CSS);
  assert.match(css, /-webkit-font-smoothing:\s*antialiased/);
  assert.match(css, /text-wrap:\s*balance/);
  assert.match(css, /font-variant-numeric:\s*tabular-nums/);
  assert.match(css, /button:active \{[^}]*scale\(var\(--press-scale\)\)/);
  assert.match(css, /letter-spacing:\s*-0\.025em/);
});

test("resize: chat bubbles do not use text-wrap: pretty, which re-breaks every message on every resize frame (#287)", () => {
  const css = text(MAIN_CSS);
  assert.ok(/#log p \{[^}]*\}/.test(css), "the #log p rule is there");
  for (const rule of css.matchAll(/([^{}]*)\{([^}]*)\}/g)) {
    if (/#log\b/.test(rule[1])) assert.doesNotMatch(rule[2], /text-wrap(-style)?\s*:\s*pretty/, rule[1].trim());
  }
});

test("scan: CSP and dependencies are not part of this change's files", () => {
  const conf = JSON.parse(fs.readFileSync(path.join(__dirname, "..", "..", "src-tauri", "tauri.conf.json"), "utf8"));
  assert.equal(conf.app.security.csp, "default-src 'self'; connect-src 'none'; style-src 'self' 'unsafe-inline'");
  assert.deepEqual(JSON.parse(text("package.json")), { name: "@companion/shell-ui", version: "0.0.0", private: true, scripts: { test: "node --test" } });
});

// ---- the quick panel (#255) ------------------------------------------------------------------------------------------------

test("scan: the panel's base rule gives every interactive element 40 px each way", () => {
  const rules = parseCss(text(QUICK_CSS));
  const base = rules.find((r) => INTERACTIVE.every((t) => selectorsOf(r).includes(t)) && r.decls.some((d) => d.prop === "min-height"));
  assert.ok(base, "a rule naming every interactive tag sets min-height");
  assert.equal(base.decls.find((d) => d.prop === "min-height").value, "var(--hit)");
  assert.equal(base.decls.find((d) => d.prop === "min-width").value, "var(--hit)");
});

test("scan: the panel is still: no transition, animation or keyframes", () => {
  const css = text(QUICK_CSS).replace(/\/\*[\s\S]*?\*\//g, "");
  assert.doesNotMatch(css, /\b(transition|animation)\b|@keyframes/);
});

test("scan: the panel is glass from tokens, a 56 px query row and 42 px rows", () => {
  const rules = parseCss(text(QUICK_CSS));
  // The last rule wins, as in the cascade.
  const value = (sel, prop) => rules.filter((r) => selectorsOf(r).includes(sel) && r.decls.some((d) => d.prop === prop)).at(-1)?.decls.find((d) => d.prop === prop).value;
  assert.equal(value(".panel", "background"), "var(--glass)");
  assert.equal(value(".panel", "backdrop-filter"), "var(--glass-filter)");
  assert.equal(value(".panel", "box-shadow"), "var(--shadow-panel)");
  assert.equal(value(".panel", "border-radius"), "var(--radius-window)");
  assert.equal(value(".query", "height"), "var(--quick-query)");
  assert.equal(value(".rows button", "min-height"), "var(--quick-row)");
  assert.equal(value("input", "font-size"), "var(--size-query)");
  assert.equal(value("body", "background"), "transparent", "the web view is transparent, so the panel's own glass shows");
});

test("tokens: the glass is the page colour at 84%, blur 30 px, saturate 180%, with a deep soft shadow", () => {
  const s = valueMap(SEMANTIC);
  assert.equal(valueMap(PRIMITIVES)["--type-16"], "16px");
  assert.equal(s["--size-query"], "var(--type-16)");
  assert.equal(s["--glass"], "color-mix(in srgb, var(--bg) 84%, transparent)");
  assert.equal(s["--glass-filter"], "blur(30px) saturate(180%)");
  assert.match(s["--shadow-panel"], /^0 0 0 1px .*, 0 24px 60px /, "a hairline plus a deep soft shadow");
  assert.ok(names(DARK).includes("--shadow-panel"), "and a dark one");
});

// The glass lets the app behind it show through, so text on it is checked over white and over black. Where the
// secondary text misses, the panel reads --text and says what it means with words and size, so quick.css names
// neither --text-secondary nor --text-tertiary.
for (const mode of ["light", "dark"]) {
  test(`tokens: --text on the glass is at least 4.5:1 over white and over black in ${mode}`, () => {
    const vals = { ...valueMap(PRIMITIVES, SEMANTIC, COMPONENT), ...(mode === "dark" ? valueMap(DARK) : {}) };
    const low = [];
    for (const [name, under] of [["white", [255, 255, 255]], ["black", [0, 0, 0]]]) {
      const glass = over(colourOf("--glass", vals), under);
      const tinted = over(colourOf("--accent-soft", vals), glass);
      for (const [label, surface] of [["glass", glass], ["the selected row", tinted]]) {
        const r = ratio(colourOf("--text", vals).rgb, surface);
        if (r < 4.5) low.push(`--text on ${label} over ${name}: ${r.toFixed(2)}`);
      }
    }
    assert.deepEqual(low, []);
  });
}

test("scan: quick.css leaves out the two secondary text colours, which miss 4.5:1 on light glass over black", () => {
  const vals = valueMap(PRIMITIVES, SEMANTIC, COMPONENT);
  const glass = over(colourOf("--glass", vals), [0, 0, 0]);
  assert.ok(ratio(colourOf("--text-secondary", vals).rgb, glass) < 4.5, "the reason: it misses in light mode over black");
  assert.doesNotMatch(text(QUICK_CSS), /--text-(secondary|tertiary)/);
});

test("scan: the panel's page is plain: no timers, no web storage, no Tauri event listener, text nodes only", () => {
  const src = text("quick.js").replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:"'\\])\/\/.*$/gm, "$1");
  for (const banned of [/\bset(Timeout|Interval)\b/, /\brequestAnimationFrame\b/, /\b(localStorage|sessionStorage|indexedDB)\b/, /\.listen\(/, /\binnerHTML\b|\binsertAdjacentHTML\b/, /\bfetch\(|XMLHttpRequest|WebSocket/]) {
    assert.doesNotMatch(src, banned);
  }
  assert.doesNotMatch(text(QUICK_HTML), /<script>[\s\S]*?<\/script>|\son\w+=/i, "no inline script or handler");
});
