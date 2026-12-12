# 0018: The prototype build has a main window that stays open

Status: accepted for the prototype build only, made-up data only (issue #253, part of #252). Amends decision 0004. Written exception to the performance rules ("client is dormant when idle", PRD C-1 and C-2). Refs #253, #243.

## Decision

A build with `--features prototype` runs as a normal Mac app: one window labelled `main`, a Dock icon, a Cmd+Tab entry, and an app menu with Edit items. The window loads `main.html`. It stays open when focus moves away.

The officer build is unchanged. It loads `index.html`, runs as a menu-bar app (`ActivationPolicy::Accessory`) and destroys the popup on blur, so an idle officer shell still holds no web view.

## The exception

The prototype's main window holds a web view while it exists, hidden or shown. That breaks "dormant when idle" for the prototype only. The limits:

- Prototype build only. The officer build keeps decision 0004's idle budget.
- No timers and no polling run in the main window: no `setInterval`, no polling `setTimeout` loop, no `requestAnimationFrame`. A static test reads every script `main.html` loads and fails if one appears.
- Everything in the window runs on events, as before.

## Behaviour

- The red close button and Cmd+W hide the window. The app keeps running. Clicking the Dock icon (`RunEvent::Reopen`) shows it again.
- Cmd+Q, the Dock "Quit" and the tray menu "Quit" quit the app. Cmd+Q and the Dock Quit send `terminate:`, which ends the app through `RunEvent::Exit`; the tray Quit uses `app.exit(0)`. The existing `prevent_exit()` only blocks an exit with no code, which comes when the last window is destroyed, so it blocks none of these three.
- The tray click and Cmd+Shift+Space show the main window. A notification click shows it on that item.
- The pending to-do card (title, date, confirm or duplicate) is also kept in Rust memory (`Session`), never on disk, never in chat history and never sent to a model. Hiding and showing keeps the page's own JS state, so the card survives that in the page. The Rust copy is what a rebuilt or reloaded page restores from. Quitting drops it.
- The main window has one page permission, `core:event:allow-listen`, in `shell/src-tauri/capabilities/main-events.json` and for the `main` window only (#286). It lets the page hear a file dropped on it. App commands do not need a permission; plugin calls such as `event.listen` do. No other window has it, and `core:default` is not used, so the page cannot reach the window, webview, app or path APIs. `shell/src-tauri/tests/events.rs` pins both halves: it sends listen, emit, window-close and webview-create from every window the app builds, and several app, window, webview, path and event calls from `main`. The permission cannot be limited to one event, so `main` can also listen for other windows' events, such as replay progress. The page is local with a strict CSP, so the risk is low.
- A file dropped while Today shows switches the window to Chat, so the officer sees the answer; the drop target itself does not switch the view, and the window keeps its size. Shin confirmed this on 12 Dec (comment on #286): keep it, and read the issue's "keeps its sidebar view" as "the sidebar stays", not "the view stays".

## Consequences

- Idle memory of the prototype is higher than the officer build's. That is accepted while the prototype uses made-up data. The officer build's budget (TD section 10) is unaffected.
- This note is revisited before any officer build takes code from the main window.
- Decision 0004 points here for the prototype.
