# Google Tasks sync, #177

Shots of `shell/ui/main.html` in headless Chrome at 900 x 1000 with a stubbed `__TAURI__` and made-up rows (three
`example.com` accounts; the stub is a copy of the page with one script added, so no file under `shell/ui` is changed
for it). They are not from the app bundle: as for #176, macOS refused the window capture to this session. A shot from
the real prototype bundle is Shin's live check.

- `settings-dark.png`: Settings with three accounts, one linked to a list and getting new to-dos, one with no list, one linked.
- `settings-pick-dark.png`: the list picker after "Choose a Tasks list".
- `settings-checked-dark.png`: after "Check tasks now", with the counts line and a waiting to-do.
- `tasks-dark.png`: the Tasks view with synced to-dos, one with a long title.
- `edit-dark.png`: the edit form for a to-do (title and day).

Only the dark rendering was captured: headless Chrome here gave the dark tokens whichever scheme was asked for.
