# Calendar meetings and settings, #176

Shots of `shell/ui/main.html` in headless Chrome at 900 x 700 with a stubbed `__TAURI__` and made-up rows (the stub
is a copy of the page with one script added; no file under `shell/ui` is changed for it). They are not from the app
bundle: macOS refused the window capture to this session (`screencapture` could not create an image from the window
or the rectangle). A throwaway bundle with its own identifier (`...prototype.shot176`), a temporary HOME and a made-up
store did launch and stay up, so the page loads in the real shell, but its window was not captured. A shot from the
real prototype bundle is Shin's live check.

- `today-dark.png`: Today with three meetings above "Due today". The first has two open items beside
  it, the second none, the third a long title and a long item title that wrap inside the row. A meeting has no buttons:
  it is read-only.
- `settings-dark.png`: Settings with one account that has mail and the calendar on, so the row
  offers "Check mail now" and "Check calendar now", and the second box (off by default) asking for the calendar at
  sign-in.

Only the dark rendering was captured: headless Chrome here gave the dark tokens whichever colour scheme was asked for, so a light shot is not included.
