# 0025: A dashboard is a description of known parts, drawn from local data

Status: built for #184 (`risk:high`: the model adapter and the background service; line-by-line review pending in #195). Refs PRD F-4, TD 2D and 2I, decisions 0017 (gate, cap, stop switch), 0022 (nothing starts but by a press) and 0024 (the same one-call pattern for idea cards).

## Decisions

- **The officer presses, once per request.** "Make a view" sits in the Feed's Views block (prototype main window only). One press is one model call through `background::Gate::model_call`, so the stop switch and the 40-a-day cap of #175 apply. Nothing asks on launch, on a timer or when a view is shown.
- **What is sent: the request, and nothing else.** The user message is the officer's request, one plain line of at most 300 characters (no control, direction or zero-width characters). The list of fields and values is in the fixed system text. No item, run, title, count or id is sent. The request can hold personal data, so the call runs as `personal`, through the same adapter and ceiling as chat and mail, with no tools. The request is not logged; the process's log holds metadata only.
- **A view is a closed vocabulary.** A title (at most 80 plain characters) and one to four widgets. A widget has `kind` (`count`, `list`, `table`, `timeline`), `from` (`items`, `runs`), an optional `where` and, for a table only, `group_by`. Over `items` a `where` may use `state`, `kind`, `owner`, `work` (each with its listed values) and `overdue` (only `true`); over `runs`, `status`. A table groups `items` by `state`, `kind`, `owner`, `work` or `rule`, and `runs` by `status`. Anything else (an unknown key, kind, source, field or value, a value that is not exactly one listed word, a title with an odd character) rejects the whole reply. It is dropped and counted, never repaired.
- **Checked twice, from two copies of the list.** The process checks the reply (`service/src/dashboards.ts`) and the shell checks it again (`dashboard::parse`) because the shell does not trust the process with what a model said. One fixture of valid and invalid views (`service/test/fixtures/views.json`) runs against both, and each side's test fails if the fixture misses any part of its own vocabulary, so the two lists cannot drift apart unseen.
- **What is saved is rebuilt, not copied.** `dashboard::parse` builds the view from `&'static str` words in the shell's own tables. The canonical JSON of that is what is stored, in the same key order whatever order the reply used. The query is built from the same words; the only values bound are those words and the clock, so no text from a reply or a request reaches SQL.
- **The shell's gate count decides.** A view is used only if the gate let exactly one call through and kept its reply. A refusal, a stop thrown while the call ran, or a process that returns a view without ever asking leaves nothing. This is the one-press-one-call host of decision 0024 (`idea_ask::IdeasHost`), used as it is. No file added a call to the gate, so the per-file count in `tests/gmail_sync.rs` is unchanged.
- **Saved views redraw with no model.** A saved view is read back through the same check and drawn by code from local data (`Store::draw_dashboard`). It needs no process, no key and no network, and counts nothing against the cap. A stored row that fails the check is shown as "cannot be drawn" and can be deleted.
- **Text only.** The page draws every word as a text node (`shell/ui/dashboard.js`). A title that holds markup is shown as those characters. There is no HTML, script, link or address in a view, so a reply has nowhere to put one.
- **At most 12 views are saved.** A thirteenth press is refused before any call, so a model cannot fill the store. The officer deletes one to make room.
- **Prototype only.** The module, the store table (`dashboard_views`), the commands and the page block are behind `feature = "prototype"`; `scripts/check-no-relay.sh` fails if the officer build holds `dashboard_views`.

## Calls made for Shin (all easy to undo)

- **Manual press, not automatic.** Asking on its own would spend the shared cap and send words unasked.
- **Two sources, five item filters.** Adding a field or value is one word in the shell's table and one in the process's, plus a line in the fixture; the tests fail until all three agree.
- **Widgets show titles on the officer's own screen.** A list over `items` or `runs` draws titles of local items and the names of recorded tasks, at any classification. They are drawn only on this device, in the main window, and are never sent anywhere.
- **On the mock route the stand-in answers one fixed view** (`mockDashboardRoute`, only for this prompt), so the whole path can be seen with no key. It is the route's stand-in for a model, not a rule.

## Limits

- The ceiling is the prototype's: the route takes `personal` and `synthetic` only. A request is personal data. No real account or real data goes through this until Shin has chosen the account, TD Section 9 is done and the reviews owed in #195 are done.
- A model can still choose a view that is not what the officer meant. The officer sees the title and the widgets' descriptions before relying on it; no part of a view acts on anything.
