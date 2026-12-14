// The prototype's main window page (#253, decision 0018) and the proof the officer page is unchanged.
const { test } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const crypto = require("node:crypto");
const Today = require("../today.js");

const ui = (f) => path.join(__dirname, "..", f);
const text = (f) => fs.readFileSync(ui(f), "utf8");
const sha = (f) => crypto.createHash("sha256").update(fs.readFileSync(ui(f))).digest("hex");
const ids = (html) => [...html.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]).sort();
const scripts = (html) => [...html.matchAll(/<script\s+src="([^"]+)"/g)].map((m) => m[1]);

// The officer popup's page and its Escape handler are pinned. A change to either must update these
// hashes on purpose, in the same PR that explains why the officer build changed.
test("the officer page and its Escape handler are byte-for-byte what they were", () => {
  assert.equal(sha("index.html"), "211eae940bc7ac4e9e793a357526c019aea0fc35de4cb617345bc8b9e1c127e4");
  assert.equal(sha("canvas.js"), "f6825980f70fd1884b4cb25029e7bb01dba4b19aab4c87c06eaa9880624097d9");
});

test("the main page has every element of the officer page and says it is the main window", () => {
  assert.deepEqual(ids(text("main.html")), ids(text("index.html")));
  assert.deepEqual(ids(text("main.html")), ["ask", "classification", "log", "notice", "status", "today"]);
  assert.match(text("main.html"), /<body data-window="main">/);
  assert.doesNotMatch(text("index.html"), /data-window/, "the officer page never turns on card saving");
});

test("the main page does not load canvas.js, so Escape cannot call close_canvas", () => {
  assert.ok(!scripts(text("main.html")).includes("canvas.js"));
  assert.deepEqual(scripts(text("main.html")), ["dates.js", "router.js", "dashboard.js", "today.js", "main.js", "orb.js", "panel.js", "chat.js"]);
});

{
  const loaded = scripts(text("main.html"));
  test(`no timers in the main window: ${loaded.join(", ")} have no setInterval, setTimeout or requestAnimationFrame (orb.js may ask for animation frames, never timers)`, () => {
    assert.ok(loaded.length > 0);
    for (const f of loaded) {
      const src = text(f);
      // The thinking orb (#269) is the one script that animates, and only while a reply is pending (orb.test.cjs).
      const timers = f === "orb.js" ? ["setInterval", "setTimeout"] : ["setInterval", "setTimeout", "requestAnimationFrame"];
      for (const timer of timers) assert.ok(!src.includes(timer), `${f} uses ${timer}`);
    }
  });
}

test("a notification click's hash is read by the page", () => {
  assert.equal(Today.focusFromHash("#item=7"), 7);
});
