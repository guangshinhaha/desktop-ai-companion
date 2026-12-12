# Desktop AI Companion (working title)

A thin desktop assistant for Singapore public officers, built by GRL (GovTech).
It keeps one list of what the user and the assistant have to do, and reminds the
user before something slips. The prototype, used only by Shin on personal
accounts, is the main build. Record and replay is good to have: it drives an
app's UI, verifies each step and pauses for a named officer's approval before
consequential steps. Chat and drafting are interim until they build on Desk.
Spec: `docs/prd.md` (source; regenerate `docs/prd.docx` with
`python3 scripts/md2docx.py docs/prd.md docs/prd.docx`). Technical
design: `docs/td.md`.

shinstack-mode: auto
shinstack-mode.deploy: ask
shinstack-mode.shared: ask
factory-concurrency: 5
factory-auto-ready: true
factory-sensitive: true
factory-merge-target: dev
factory-release-path: #197

## Factory mode

Sessions here follow shinstack (the plugin must be installed) like a factory line. Use its skills; this section adds only what they don't say.

- Build an issue: `/shinstack:feature`. PR and review depth by tier: `/shinstack:opening-a-pr`.
- High risk: `/shinstack:blast-radius`, then `/shinstack:interrogate`.
- Independent verifier and merge: `/shinstack:ship`. Merge only with `--match-head-commit <sha>`; if gh refuses, stop and report.
- Several `ready` issues queued: `/shinstack:coordinate` runs them. It still takes them oldest first and one at a time.

Companion rules:

1. Work only issues labelled `ready`, oldest first. Up to 5 builds run at once (Shin, 10 Dec; 3 from 24 Nov), each in its own worktree, only on issues whose dependencies have merged and that touch different areas of the code. Verifiers and CI don't count toward the 5.
2. Intake gate: if the issue has no testable "Done when" list, comment what's missing and stop.
3. Tier comes from the issue's `risk:none|low|medium|high` label. If it has no `risk:` label, pick a tier, say which and why, and add the label.
4. Anything touching recording capture, redaction, stored recordings, the approval gate, the audit trail, OS permissions (screen recording, accessibility), connectors, account tokens or API keys, the work-mail filter, writes to a connected system, the chat engine's tool settings, the phone channel, the model adapter or classification ceiling, the background or hosted service, or the line between the prototype and officer builds is at least `risk:high`.
5. `risk:none` (docs, typos, copy): no independent verifier. Tests and CI are the gate.
6. For `risk:low` and above, the verifier is a fresh subagent that hasn't seen the build reasoning. Its verdict counts only at the head commit it ran at.
7. No Codex or external review. Claude only.
8. Finish with a comment on the issue: the PR link and one line on what you learned. Friction in this repo goes in a new issue here; friction in shinstack goes to the shinstack repo (router: Friction).
9. Blocked on a product call while Shin is away: use `/shinstack:consult-shin`, log the pick on the issue, keep going. A PR that carries the pick merges on the normal gate for its tier; it does not wait for Shin to review the pick. Merge, deploy, credentials, irreversible actions, and anything in PRD Section 13 (open questions for 7 Dec) never go through it.
10. Each PRD milestone (Section 11: M1 to M4) is a GitHub milestone. A milestone ends with `/shinstack:uat` after its issues merge. It is not done until that has run. Issues whose Done when ends in a Live check stay open until it passes. A PR for such an issue uses `Refs #N`, never `Closes` or `Fixes`, as in rule 13. When such an issue's PR merges, add `live-check`.
11. A milestone's exit is a continue / narrow / stop call (PRD Sections 10 and 11). That call is Shin's: report the evidence and stop.
12. A milestone's order (in its description) wins over oldest-first.
13. Only Shin can finish a `hands-on` issue (live check, real accounts or config, a decision). Unattended runs skip it, and a PR for it uses `Refs #N`, never `Closes`.
14. `discovery` means not decided: run the spike or get the product call before building. A spike ends in a note in `docs/decisions/` and merges no product code.
15. Each milestone has one `epic` issue: the goal, what we build, and its sub-issues (GitHub sub-issues). The epic closes when the milestone's UAT has run and Shin has made the exit call.

### Labels

| Label | Means |
|---|---|
| `ready` | Shin's permission to build. Only M1 issues carry it, once Shin approves the issue list, until the next milestone is groomed |
| `risk:none` to `risk:high` | Review tier (rules 3 to 6) |
| `hands-on` | Only Shin can finish it (rule 13) |
| `discovery` | Spike or product call first (rule 14) |
| `consult-shin` | An advisor pick made while Shin was away, waiting for Shin's review (rule 9) |
| `epic` | A milestone's parent issue (rule 15) |
| `live-check` | The PR has merged and only the live check is left. Added at merge, so unattended runs skip it |

### Milestone description

Every milestone description has these parts, so `/shinstack:coordinate` can run it and `/shinstack:uat` can end it:

- **Goal:** one line.
- **In** and **Out**.
- **Order (beats oldest-first):** issue numbers, with why each comes where it does.
- **Hands-on (Shin):** what only Shin can do, and when.
- **Unattended run:** the exit command `gh issue list --milestone "<name>" --state open --search "-label:hands-on -label:epic -label:live-check"` prints nothing once the agent-doable issues merge. Then `/shinstack:uat`; Shin closes the milestone. Escape hatch: `/goal clear`.

## Commands

- Test everything: `scripts/test.sh` (runs every package, exits non-zero if any fails).
- Real-keychain store tests (ignored in CI, run on a signed-in Mac): `cd shell/src-tauri && cargo test --test store -- --ignored`.
- Needs Swift 6 (Xcode), Node 24+ (TypeScript runs via Node type stripping; no install step yet) and Rust (`brew install rustup`, `rustup-init -y`) for `shell/`.
- Shell: `cd shell/src-tauri && cargo build --release`; run `target/release/companion-shell`. The officer build lives in the menu bar and Cmd+Shift+Space opens the canvas. The prototype build (`--features prototype`) is a normal Mac window with a Dock icon (decision 0018): Cmd+Shift+Space shows it, the red button hides it, the Dock icon brings it back and Cmd+Q quits. `--ping-executor` does the sidecar ping headless; set `EXECUTOR_BIN` to the executor binary.
- Prototype build (its own store file and keychain key; the default is the officer build): `cd shell/src-tauri && COMPANION_NODE="$(node -p process.execPath)" cargo build --release --features prototype`. It runs `service/` from that Node; without `COMPANION_NODE` the build uses `/opt/homebrew/bin/node`.
- Prototype with the user's own model key (#168; tray items "Model key..." and "Remove key"): same command with `--features own-key`, or `scripts/bundle-app.sh --own-key` for a signed bundle. Its tests: `cd shell/src-tauri && COMPANION_NODE="$(node -p process.execPath)" cargo test --features own-key --lib own_key`. Real keychain, on a signed-in Mac: `cargo test --features own-key --lib real_keychain -- --ignored`.
- Prototype without the keychain (made-up data only, decision 0016): add `no-keychain`, as in `cargo build --release --features prototype,no-keychain`. The store key is a file beside the store, in its own folder. Not with `own-key`; an officer build cannot contain it.
- App bundle: `scripts/bundle-app.sh [--prototype]` builds, signs (ad hoc, with the bundle identifier) and installs `~/Applications/Companion.app` or `Companion Prototype.app`. Reminders work only from that bundle; a bare `target/release` binary has no notifications. `companion-shell --notify-check [--probe]` checks the notification centre from the bundle.
- One package: `cd executor-macos && swift test`, or `cd <stand-in|harness|schema|model-adapter|service> && npm test`.
- CI: `.github/workflows/test.yml` runs `scripts/test.sh` on a macOS runner for every PR.

## Scope (from the PRD)

- GRL builds: the item list, reminder rules, notifications, today view and task
  list. Chat, drafting, connectors, the background service, audit and the library
  store are interim builds behind adapters, consolidated with Desk, Harness,
  Muninn and Assistant Desk later. Reuse their inner-source code where access is
  granted; never depend on that access until it is.
- Milestones, in order: M1 core (chat, tasks, today, notifications), M2
  connectors (Gmail, Google Calendar, Google Tasks), M3 feed, idea cards and
  dashboards, M4 hosted service and iOS app. Current: M1, on made-up data. No
  hosted server before M4. Nothing may depend on COMET access.
- The 7 Dec review concluded that the prototype can be built on, so building
  continues with no time limit set (Shin, 11 Dec). Everything else in this file,
  made-up data included, still applies.
- A feature is in scope only if it helps the assistant catch an item, remind the
  user about it or get it done, and belongs to M1 to M4.
- Record and replay is good to have. Keep what is built; safety fixes only.
- Model calls go only through one adapter, to a route cleared for the data's
  classification. The app window never holds a model credential or token. A
  user's own API key stays in the keychain, used only by the local background
  process; no code may do this before its decision record (TD Section 3.3).
- UI uses the design, animation and library-choice skills from
  `emilkowalski/skills`, copied into `.claude/skills/` (source commit, licence
  and edits in its README). For this app's UI, where they overlap shinstack
  design skills, Emil's come first: `break-ui`, not `shinstack:break-ui`. This
  file and `docs/td.md` win over a skill's recipe (plain HTML under `shell/`
  with a strict CSP, performance rules, no new dependency without need). Swift
  and mobile ones come with iOS (M4); read each in full before adding it.
- The assistant starts a task only when told. It sends or changes nothing
  outside the app without approval; only the user's own task edits sync
  unasked, and a delete in a connected system always asks (TD Sections 2E, 2I).
- The prototype has its own build, store and model route. No government or work
  data, and work accounts stay off. No real mail, token, key, fixture from real
  data or screenshot of personal data is committed: this repo is public.

## Performance rules (laggy managed laptops)

Event-based capture only, never continuous video. Reasoning in the cloud; the
client executes and reports state. Steps wait for verified state, never fixed
sleeps. Client is dormant when idle. Breaking a rule needs a written exception
in `docs/decisions/`.

## Data

Recordings may capture student, staff or citizen data (PDPA). Redact at
capture; store steps and field references, not values. Never send recordings
or captured data to external services, gists, pastes or public repos.

Mail, calendar and task data is personal data, including other people's. Build
and test on made-up data. No real account or real information through a model
until Shin has chosen the account, the checks in TD Section 9 are done, and
every review owed in #195 is done or has a follow-up issue. Mail passes the
work-mail filter and preview before any model call, and bodies are never
stored.

## Gates

Hooks and CI come from gantry (`lefthook.yml`, `.github/workflows/`).
A task is done only when the pre-push checks pass. Never use `--no-verify`.
CI runs every check even when an earlier one fails, so read the whole run.

## Review rules

- Auth, permissions, personal data, recording/redaction and deploy scripts: a
  PR that touches any of these is at least `risk:high`. While the prototype uses
  only made-up data, a High-risk PR may merge once its checks pass and an
  independent strong-model review (a fresh Opus or stronger agent that did not
  see the build) passes at its head. Shin reviews it line by line later; add it
  to the list in #195. Before any real account or real data, human line-by-line
  review is required again. A PR that loosens a check or a review gate still
  waits for Shin. This does not change what asks first (deploy, shared writes,
  credentials).
- UI: review by screenshot. A screenshot helper that opens a native web view must set its activation policy to accessory (`NSApp.setActivationPolicy(.accessory)`), so it never shows or bounces a Dock icon on Shin's Mac. Test the real app from `scripts/bundle-app.sh --prototype`, never a bare `target/release` binary.

## Knowledge

- Decisions: docs/decisions/
- Backlog and status: GitHub issues, not .md files.
