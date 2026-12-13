# Drop target, #286

Shots of `shell/ui/main.html` in headless Chrome at 900 x 640 with a stubbed `__TAURI__` and made-up rows. They are
not from the app bundle: a drag over the window cannot be driven from a script, and macOS refused the window capture.
A shot of the drop target in the real prototype app bundle is Shin's live check on #286 (Done when 3 and 5). Dark mode is the same
page with the dark token block applied unconditionally. At rest the target is hidden (`display: none`).

- `rest-light.png`: no drag.
- `chat-light.png`, `chat-dark.png`: a file dragged over, on Chat.
- `today-light.png`, `today-dark.png`: a file dragged over, on Today.
- `chat-full-light.png`, `chat-full-dark.png`: the same drag over Chat with eight made-up messages behind. The target
  has an opaque `--raised` backing, so its words never print over a message. The chat behind it is covered while the
  drag lasts.
