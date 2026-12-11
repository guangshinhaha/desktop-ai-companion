// Tests for the thinking orb (#269), against a fake window, document and canvas (no web view, no layout).
// The geometry is checked against numbers taken from the upstream engine at the pinned commit. Synthetic data only.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const { createOrb, frame, STATE_TO_MODE } = require("../orb.js");

const read = (f) => fs.readFileSync(path.join(__dirname, "..", "..", "..", f), "utf8");

class Canvas {
  constructor() { this.attrs = {}; this.draws = 0; this.clears = 0; this.width = 0; this.height = 0; this.alphas = new Set(); this.fills = new Set(); }
  setAttribute(k, v) { this.attrs[k] = v; }
  getContext() {
    const c = this;
    return {
      setTransform() {}, beginPath() {}, moveTo() {}, lineTo() {}, stroke() {},
      clearRect() { c.clears++; },
      arc() { c.draws++; },
      fill() { c.alphas.add(this.globalAlpha); c.fills.add(this.fillStyle); },
    };
  }
}

/** A window and a document that count every animation frame, timer and listener the orb asks for. */
function world({ reduced = false, hidden = false } = {}) {
  const w = { frames: new Map(), nextId: 1, requested: 0, cancelled: 0, timers: 0, clock: 1000, media: [], color: "rgb(143, 176, 169)" };
  const listeners = new Set();
  const doc = {
    visibilityState: hidden ? "hidden" : "visible",
    createElement: (t) => { assert.equal(t, "canvas"); return new Canvas(); },
    addEventListener: (type, f) => { assert.equal(type, "visibilitychange"); listeners.add(f); },
    removeEventListener: (type, f) => { listeners.delete(f); },
  };
  const win = {
    devicePixelRatio: 3,
    performance: { now: () => w.clock },
    matchMedia: (q) => { w.media.push(q); return { matches: reduced && /reduced-motion/.test(q) }; },
    requestAnimationFrame: (f) => { const id = w.nextId++; w.frames.set(id, f); w.requested++; return id; },
    cancelAnimationFrame: (id) => { if (w.frames.delete(id)) w.cancelled++; },
    getComputedStyle: () => ({ color: w.color }),
    setTimeout: () => { w.timers++; },
    setInterval: () => { w.timers++; },
  };
  const step = () => { const [id, f] = [...w.frames][0]; w.frames.delete(id); w.clock += 16; f(); };
  const setVisible = (v) => { doc.visibilityState = v ? "visible" : "hidden"; for (const f of [...listeners]) f(); };
  return { w, doc, win, listeners, step, setVisible };
}

test("the file carries the MIT notice and the pinned upstream commit, and THIRD_PARTY.md names the source and licence", () => {
  const src = fs.readFileSync(path.join(__dirname, "..", "orb.js"), "utf8");
  assert.match(src, /MIT License/);
  assert.match(src, /Copyright \(c\) 2026 Jakub Antalik/);
  assert.match(src, /Permission is hereby granted, free of charge/);
  assert.match(src, /de85557ca220332586d070d8788c0e1d6e877a0d/);
  const third = read("THIRD_PARTY.md");
  assert.match(third, /github\.com\/Jakubantalik\/thinking-orbs/);
  assert.match(third, /de85557ca220332586d070d8788c0e1d6e877a0d/);
  assert.match(third, /MIT/);
  assert.match(third, /shell\/ui\/orb\.js/);
});

test("the ported geometry equals the upstream engine's at t = 0.6, for every mapped state at both sizes", () => {
  // [dots, lines, a checksum of every dot and line]: computed by running upstream src/engine at the pinned commit.
  const golden = {
    "working-64": [516, 0, 52288.211257], "working-20": [39, 0, 1407.294214],
    "searching-64": [204, 0, 20718.263334], "searching-20": [54, 0, 1892.365637],
    "connecting-64": [48, 81, 10847.489229], "connecting-20": [9, 0, 359.849314],
    "composing-64": [566, 0, 57989.860589], "composing-20": [208, 0, 7479.401032],
    "breathing-64": [484, 0, 49751.410681], "breathing-20": [120, 0, 4380.870323],
  };
  assert.deepEqual(Object.keys(STATE_TO_MODE).sort(), ["breathing", "composing", "connecting", "searching", "working"]);
  for (const [key, want] of Object.entries(golden)) {
    const [state, size] = key.split("-");
    const f = frame(state, Number(size), 0.6);
    const sum = f.dots.reduce((s, d) => s + d.x * 1.3 + d.y * 1.7 + d.r * 2.9 + d.white * 3.1 + (d.a ?? 1) * 5.3, 0)
      + f.lines.reduce((s, l) => s + l.x1 + l.y2 * 1.1 + l.w + l.white + (l.a ?? 1), 0);
    assert.deepEqual([f.dots.length, f.lines.length, Number(sum.toFixed(6))], want, key);
  }
});

test("an orb that was never started draws nothing and holds no animation frame or timer", () => {
  const { w, doc, win, listeners } = world();
  const orb = createOrb(doc, win, { state: "working", size: 64 });
  assert.equal(orb.running(), false);
  assert.deepEqual([w.requested, w.frames.size, w.timers, listeners.size, orb.el.draws], [0, 0, 0, 0, 0]);
});

test("the canvas is a labelled image, sized to the screen up to 2x", () => {
  const { doc, win } = world();
  const orb = createOrb(doc, win, { state: "working", size: 64 });
  assert.equal(orb.el.attrs.role, "img");
  assert.equal(orb.el.attrs["aria-label"], "Working…");
  assert.equal(orb.el.attrs["data-orb"], "64");
  assert.deepEqual([orb.el.width, orb.el.height], [128, 128], "device pixel ratio 3 is capped at 2");
  assert.equal(createOrb(doc, win, { state: "breathing", size: 20, label: "Thinking" }).el.attrs["aria-label"], "Thinking");
  assert.throws(() => createOrb(doc, win, { state: "solving", size: 64 }), RangeError);
  assert.throws(() => createOrb(doc, win, { state: "working", size: 32 }), RangeError);
});

test("started, it runs one animation-frame loop; stopped, nothing is left", () => {
  const { w, doc, win, listeners, step } = world();
  const orb = createOrb(doc, win, { state: "searching", size: 20 });
  orb.start();
  orb.start();
  assert.equal(orb.running(), true);
  assert.equal(w.frames.size, 1, "starting twice still holds one callback");
  step(); step();
  assert.equal(w.frames.size, 1, "each frame asks for the next");
  assert.ok(orb.el.draws > 0);
  orb.stop();
  assert.equal(orb.running(), false);
  assert.deepEqual([w.frames.size, listeners.size, w.timers], [0, 0, 0]);
  const drawn = orb.el.draws;
  orb.stop();
  assert.equal(orb.el.draws, drawn, "stopping again does nothing");
});

test("ink is the canvas's computed colour, read again each frame, and a dot's grey value is its opacity", () => {
  const { w, doc, win, step } = world();
  const orb = createOrb(doc, win, { state: "working", size: 64 });
  orb.start();
  assert.deepEqual([...orb.el.fills], ["rgb(143, 176, 169)"], "not the literal currentcolor, which WebKit resolves to black");
  w.color = "rgb(79, 106, 101)"; // the theme changed while the reply was pending
  step();
  assert.ok(orb.el.fills.has("rgb(79, 106, 101)"), "the next frame follows the new colour");
  assert.ok([...orb.el.alphas].every((a) => a >= 0 && a <= 1));
  const src = fs.readFileSync(path.join(__dirname, "..", "orb.js"), "utf8").replace(/^\s*\/\/.*$/gm, "");
  assert.doesNotMatch(src, /rgba?\(|#[0-9a-fA-F]{3,8}\b/, "no colour is written in the file");
  orb.stop();
});

test("reduced motion: one still frame, no animation frame, no listener", () => {
  const { w, doc, win, listeners } = world({ reduced: true });
  const orb = createOrb(doc, win, { state: "working", size: 64 });
  orb.start();
  assert.ok(w.media.some((q) => /prefers-reduced-motion: reduce/.test(q)));
  assert.deepEqual([w.requested, w.frames.size, listeners.size, w.timers], [0, 0, 0, 0]);
  assert.equal(orb.running(), false);
  const dots = frame("working", 64, 0.6).dots.length;
  assert.equal(orb.el.draws, dots, "exactly one frame was drawn");
  orb.stop();
  assert.equal(w.requested, 0);
});

test("a hidden window stops the loop and showing it again resumes it", () => {
  const { w, doc, win, listeners, step, setVisible } = world();
  const orb = createOrb(doc, win, { state: "connecting", size: 64 });
  orb.start();
  step();
  assert.equal(w.frames.size, 1);
  setVisible(false);
  assert.deepEqual([orb.running(), w.frames.size], [false, 0], "no callback while hidden");
  setVisible(false);
  assert.equal(w.frames.size, 0);
  setVisible(true);
  assert.deepEqual([orb.running(), w.frames.size], [true, 1], "showing it resumes it");
  setVisible(true);
  assert.equal(w.frames.size, 1, "one callback, not two");
  orb.stop();
  setVisible(true);
  assert.deepEqual([w.frames.size, listeners.size], [0, 0], "a stopped orb does not come back with the window");
});

test("started while the window is hidden, it waits and draws no loop", () => {
  const { w, doc, win, setVisible } = world({ hidden: true });
  const orb = createOrb(doc, win, { state: "composing", size: 20 });
  orb.start();
  assert.equal(w.frames.size, 0);
  setVisible(true);
  assert.equal(w.frames.size, 1);
  orb.stop();
});

test("this file sets no timer", () => {
  const src = fs.readFileSync(path.join(__dirname, "..", "orb.js"), "utf8").replace(/^\s*\/\/.*$/gm, "");
  assert.doesNotMatch(src, /setTimeout|setInterval/);
});
