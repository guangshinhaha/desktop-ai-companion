# Meeting notes in Settings, #262

Refs #262. Shots of `shell/ui/main.html` (the Settings page) in headless Chrome at 900 px wide, with a stubbed
`__TAURI__` and made-up data (`ana@example.com`, invented notes). They are not from an app bundle: the real bundle
needs a release build and the screenshot method of #291 was not run for this PR. A shot from the real prototype
bundle (`scripts/bundle-app.sh --prototype`, no-keychain build, throwaway store) is part of Shin's live check on #262.
The page shows one theme only (dark tokens); a light shot was not taken.

- `settings-connected.png`: a Google row and a meeting-notes row, the "Connect meeting notes" field and the daily model-call count.
- `settings-preview.png`: "Check notes now" before the first confirmation: the exact text that would be sent, the counts dropped by the filters, "Send these and start" / "Cancel".
- `settings-result.png`: after confirming: "3 to-dos suggested from your notes", with what the filters dropped.

No real mail, notes, tokens or names appear.
