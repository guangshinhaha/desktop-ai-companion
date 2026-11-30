# Emil Kowalski's design skills

Copied from https://github.com/emilkowalski/skills at commit
`cdc447ac47ade70daa931b5134a56f9ba0b26e95`. MIT licence, in `LICENSE` here.
They are files in this repo: nothing is fetched or run at build time. To update,
read every changed file in full before copying it.

## Added

`animate`, `animation-performance`, `animation-vocabulary`, `apple-design`,
`break-ui`, `choreograph`, `emil-design-eng`, `find-animation-opportunities`,
`gestures`, `improve-animations`, `pick-ui-library`, `prototype`,
`remove-animations`, `review-animations`.

`pick-ui-library`, `prototype` and `review-animations` set
`disable-model-invocation`: only a typed `/name` invokes them. When another
skill or a task needs one, read its `SKILL.md`.

## Left out

| Upstream | Why |
|---|---|
| `write-swift`, `mobile-native`, `animate-expo` | Swift and mobile (M4) |
| `ask-emil` | A router over the whole set; it would send the agent to skills that are not here |
| `ask-sonner` | Usage guide for one React toast library the app does not use |
| `learn-taste` | Not design, animation or library choice: it reads session transcripts and writes agent instructions and lint rules |
| `.claude-plugin/` (manifests, icon) | We copy files; we do not install the plugin |
| `README.md` | Its install step fetches and runs a package |
| `ui-cheatsheet.md`, `performance-cheatsheet.md`, `.pl` | Not part of any skill (`.pl` is empty) |

Some added files still point to `animate-expo` (in `animate` and `animation-performance`). It is not here.

## Edits to upstream text

Every other copied file, and `LICENSE`, is byte-identical to the source commit.

| File | Removed |
|---|---|
| `pick-ui-library/SKILL.md` | `, and install/wire it up if that's part of the request` |
| `animate/SKILL.md` | The line telling the agent to take a curve from easing.dev or easings.co, and the blank line after it |
| `emil-design-eng/SKILL.md` | The "Easing curve resources" line (same two sites), and the blank line before it |
| `review-animations/STANDARDS.md` | The line telling the agent to find curves on the same two sites, and the blank line after it |

The remaining links are references. Do not fetch them as part of a skill.

## This repo's rules win

The skills are written for general web apps, mostly React. Where a recipe
conflicts with `CLAUDE.md` or `docs/td.md`, follow the repo:

- The UI under `shell/` is plain HTML with a strict CSP. React, Motion, Base UI,
  Vaul and Sonner recipes are not a reason to add a dependency or loosen the
  CSP. Check inline styles, inline scripts and single-file HTML prototypes
  against the CSP before using them in the app.
- The client is dormant when idle: no idle or looping animation (for example the
  attention loops in `choreograph`) without a written exception in
  `docs/decisions/`.
- Laggy managed laptops: treat blur and `backdrop-filter` as costly.
- Adding a library that `pick-ui-library` names is a separate decision.
- A skill gives no extra permission. Subagents, worktrees, dev servers (including
  one opened to a phone on the network) and writing files such as `plans/`
  follow this repo's rules and the task.

## Name clashes

Only `break-ui` shares a name, with shinstack's. They do not overwrite each
other: shinstack's is `shinstack:break-ui`, and this one is `break-ui`. For
this app's UI use this one.
