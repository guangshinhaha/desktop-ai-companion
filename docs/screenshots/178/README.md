# Google Tasks approval, delete and conflict, #178

Shots of `shell/ui/main.html` (Tasks view) in headless Chrome with a stubbed `__TAURI__` and made-up rows: the stub is
a copy of the page with one script added, so no file under `shell/ui` is changed for it. They are not from the app
bundle (no native helper was run, so no Dock icon was involved). A shot from the real prototype bundle is Shin's live
check.

- `waiting-dark.png`: "Waiting for your answer" with one card of each kind: a change a rule or the assistant made, a
  new to-do a rule made, a delete, and a same-field conflict with "Keep here" and "Keep Google's".
- `delete-ask-dark.png`: "Delete..." on a to-do that is also a Google task opens the ask: delete in both places, delete
  here only, or cancel.
- `tasks-full-dark.png`: the whole view, with a to-do deleted in Google under Closed with its reason and Undo.

Only the dark rendering was captured, as for #177.
