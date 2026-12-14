//! Menu-bar shell. One tray icon, one canvas window created on demand and destroyed on close,
//! so an idle officer shell holds no web view. The prototype build instead keeps one main window with a
//! Dock icon (decision 0018). The network calls are chat to the companion service (`chat.rs`), over https or
//! to this machine, and, in the prototype only, the public feeds the user chose (`feed.rs`, decision 0020).

pub mod approval;
pub mod assistant;
#[cfg(feature = "prototype")]
pub mod background;
pub mod card;
#[cfg(feature = "prototype")]
pub mod connectors;
pub mod chat;
pub mod csv;
#[cfg(feature = "prototype")]
pub mod dashboard;
#[cfg(feature = "prototype")]
pub mod dashboard_ask;
pub mod executor;
#[cfg(feature = "prototype")]
pub mod feed;
pub mod extract;
#[cfg(feature = "prototype")]
pub mod idea_ask;
pub mod idea_model;
pub mod ideas;
pub mod listrun;
pub mod progress;
pub mod quick;
pub mod recording;
pub mod notes;
pub mod reuse;
pub mod review;
pub mod router;
#[cfg(feature = "prototype")]
pub mod service;
pub mod rules;
mod run_ui;
#[cfg(feature = "prototype")]
pub mod scheduled;
#[cfg(feature = "prototype")]
pub mod schedules;
pub mod store;
pub mod today;
pub mod usage;
pub mod verification;
pub mod notify;
#[cfg(target_os = "macos")]
pub mod notify_macos;
pub mod wake;
pub mod window;

use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut, ShortcutState};

const CANVAS: &str = "canvas";

#[cfg_attr(feature = "prototype", allow(dead_code))]
fn open_canvas(app: &AppHandle) {
    open_canvas_at(app, None);
}

/// Opens the canvas, on one item when a notification was clicked (#166). An open canvas is told with a
/// `focus-item` event instead of being rebuilt.
#[cfg_attr(feature = "prototype", allow(dead_code))]
fn open_canvas_at(app: &AppHandle, item: Option<i64>) {
    if let Some(w) = app.get_webview_window(CANVAS) {
        let _ = w.set_focus();
        if let Some(id) = item {
            let _ = w.emit("focus-item", id);
        }
        return;
    }
    let page = item.map_or_else(|| "index.html".to_string(), notify::canvas_url_for_item);
    let built = WebviewWindowBuilder::new(app, CANVAS, WebviewUrl::App(page.into()))
        .title("Companion")
        .inner_size(560.0, if item.is_some() { 520.0 } else { 76.0 })
        .decorations(false)
        .resizable(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .center()
        .build();
    if let Ok(w) = built {
        // Closing on blur keeps the shell dormant: click away and the web view is gone.
        let handle = w.clone();
        w.on_window_event(move |e| {
            if let WindowEvent::Focused(false) = e {
                let _ = handle.close();
            }
        });
        if item.is_some() {
            let _ = w.set_focus();
        }
    }
}

#[cfg_attr(feature = "prototype", allow(dead_code))]
fn toggle_canvas(app: &AppHandle) {
    match app.get_webview_window(CANVAS) {
        Some(w) => {
            let _ = w.close();
        }
        None => open_canvas(app),
    }
}

/// The shortcut and the tray click: the officer popup toggles; the prototype toggles its quick-capture panel (#255).
fn open_from_shortcut_or_tray(app: &AppHandle) {
    #[cfg(not(feature = "prototype"))]
    toggle_canvas(app);
    #[cfg(feature = "prototype")]
    toggle_quick(app);
}

/// A clicked notification: the officer popup opens on the item; the prototype shows its main window on it.
fn open_on_item(app: &AppHandle, item: i64) {
    #[cfg(not(feature = "prototype"))]
    open_canvas_at(app, Some(item));
    #[cfg(feature = "prototype")]
    show_main(app, Some(item));
}

/// The prototype's main window (decision 0018): shown, or built on first use. It stays open when focus
/// moves away. The red button and Cmd+W hide it, and the Dock icon brings it back.
#[cfg(feature = "prototype")]
fn show_main(app: &AppHandle, item: Option<i64>) {
    if let Some(w) = app.get_webview_window(window::MAIN) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        if let Some(id) = item {
            let _ = w.emit("focus-item", id);
        }
        return;
    }
    let spec = &window::MAIN_SPEC;
    let built = WebviewWindowBuilder::new(app, window::MAIN, WebviewUrl::App(window::main_page(item).into()))
        .title("Companion")
        .inner_size(spec.width, spec.height)
        .min_inner_size(spec.min_width, spec.min_height)
        .decorations(spec.decorations)
        .resizable(spec.resizable)
        .always_on_top(spec.always_on_top)
        .skip_taskbar(spec.skip_taskbar)
        .center()
        .build();
    if let Ok(w) = built {
        let handle = w.clone();
        w.on_window_event(move |e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                if window::close_action(window::MAIN) == window::CloseAction::Hide {
                    api.prevent_close();
                    let _ = handle.hide();
                }
            }
        });
    }
}

/// The prototype's quick-capture panel (#255): closed if it is open, else built. It closes on blur, so its web view
/// is destroyed whenever the officer clicks away, and what was typed lives in `Session.quick`.
#[cfg(feature = "prototype")]
fn toggle_quick(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(window::QUICK) {
        let _ = w.close();
        return;
    }
    let spec = &window::QUICK_SPEC;
    let built = WebviewWindowBuilder::new(app, window::QUICK, WebviewUrl::App("quick.html".into()))
        .title("Companion")
        .inner_size(spec.width, spec.height)
        .decorations(spec.decorations)
        .resizable(spec.resizable)
        .always_on_top(spec.always_on_top)
        .skip_taskbar(spec.skip_taskbar)
        .transparent(true)
        .shadow(true)
        .center()
        .build();
    if let Ok(w) = built {
        // The native material under the page's own glass, with the same corner radius as `--radius-window`.
        let _ = w.set_effects(
            tauri::window::EffectsBuilder::new().effect(tauri::window::Effect::Popover).radius(22.0).build(),
        );
        let handle = w.clone();
        w.on_window_event(move |e| {
            if let WindowEvent::Focused(false) = e {
                let _ = handle.close();
            }
        });
        let _ = w.set_focus();
    }
}

/// The panel's draft, for a panel that was closed by a click away. Only the panel may ask.
#[cfg(feature = "prototype")]
#[tauri::command]
fn quick_get(session: tauri::State<Session>, window: tauri::WebviewWindow) -> Result<Option<serde_json::Value>, String> {
    only_quick(&window)?;
    Ok(session.quick.get().map(|d| d.to_json()))
}

/// Keeps the draft on every keystroke, or clears it with an empty line. A refused draft leaves the slot as it was.
#[cfg(feature = "prototype")]
#[tauri::command]
fn quick_set(session: tauri::State<Session>, window: tauri::WebviewWindow, draft: serde_json::Value) -> Result<(), String> {
    only_quick(&window)?;
    session.quick.set(quick::QuickDraft::from_json(&draft)?);
    Ok(())
}

#[cfg(feature = "prototype")]
fn only_quick(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == window::QUICK {
        Ok(())
    } else {
        Err("only the quick panel may do that".into())
    }
}

/// Escape: closes the panel. The draft stays.
#[cfg(feature = "prototype")]
#[tauri::command]
fn quick_close(app: AppHandle, window: tauri::WebviewWindow) -> Result<(), String> {
    only_quick(&window)?;
    let _ = app.get_webview_window(window::QUICK).map(|w| w.close());
    Ok(())
}

/// Return on a row: the main window comes forward on that item.
#[cfg(feature = "prototype")]
#[tauri::command]
fn quick_open_item(app: AppHandle, window: tauri::WebviewWindow, id: i64) -> Result<(), String> {
    only_quick(&window)?;
    show_main(&app, Some(id));
    let _ = app.get_webview_window(window::QUICK).map(|w| w.close());
    Ok(())
}

/// The line was not a to-do. In one step: the line goes to the main window's chat slot, the draft is cleared, the
/// main window comes forward and is told. It is never sent: the officer reads it in the chat input first.
#[cfg(feature = "prototype")]
#[tauri::command]
fn quick_to_chat(app: AppHandle, session: tauri::State<Session>, window: tauri::WebviewWindow, line: String) -> Result<(), String> {
    only_quick(&window)?;
    if line.chars().count() > quick::MAX_LINE {
        return Err("the line is too long".into());
    }
    session.chat_line.push(&line);
    session.quick.set(None);
    show_main(&app, None);
    let _ = app.emit_to(window::MAIN, "chat-line", ());
    let _ = app.get_webview_window(window::QUICK).map(|w| w.close());
    Ok(())
}

/// The lines the panel handed to chat that the main page has not taken. Only the main window may take them.
#[cfg(feature = "prototype")]
#[tauri::command]
fn chat_line_take(session: tauri::State<Session>, window: tauri::WebviewWindow) -> Result<Option<String>, String> {
    if window.label() != window::MAIN {
        return Err("only the main window may take that".into());
    }
    Ok(session.chat_line.take())
}

/// What the panel shows of a waiting approval card: a summary. It is the card's own words, so it can carry a value the
/// run enters; `inputs` and `constants` stay here (decision 0018). It answers
/// nothing, takes nothing and changes nothing. Only the panel may ask.
#[cfg(feature = "prototype")]
#[tauri::command]
fn approval_waiting(session: tauri::State<Session>, window: tauri::WebviewWindow) -> Result<Option<serde_json::Value>, String> {
    only_quick(&window)?;
    Ok(session.approval.lock().ok().and_then(|p| p.as_ref().map(|p| quick::approval_summary(&p.card))))
}

/// Brings the window that holds the waiting card forward. The answer is still given there. Only the panel may ask.
#[cfg(feature = "prototype")]
#[tauri::command]
fn approval_show(app: AppHandle, session: tauri::State<Session>, window: tauri::WebviewWindow) -> Result<(), String> {
    only_quick(&window)?;
    let label = session.approval.lock().ok().and_then(|p| p.as_ref().map(|p| p.label.clone()));
    if let Some(w) = label.and_then(|l| app.get_webview_window(&l)) {
        let _ = w.set_focus();
    }
    Ok(())
}

/// The pending card, for a rebuilt main window (decision 0018). Prototype build only.
#[cfg(feature = "prototype")]
#[tauri::command]
fn card_get(session: tauri::State<Session>) -> Option<serde_json::Value> {
    session.card.get().map(|c| c.to_json())
}

/// Keeps the pending card, or clears it with null. A refused card leaves the slot as it was.
#[cfg(feature = "prototype")]
#[tauri::command]
fn card_set(session: tauri::State<Session>, card: Option<serde_json::Value>) -> Result<(), String> {
    let parsed = match card {
        Some(v) if !v.is_null() => Some(card::PendingCard::from_json(&v)?),
        _ => None,
    };
    session.card.set(parsed);
    Ok(())
}

#[tauri::command]
fn close_canvas(app: AppHandle) {
    if let Some(w) = app.get_webview_window(CANVAS) {
        let _ = w.close();
    }
}

/// The prototype's one local process, shared by chat, feed discussions and assistant tasks, started on the first turn,
/// so all of them reach the model only through it.
#[cfg(feature = "prototype")]
fn prototype_service() -> &'static service::StdioService {
    static SERVICE: std::sync::OnceLock<service::StdioService> = std::sync::OnceLock::new();
    SERVICE.get_or_init(service::StdioService::prototype)
}

/// Chat turn (#31). Chunks stream to the canvas over `on_event`; the full reply is not returned. The result
/// is `{"proposed": {"id", "title"}}` when the reply suggested a new to-do, else `{"proposed": null}` (#170).
/// The error is plain words for the officer, with a kind the canvas can branch on.
#[tauri::command]
async fn chat_send(
    classification: String,
    messages: serde_json::Value,
    on_event: tauri::ipc::Channel<serde_json::Value>,
) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        let now = now_secs();
        // The prototype talks to its own local process over stdin and stdout. The officer build uses the
        // service at COMPANION_SERVICE_URL.
        #[cfg(feature = "prototype")]
        let service = prototype_service();
        #[cfg(not(feature = "prototype"))]
        let service = &chat::HttpService::from_env().map_err(|e| e.to_json())?;
        let mut store = open_store().map_err(|_| chat::SendError::NotSaved.to_json())?;
        let mut on_text = |t: &str| {
            let _ = on_event.send(serde_json::json!({ "text": t }));
        };
        let proposed = chat::chat_turn(service, &mut store, &classification, &messages, now, &mut on_text).map_err(|e| e.to_json())?;
        usage::Tally::device().note(usage::Event::ChatRequest);
        Ok(serde_json::json!({ "proposed": proposed.map(|(id, title)| serde_json::json!({ "id": id, "title": title })) }))
    })
    .await
    .map_err(|_| chat::SendError::ReplyFailed.to_json())?
}

/// A turn of a discussion about an update card (#181). The page sends the card's id and the discussion so far;
/// the classification and the article's text come from the store. Chunks stream over `on_event`. No tools
/// and no to-do suggestions: the service is asked in discuss mode and any suggestion is dropped.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn chat_discuss(
    item: i64,
    messages: serde_json::Value,
    on_event: tauri::ipc::Channel<serde_json::Value>,
) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        let service = prototype_service();
        let mut store = open_store().map_err(|_| chat::SendError::NotSaved.to_json())?;
        let mut on_text = |t: &str| {
            let _ = on_event.send(serde_json::json!({ "text": t }));
        };
        chat::discuss_turn(service, &mut store, item, &messages, now_secs(), &mut on_text).map_err(|e| e.to_json())?;
        usage::Tally::device().note(usage::Event::ChatRequest);
        Ok(serde_json::json!({ "proposed": null }))
    })
    .await
    .map_err(|_| chat::SendError::ReplyFailed.to_json())?
}

/// Which build this is and the classification levels it offers, so the canvas shows the right ones (#219).
/// The prototype offers made-up and personal only, and the canvas says to use made-up data.
#[tauri::command]
fn profile_info() -> serde_json::Value {
    let profile = match store::PROFILE {
        store::Profile::Prototype => "prototype",
        store::Profile::Officer => "officer",
    };
    serde_json::json!({ "profile": profile, "levels": chat::LEVELS })
}

/// Reads a dropped file's text on this machine. The text goes back to the canvas, nothing else.
#[tauri::command]
async fn chat_attach(path: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let p = std::path::PathBuf::from(&path);
        let text = extract::extract_text(&p).map_err(|e| e.plain().to_string())?;
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("document").to_string();
        Ok(serde_json::json!({ "name": name, "text": text }))
    })
    .await
    .map_err(|_| extract::ExtractError::Unreadable.plain().to_string())?
}

/// The canvas starts as one input; today's list and the conversation open it up. Centred again, so
/// the input at the bottom stays on a small screen.
#[tauri::command]
fn expand_canvas(app: AppHandle) {
    if let Some(w) = app.get_webview_window(CANVAS) {
        let _ = w.set_size(tauri::LogicalSize::new(560.0, 520.0));
        let _ = w.center();
    }
}

/// The one list, for today and the task list (#163). Titles go to the canvas only. The canvas reads it as
/// it opens, so the rules run first and the read already shows the new period (#164).
#[tauri::command]
async fn items_list() -> Result<Vec<serde_json::Value>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        rules::run_now();
        today::list(&open_store()?, now_secs())
    })
        .await
        .map_err(|e| e.to_string())?
}

/// Adds a to-do the officer typed and confirmed. No model and no network.
#[tauri::command]
#[cfg_attr(not(feature = "prototype"), allow(unused_variables))]
async fn todo_add(
    app: AppHandle,
    window: tauri::WebviewWindow,
    title: String,
    due_at: Option<i64>,
    classification: String,
    allow_duplicate: bool,
) -> Result<serde_json::Value, String> {
    // The panel's draft as it was when the add started, so only that draft is cleared by it (#255).
    #[cfg(feature = "prototype")]
    let from_quick = window.label() == window::QUICK;
    #[cfg(feature = "prototype")]
    let draft = if from_quick { app.state::<Session>().quick.get() } else { None };
    let added = tauri::async_runtime::spawn_blocking(move || {
        // A key of its own each time, so "add anyway" makes a second item.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let added = today::add_todo(&mut open_store()?, &title, due_at, &classification, allow_duplicate, &format!("todo:typed:{nanos}"), now_secs());
        rules::run_now();
        added
    })
    .await
    .map_err(|e| e.to_string())?;
    // Prototype only: a to-do written from another window is announced to the main window, which re-reads the list.
    #[cfg(feature = "prototype")]
    {
        if quick::should_tell_main(window.label(), &added) {
            quick::tell_main(&app);
        }
        // Rust clears the panel's draft, and only on success: the page can vanish on blur at any moment.
        if let (true, Some(d), Ok(v)) = (from_quick, draft.as_ref(), added.as_ref()) {
            if v.get("added").is_some() {
                app.state::<Session>().quick.clear_if(d);
            }
        }
    }
    added
}

/// The officer's one step on an item: done, snooze, dismiss, accept or undo.
#[tauri::command]
async fn item_act(id: i64, action: String, until: Option<i64>) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let acted = usage::counted_act(&usage::Tally::device(), &mut open_store()?, id, &action, until, now_secs());
        rules::run_now();
        acted
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The officer changes a to-do's words or time (#177). A linked one reaches Google at the next sync (a date, a
/// title); nothing is sent from here.
#[tauri::command]
async fn item_edit(id: i64, title: Option<String>, due_at: Option<i64>) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let done = today::edit_todo(&mut open_store()?, id, title.as_deref(), due_at, now_secs());
        rules::run_now();
        done
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Runs a Google Tasks command with the relay, the clock and the local zone. Not compiled into a `no-keychain`
/// build, which has no Google sign-in.
#[cfg(all(feature = "prototype", not(feature = "no-keychain")))]
fn tasks_run<T: Send + 'static>(
    f: impl FnOnce(&dyn Fn() -> Result<store::Store, connectors::tasks::TasksError>, &dyn connectors::tasks::TasksHost) -> Result<T, connectors::tasks::TasksError> + Send + 'static,
) -> Result<T, serde_json::Value> {
    use connectors::tasks::{self, TasksError as E};
    let fail = |e: E| {
        let message = match e {
            E::Off => "Google Tasks is off for this account.",
            E::NoTasksAccess => "This account was connected without Google Tasks. Disconnect it and connect it again with tasks turned on.",
            E::NotLinked => "Choose a list first.",
            E::Busy => "Tasks are already being checked.",
            E::NoSuchList => "That list is not one of this account's lists.",
            E::NoSuchChange => "That change is no longer waiting.",
            E::Changed => "Google changed that task since you were asked. Nothing was sent. Check Google Tasks again.",
            E::Unavailable => "Google Tasks could not be reached right now.",
            E::Store => "Google Tasks could not be saved.",
        };
        serde_json::json!({ "kind": e.kind(), "message": message })
    };
    let relay = google_relay().ok_or_else(|| fail(E::Unavailable))?;
    let open = || open_store().map_err(|_| E::Store);
    let zone = rules::LocalZone;
    let host = tasks::Host { relay, now: &now_secs, zone: &zone };
    f(&open, &host).map_err(fail)
}

#[cfg(all(feature = "prototype", feature = "no-keychain"))]
fn tasks_not_built() -> serde_json::Value {
    serde_json::json!({ "kind": "not_built", "message": "This build has no Google sign-in." })
}

/// The account's own lists, for the user to pick one: `[{id, title}]`.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn tasks_lists(id: String) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(feature = "no-keychain")]
        {
            let _ = id;
            Err(tasks_not_built())
        }
        #[cfg(not(feature = "no-keychain"))]
        tasks_run(move |open, host| {
            let all = connectors::tasks::lists(open, host, &id)?;
            Ok(serde_json::Value::Array(all.into_iter().map(|(i, t)| serde_json::json!({ "id": i, "title": t })).collect()))
        })
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "unavailable", "message": "Google Tasks could not be reached right now." }))?
}

/// Links the account to the list the user picked.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn tasks_link(id: String, list: String) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(feature = "no-keychain")]
        {
            let _ = (id, list);
            Err(tasks_not_built())
        }
        #[cfg(not(feature = "no-keychain"))]
        tasks_run(move |open, host| connectors::tasks::link(open, host, &id, &list).map(|_| serde_json::json!({ "linked": true })))
    })
    .await
        .map_err(|_| serde_json::json!({ "kind": "unavailable", "message": "Google Tasks could not be reached right now." }))?
}

/// Stops syncing the account's list. What came from Google is removed here; nothing changes in Google.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn tasks_unlink(id: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let removed = open_store()?.unlink_tasks_list(&id, now_secs()).map_err(|e| e.to_string())?;
        #[cfg(not(feature = "no-keychain"))]
        if let Some(r) = google_relay() {
            r.unlink_list(&id);
        }
        rules::run_now();
        Ok(serde_json::json!({ "removed": removed }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The user moves "new to-dos go here" to this account.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn tasks_sender(id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || open_store()?.set_tasks_sender(&id).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

/// Syncs the account's linked list now. A manual refresh always runs and reads the whole list.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn tasks_refresh(id: String, manual: Option<bool>) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(feature = "no-keychain")]
        {
            let _ = (id, manual);
            Err(tasks_not_built())
        }
        #[cfg(not(feature = "no-keychain"))]
        {
            let done = tasks_run(move |open, host| connectors::tasks::sync(open, host, &id, manual != Some(false)).map(|o| o.to_json()));
            rules::run_now();
            done
        }
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "unavailable", "message": "Google Tasks could not be reached right now." }))?
}

/// What waits for the officer before it reaches Google, or before a clash is settled (#178): the shape the page
/// draws, with the item's own title and no Google id.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn tasks_changes() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let all = open_store()?.task_changes_view().map_err(|e| e.to_string())?;
        Ok(serde_json::Value::Array(
            all.into_iter()
                .map(|(c, title)| {
                    serde_json::json!({
                        "id": c.id, "item": c.item, "kind": c.kind.as_str(), "field": c.field, "origin": c.origin,
                        "title": title, "detail": c.detail,
                    })
                })
                .collect(),
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The officer's yes or no to a waiting update, new to-do or delete. A yes sends exactly what the card showed.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn tasks_decide(id: i64, approve: bool) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(feature = "no-keychain")]
        {
            let _ = (id, approve);
            Err(tasks_not_built())
        }
        #[cfg(not(feature = "no-keychain"))]
        {
            let done = if approve {
                tasks_run(move |open, host| connectors::tasks::approve(open, host, id).map(|_| serde_json::json!({ "approved": true })))
            } else {
                tasks_run(move |open, host| connectors::tasks::reject(open, id, host.now()).map(|_| serde_json::json!({ "rejected": true })))
            };
            rules::run_now();
            done
        }
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "unavailable", "message": "Google Tasks could not be reached right now." }))?
}

/// The officer's pick on a clash: their own value (sent to Google) or Google's (taken here, nothing sent).
#[cfg(feature = "prototype")]
#[tauri::command]
async fn tasks_resolve(id: i64, mine: bool) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(feature = "no-keychain")]
        {
            let _ = (id, mine);
            Err(tasks_not_built())
        }
        #[cfg(not(feature = "no-keychain"))]
        {
            let done = tasks_run(move |open, host| connectors::tasks::resolve(open, host, id, mine).map(|_| serde_json::json!({ "resolved": true })));
            rules::run_now();
            done
        }
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "unavailable", "message": "Google Tasks could not be reached right now." }))?
}

/// Deletes a linked to-do. `both` also deletes its Google task, which is the officer's own press on the three-way
/// ask (decision 0017 section 6.5); without it the to-do is dismissed here and unlinked, and Google keeps its task.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn task_delete(item: i64, both: bool) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        if !both {
            let done = open_store().and_then(|mut s| {
                // Only a to-do that is a Google task: any other is dismissed with the ordinary Dismiss.
                s.task_link_of(item).map_err(|e| e.to_string())?.ok_or("not a Google task")?;
                s.task_dismiss_unlinked(item, store::Via::Shell, "Deleted here, kept in Google Tasks", true, now_secs()).map_err(|e| e.to_string())
            });
            return done.map(|_| serde_json::json!({ "deleted": "here" })).map_err(|_| serde_json::json!({ "kind": "store", "message": "Could not delete that to-do." }));
        }
        #[cfg(feature = "no-keychain")]
        {
            Err(tasks_not_built())
        }
        #[cfg(not(feature = "no-keychain"))]
        {
            let done = tasks_run(move |open, host| {
                let id = connectors::tasks::request_delete(open, item, connectors::tasks::Asker::Officer, host.now())?;
                connectors::tasks::approve(open, host, id).map(|_| serde_json::json!({ "deleted": "both" }))
            });
            rules::run_now();
            done
        }
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "unavailable", "message": "Google Tasks could not be reached right now." }))?
}

/// Gives the assistant a task (#171). It waits: nothing runs until Start. No model and no network.
#[tauri::command]
async fn assistant_task_add(title: String, classification: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let key = assistant::typed_key(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH))?;
        let added = assistant::add_task(&mut open_store()?, &title, &classification, &key, now_secs());
        rules::run_now();
        added
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The officer's Start press on an assistant task (#171). This is the only place `StartedBy::Button` is named, so
/// the button is the only way a press starts a task (a schedule the officer confirmed has a store `Claim` instead,
/// decision 0023; both go through `assistant::begin`). It marks the task working and returns; the draft is made on a
/// thread of its own, and the canvas hears `items-changed` when the task ends. The only model call is the chat
/// service, with the task's own classification and no tools.
#[tauri::command]
async fn assistant_task_start(app: AppHandle, id: i64) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut store = open_store()?;
        let (title, classification) = assistant::begin(&mut store, id, store::StartedBy::Button, now_secs())?;
        std::thread::spawn(move || {
            #[cfg(feature = "prototype")]
            assistant::run(&mut store, prototype_service(), id, &title, &classification, now_secs());
            #[cfg(not(feature = "prototype"))]
            match chat::HttpService::from_env() {
                Ok(service) => assistant::run(&mut store, &service, id, &title, &classification, now_secs()),
                Err(e) => {
                    assistant::finish(&mut store, id, store::WorkEnd::Failed, None, Some(e.kind()), now_secs());
                }
            }
            let _ = app.emit("items-changed", ());
        });
        Ok(serde_json::json!({ "work": "working" }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The officer confirmed a schedule in chat: "every <weekday> at <time>, <title>" (#261, decision 0023). The
/// card they confirmed showed all of it. Nothing runs now: the first run is the next occurrence, and it counts as
/// the officer starting the task.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn schedule_add(title: String, classification: String, weekday: u32, minute: u32) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let id = open_store()?
            .assistant_schedule_add(&title, &classification, weekday, minute, &rules::LocalZone, now_secs())
            .map_err(|e| e.to_string())?;
        rules::run_now();
        Ok(serde_json::json!({ "added": id }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The schedules for Settings: when each runs, whether it is paused, who set it, the next and the last run.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn schedules_list() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let list = open_store()?.assistant_schedules(&rules::LocalZone, now_secs()).map_err(|e| e.to_string())?;
        Ok(serde_json::Value::Array(list))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Pauses or resumes a schedule, in one tap.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn schedule_pause(id: i64, paused: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        open_store()?.assistant_schedule_pause(id, paused, &rules::LocalZone, now_secs()).map_err(|e| e.to_string())?;
        rules::run_now();
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Deletes a schedule, in one tap.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn schedule_delete(id: i64) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        open_store()?.assistant_schedule_delete(id, now_secs()).map_err(|e| e.to_string())?;
        rules::run_now();
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Makes the drafts of scheduled runs (#261). Installed at launch, prototype build only. Each run goes through the
/// background gate, on a thread of its own, and the canvas reads the list again when it starts and when it ends.
#[cfg(feature = "prototype")]
fn install_scheduled_runner(app: AppHandle) {
    scheduled::set_runner(move |started| {
        let _ = app.emit("items-changed", ());
        for run in started {
            let app = app.clone();
            std::thread::spawn(move || {
                match open_store() {
                    Ok(mut store) => {
                        let gate = background::Gate::device(|| open_store().map_err(|_| ()));
                        scheduled::execute(&mut store, &gate, prototype_service(), &run, now_secs());
                    }
                    // The store would not open: the launch sweep ends the task next time, never run again.
                    Err(_) => {}
                }
                let _ = app.emit("items-changed", ());
            });
        }
    });
}

/// The draft an assistant task made. It stays in the app: this returns it to the canvas and nowhere else.
#[tauri::command]
async fn assistant_task_output(id: i64) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || open_store()?.task_output(id).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

/// The morning briefing for the main window's chat (#260), once per local day: `null` when it was already
/// handed out today. Deterministic, from the list alone; it calls no model and the page never sends it to one.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn briefing_take() -> Result<Option<serde_json::Value>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        // The rules first, as `items_list` does: a repeating to-do's item for today must exist before the
        // read, and last week's must have expired, or the briefing lists it as overdue and the day is claimed.
        rules::run_now();
        let taken = open_store()?.briefing_take(&rules::LocalZone, now_secs()).map_err(|e| e.to_string())?;
        Ok(taken.map(|b| briefing_json(&b)))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(feature = "prototype")]
fn briefing_json(b: &notify::Briefing) -> serde_json::Value {
    let lines = |v: &[notify::BriefingLine]| -> Vec<serde_json::Value> {
        v.iter().map(|l| serde_json::json!({ "item": l.item, "title": l.title, "reason": l.reason })).collect()
    };
    serde_json::json!({
        "dueToday": lines(&b.due_today),
        "overdue": lines(&b.overdue),
        "nothing": if b.is_empty() { Some(notify::NOTHING_DUE) } else { None },
    })
}

/// The Feed view's read: sources with any problem, today's count, the limit and each update's excerpt (#181).
#[cfg(feature = "prototype")]
#[tauri::command]
async fn feed_get() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| feed::view(&open_store()?, &rules::LocalZone, now_secs()))
        .await
        .map_err(|e| e.to_string())?
}

/// Follows a feed the user typed. The address is checked here and again before every fetch.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn feed_source_add(url: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || feed::source_add(&mut open_store()?, &url, now_secs()))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(feature = "prototype")]
#[tauri::command]
async fn feed_source_remove(id: i64) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || feed::source_remove(&mut open_store()?, id))
        .await
        .map_err(|e| e.to_string())?
}

/// Fetches the sources not yet fetched today, when the Feed opens. A second call while one runs returns
/// `{"busy":true}` at once. Nothing calls it at launch, on wake or on a timer (#181).
#[cfg(feature = "prototype")]
#[tauri::command]
async fn feed_refresh() -> Result<serde_json::Value, String> {
    static REFRESHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    tauri::async_runtime::spawn_blocking(|| {
        let get = feed::http_get(feed::GetterConfig::default());
        let done = feed::refresh(&open_store, &get, &rules::LocalZone, now_secs(), &REFRESHING);
        rules::run_now();
        done
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Opens an update's article in the browser by its id, then accepts and marks it done. The page sends no
/// address: the link is read from the store and checked again (#181).
#[cfg(feature = "prototype")]
#[tauri::command]
async fn item_open(id: i64) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let opened = feed::open_item(&mut open_store()?, id, &feed::open_in_browser, now_secs());
        if opened.is_ok() {
            usage::Tally::device().note(usage::Event::ItemActed);
        }
        rules::run_now();
        opened
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The officer's notification settings (#166).
#[tauri::command]
async fn notify_settings_get() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let settings = open_store()?.notify_settings().map_err(|e| e.to_string())?;
        Ok(settings_json(&settings))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn settings_json(s: &notify::NotifySettings) -> serde_json::Value {
    serde_json::json!({
        "hide_names": s.hide_names,
        "quiet_from": s.quiet_hours.map(|q| q.start),
        "quiet_to": s.quiet_hours.map(|q| q.end),
    })
}

/// Saves the settings and runs the plan again, so the OS holds the new text and times. Quiet hours are
/// minutes after midnight; both or neither.
#[tauri::command]
async fn notify_settings_set(hide_names: bool, quiet_from: Option<u32>, quiet_to: Option<u32>) -> Result<serde_json::Value, String> {
    let quiet_hours = match (quiet_from, quiet_to) {
        (Some(start), Some(end)) if start < 24 * 60 && end < 24 * 60 => Some(notify::QuietHours { start, end }),
        (None, None) => None,
        _ => return Err("quiet hours need a start and an end".into()),
    };
    tauri::async_runtime::spawn_blocking(move || {
        let settings = notify::NotifySettings { hide_names, quiet_hours };
        open_store()?.set_notify_settings(&settings).map_err(|e| e.to_string())?;
        rules::run_now();
        Ok(settings_json(&settings))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The connections view plus the limits on background model calls (#175): whether background work is stopped
/// ("Pause all" is the one switch), the daily cap, today's count and when extraction waits until.
#[cfg(feature = "prototype")]
fn connections_with_limits(store: &store::Store) -> Result<serde_json::Value, String> {
    let mut view = store.connections_view_json().map_err(|e| e.to_string())?;
    view["background"] = store.background_view_json(now_secs(), store::DAILY_SYNC_CAP).map_err(|e| e.to_string())?;
    Ok(view)
}

/// The connections for Settings (#173): address, label, access in plain words, last sync. No token.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn connections_view() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| connections_with_limits(&open_store()?))
        .await
        .map_err(|e| e.to_string())?
}

/// The error the page reads: a kind to branch on and plain words to show, never a provider's reply.
#[cfg(feature = "prototype")]
fn connect_error(e: connectors::ConnectError) -> serde_json::Value {
    serde_json::json!({ "kind": e.kind(), "message": e.to_string() })
}

/// Connects an account: asks for the OAuth client in a native prompt, then signs in through the system
/// browser. A work account is stored off. Blocks until the sign-in ends, up to five minutes.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn connection_add(label: String, mail: Option<bool>, calendar: Option<bool>, tasks: Option<bool>) -> Result<serde_json::Value, serde_json::Value> {
    let label = store::Label::parse(&label).ok_or_else(|| serde_json::json!({ "kind": "bad_label", "message": "Choose personal or work." }))?;
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(feature = "no-keychain")]
        {
            let _ = (label, mail, calendar, tasks);
            Err(serde_json::json!({ "kind": "not_built", "message": "This build has no Google sign-in." }))
        }
        #[cfg(not(feature = "no-keychain"))]
        {
            let client = connectors::native::ask_client().ok_or_else(|| connect_error(connectors::ConnectError::Cancelled))?;
            let mut store = open_store().map_err(|_| connect_error(connectors::ConnectError::Store))?;
            // Mail and the calendar are asked for only when the user turned them on for this account (decision
            // 0017 section 4). The page sends two booleans; the scope strings are fixed in `connectors`.
            let scopes = connectors::sign_in_scopes(mail == Some(true), calendar == Some(true), tasks == Some(true));
            let got = connectors::sign_in_with(
                &mut store,
                &connectors::vault::KeychainVault::google(),
                &connectors::Endpoints::google(),
                &client,
                label,
                scopes,
                &connectors::native::open_in_browser,
                connectors::oauth::SIGN_IN_DEADLINE,
                now_secs(),
            )
            .map_err(connect_error)?;
            Ok(serde_json::json!({ "enabled": got.enabled }))
        }
    })
    .await
    .map_err(|_| connect_error(connectors::ConnectError::Store))?
}

/// What the mail follow-up sync needs, made once: the relay (which holds the only path to a token), the
/// gate every background model call passes, and a process of its own, so a sync never holds up a chat.
#[cfg(all(feature = "prototype", not(feature = "no-keychain")))]
struct MailRuntime {
    relay: &'static connectors::relay::Relay,
    gate: background::Gate,
    service: service::StdioService,
}

/// The one relay every Google read goes through: it holds the only path to a token and the address-hash key.
/// Mail and the calendar share it, so a token is refreshed once.
#[cfg(all(feature = "prototype", not(feature = "no-keychain")))]
fn google_relay() -> Option<&'static connectors::relay::Relay> {
    use connectors::relay::{HashKey, Relay, UreqTransport, VaultTokens};
    static RELAY: std::sync::OnceLock<Option<Relay>> = std::sync::OnceLock::new();
    RELAY
        .get_or_init(|| {
            let tokens = VaultTokens::new(std::sync::Arc::new(connectors::vault::KeychainVault::google()), connectors::Endpoints::google());
            let allowed = Box::new(|id: &str| open_store().map(|s| s.may_sync(id)).unwrap_or(false));
            Some(Relay::new(Box::new(UreqTransport::https()), Box::new(tokens), allowed).with_hash_key(HashKey::from_keychain().ok()?))
        })
        .as_ref()
}

#[cfg(all(feature = "prototype", not(feature = "no-keychain")))]
fn mail_runtime() -> Result<&'static MailRuntime, connectors::gmail::MailError> {
    static RUNTIME: std::sync::OnceLock<Option<MailRuntime>> = std::sync::OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            let relay = google_relay()?;
            Some(MailRuntime { relay, gate: background::Gate::device(|| open_store().map_err(|_| ())), service: service::StdioService::prototype() })
        })
        .as_ref()
        .ok_or(connectors::gmail::MailError::Unavailable)
}

#[cfg(all(feature = "prototype", not(feature = "no-keychain")))]
fn mail_error(e: connectors::gmail::MailError) -> serde_json::Value {
    use connectors::gmail::MailError as E;
    let message = match e {
        E::Off => "Mail is off for this account.",
        E::NoMailAccess => "This account was connected without mail. Disconnect it and connect it again with mail turned on.",
        E::Busy => "Mail is already being checked.",
        E::NoPreview => "There is nothing waiting to be confirmed.",
        E::Unavailable => "Mail could not be checked right now.",
        E::BadReply => "Mail could not be checked right now.",
        E::Store => "Mail could not be saved.",
    };
    serde_json::json!({ "kind": e.kind(), "message": message })
}

/// Checks one account's mail for follow-ups now (a manual refresh, which always runs). Before the first model
/// call for the account it returns the exact text it would send, and sends nothing until `gmail_confirm`.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn gmail_refresh(id: String) -> Result<serde_json::Value, serde_json::Value> {
    mail_command(id, false).await
}

/// The user's yes to the preview. Sends only the text that was shown.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn gmail_confirm(id: String) -> Result<serde_json::Value, serde_json::Value> {
    mail_command(id, true).await
}

/// The user closed the preview without confirming. Nothing was sent, and nothing is kept.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn gmail_cancel(id: String) -> Result<(), String> {
    #[cfg(not(feature = "no-keychain"))]
    connectors::gmail::drop_preview(&id);
    #[cfg(feature = "no-keychain")]
    let _ = id;
    Ok(())
}

#[cfg(feature = "prototype")]
async fn mail_command(id: String, confirm: bool) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(feature = "no-keychain")]
        {
            let _ = (id, confirm);
            Err(serde_json::json!({ "kind": "not_built", "message": "This build has no Google sign-in." }))
        }
        #[cfg(not(feature = "no-keychain"))]
        {
            use connectors::gmail::{self, Host, MailError};
            let rt = mail_runtime().map_err(mail_error)?;
            let open = || open_store().map_err(|_| MailError::Store);
            let host = Host { relay: &rt.relay, gate: &rt.gate, now: &now_secs };
            let zone = gmail::local();
            let done = if confirm { gmail::confirm(&open, &rt.service, &host, &id, &zone) } else { gmail::sync(&open, &rt.service, &host, &id, true, &zone) };
            done.map(|o| o.to_json()).map_err(mail_error)
        }
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "unavailable", "message": "Mail could not be checked right now." }))?
}

/// Reads one account's calendar for the next two days now. A manual refresh always runs; the page's own
/// refresh when it opens (`manual: false`) is skipped within five minutes of the last. No model is called.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn calendar_refresh(id: String, manual: Option<bool>) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(feature = "no-keychain")]
        {
            let _ = (id, manual);
            Err(serde_json::json!({ "kind": "not_built", "message": "This build has no Google sign-in." }))
        }
        #[cfg(not(feature = "no-keychain"))]
        {
            use connectors::calendar::{self, CalendarError as E};
            let fail = |e: E| {
                let message = match e {
                    E::Off => "The calendar is off for this account.",
                    E::NoCalendarAccess => "This account was connected without the calendar. Disconnect it and connect it again with the calendar turned on.",
                    E::Busy => "The calendar is already being checked.",
                    E::Unavailable => "The calendar could not be checked right now.",
                    E::Store => "The calendar could not be saved.",
                };
                serde_json::json!({ "kind": e.kind(), "message": message })
            };
            let relay = google_relay().ok_or_else(|| fail(E::Unavailable))?;
            let open = || open_store().map_err(|_| E::Store);
            let host = calendar::Host { relay, now: &now_secs };
            calendar::sync(&open, &host, &id, manual != Some(false)).map(|o| o.to_json()).map_err(fail)
        }
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "unavailable", "message": "The calendar could not be checked right now." }))?
}

/// The meetings in the next two days with the open items beside them: `[{start, end, title, related: [{id, title}]}]`.
/// Read from the store; nothing is fetched and no model is called.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn calendar_meetings() -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let now = now_secs();
        let meetings = open_store()?.calendar_meetings(now, now + store::CALENDAR_WINDOW_SECS).map_err(|e| e.to_string())?;
        Ok(serde_json::Value::Array(
            meetings
                .iter()
                .map(|m| {
                    serde_json::json!({
                        "start": m.start, "end": m.end, "title": m.title,
                        "related": m.related.iter().map(|r| serde_json::json!({ "id": r.item, "title": r.title })).collect::<Vec<_>>(),
                    })
                })
                .collect(),
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// What the meeting-notes sync needs, made once: the gate every background model call passes and a process of
/// its own. It holds no token: the one source built is made-up notes (decision 0023).
#[cfg(feature = "prototype")]
struct NotesRuntime {
    gate: background::Gate,
    service: service::StdioService,
}

#[cfg(feature = "prototype")]
fn notes_runtime() -> &'static NotesRuntime {
    static RUNTIME: std::sync::OnceLock<NotesRuntime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| NotesRuntime { gate: background::Gate::device(|| open_store().map_err(|_| ())), service: service::StdioService::prototype() })
}

#[cfg(feature = "prototype")]
fn notes_error(e: connectors::meeting_notes::NotesError) -> serde_json::Value {
    use connectors::meeting_notes::NotesError as E;
    let message = match e {
        E::Off => "Meeting notes are off for this source.",
        E::Busy => "Notes are already being checked.",
        E::NoPreview => "There is nothing waiting to be confirmed.",
        E::Unavailable | E::BadReply => "Notes could not be checked right now.",
        E::Store => "Notes could not be saved.",
    };
    serde_json::json!({ "kind": e.kind(), "message": message })
}

/// Connects a meeting-notes source for the user's own address (#262). Made-up notes only. A work label or a
/// work or school address is refused, with a record, and nothing is stored.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn notes_connect(address: String, label: String) -> Result<serde_json::Value, serde_json::Value> {
    let label = store::Label::parse(&label).ok_or_else(|| serde_json::json!({ "kind": "bad_label", "message": "Choose personal or work." }))?;
    tauri::async_runtime::spawn_blocking(move || {
        {
            let mut store = open_store().map_err(|_| serde_json::json!({ "kind": "store", "message": "The source could not be saved." }))?;
            connectors::meeting_notes::connect(&mut store, &address, label, now_secs())
                .map(|_| serde_json::json!({ "enabled": true }))
                .map_err(|e| serde_json::json!({ "kind": e.kind(), "message": e.to_string() }))
        }
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "store", "message": "The source could not be saved." }))?
}

/// Checks one notes source for to-dos now (a manual refresh, which always runs). Before the first model call
/// for it, it returns the exact text it would send, and sends nothing until `notes_confirm`.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn notes_refresh(id: String) -> Result<serde_json::Value, serde_json::Value> {
    notes_command(id, false).await
}

/// The user's yes to the preview. Sends only the text that was shown.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn notes_confirm(id: String) -> Result<serde_json::Value, serde_json::Value> {
    notes_command(id, true).await
}

/// The user closed the preview without confirming. Nothing was sent, and nothing is kept.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn notes_cancel(id: String) -> Result<(), String> {
    connectors::meeting_notes::drop_preview(&id);
    Ok(())
}

#[cfg(feature = "prototype")]
async fn notes_command(id: String, confirm: bool) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        {
            use connectors::meeting_notes::{self, MadeUpNotes, NotesError};
            let rt = notes_runtime();
            let open = || open_store().map_err(|_| NotesError::Store);
            let source = MadeUpNotes::new(now_secs());
            let zone = rules::LocalZone;
            let done = if confirm {
                meeting_notes::confirm(&open, &rt.service, &source, &rt.gate, &now_secs, &id, &zone)
            } else {
                meeting_notes::sync(&open, &rt.service, &source, &rt.gate, &now_secs, &id, true, &zone)
            };
            done.map(|o| o.to_json()).map_err(notes_error)
        }
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "unavailable", "message": "Notes could not be checked right now." }))?
}

/// Pause or resume every connection. Returns the new view.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn connections_pause(paused: bool) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut store = open_store()?;
        store.set_paused(paused, now_secs()).map_err(|e| e.to_string())?;
        connections_with_limits(&store)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Disconnects an account and deletes what came from it. `revoked: false` means Google could not be reached,
/// and the page says where to remove access by hand.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn connection_remove(id: String) -> Result<serde_json::Value, serde_json::Value> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut store = open_store().map_err(|_| connect_error(connectors::ConnectError::Store))?;
        // A notes source holds no token, so there is nothing to revoke: it only deletes what came from it.
        if store.connection(&id).ok().flatten().is_some_and(|c| c.provider == "notes") {
            let deleted = connectors::meeting_notes::disconnect(&mut store, &id, now_secs()).map_err(|e| serde_json::json!({ "kind": e.kind(), "message": e.to_string() }))?;
            rules::run_now();
            return Ok(serde_json::json!({ "deleted": deleted, "revoked": serde_json::Value::Null }));
        }
        // A no-keychain build holds no Google token, so there is nothing to revoke.
        #[cfg(feature = "no-keychain")]
        let done = store
            .remove_connection(&id, false, now_secs())
            .map(|items| connectors::Disconnected { items, revoked: false })
            .map_err(|_| connectors::ConnectError::Store);
        #[cfg(not(feature = "no-keychain"))]
        let done = connectors::disconnect(&mut store, &connectors::vault::KeychainVault::google(), &connectors::Endpoints::google(), &id, now_secs());
        // A preview of this account's mail that was on screen goes too.
        #[cfg(not(feature = "no-keychain"))]
        connectors::gmail::drop_preview(&id);
        let done = done.map_err(connect_error)?;
        // The items' pending and delivered banners go with them.
        rules::run_now();
        Ok(serde_json::json!({ "deleted": done.items, "revoked": done.revoked }))
    })
    .await
    .map_err(|_| connect_error(connectors::ConnectError::Store))?
}

/// Whether the OS lets this app notify: `on`, `off`, `not asked`, or `no bundle` when it runs outside an
/// app bundle.
#[tauri::command]
async fn notify_status() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| notify::status()).await.map_err(|e| e.to_string())
}

/// Makes an open to-do of the officer's repeat, `weekly` or `monthly` (#164).
#[tauri::command]
async fn todo_repeat(id: i64, every: String) -> Result<(), String> {
    let every = rules::Every::parse(&every).ok_or("not a repeat")?;
    tauri::async_runtime::spawn_blocking(move || {
        open_store()?.set_schedule(id, every, &rules::LocalZone, now_secs()).map_err(|e| e.to_string())?;
        rules::run_now();
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The officer confirmed a "make it repeat" idea card, `weekly` or `monthly` (#182). The idea's to-do
/// becomes a series and the card closes in one step; nothing repeats until this is called.
#[tauri::command]
async fn idea_repeat(id: i64, every: String) -> Result<(), String> {
    let every = rules::Every::parse(&every).ok_or("not a repeat")?;
    tauri::async_runtime::spawn_blocking(move || {
        open_store()?.accept_repeat_idea(id, every, &rules::LocalZone, now_secs()).map_err(|e| e.to_string())?;
        rules::run_now();
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The one gate and the one background process that every press that asks a model shares (ideas, #183, and
/// dashboards, #184). The gate counts every call against the day's cap and the stop switch; the process takes
/// one request at a time.
#[cfg(feature = "prototype")]
fn background_runtime() -> &'static (background::Gate, service::StdioService) {
    static RUNTIME: std::sync::OnceLock<(background::Gate, service::StdioService)> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| (background::Gate::device(|| open_store().map_err(|_| ())), service::StdioService::prototype()))
}

/// The officer pressed "Look for ideas" (#183): one model call, through the gate, over their open to-dos that
/// may be sent. What comes back is checked by code and written as proposed cards that never notify. A process
/// of its own, so this never holds up a chat. The error is plain words for the page.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn ideas_ask() -> Result<serde_json::Value, serde_json::Value> {
    use idea_ask::{ask, AskError, IdeasHost};
    tauri::async_runtime::spawn_blocking(|| {
        let (gate, service) = background_runtime();
        let open = || open_store().map_err(|_| AskError::Store);
        let host = IdeasHost::new(gate, &now_secs);
        let asked = ask(&open, service, &host, now_secs());
        if asked.as_ref().is_ok_and(|a| a.made > 0) {
            rules::run_now();
        }
        asked.map(|a| a.to_json()).map_err(|e| {
            let message = match e {
                AskError::Busy => "Already looking for ideas.",
                _ => "Could not look for ideas just now.",
            };
            serde_json::json!({ "kind": e.kind(), "message": message })
        })
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "unavailable", "message": "Could not look for ideas just now." }))?
}

/// The officer asked for a dashboard in plain words (#184): one model call, through the gate, sent the request and
/// nothing else. A view made only of known parts is saved; it is drawn later from local data with no model. The
/// error is plain words for the page.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn dashboard_ask(request: String) -> Result<serde_json::Value, serde_json::Value> {
    use dashboard_ask::{ask, AskError};
    use idea_ask::IdeasHost;
    tauri::async_runtime::spawn_blocking(move || {
        let (gate, service) = background_runtime();
        let open = || open_store().map_err(|_| AskError::Store);
        let host = IdeasHost::new(gate, &now_secs);
        ask(&open, service, &host, &request, now_secs()).map(|a| a.to_json()).map_err(|e| {
            let message = match e {
                AskError::Busy => "Already making a view.",
                AskError::Request => "Describe the view in one short line of plain words.",
                AskError::Full => "You have as many saved views as fit. Delete one first.",
                _ => "Could not make a view just now.",
            };
            serde_json::json!({ "kind": e.kind(), "message": message })
        })
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "unavailable", "message": "Could not make a view just now." }))?
}

/// The saved views, newest first. Titles go to the canvas only.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn dashboards_list() -> Result<Vec<serde_json::Value>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let store = open_store()?;
        let saved = store.dashboards().map_err(|e| e.to_string())?;
        Ok(saved.into_iter().map(|v| serde_json::json!({ "id": v.id, "title": v.title, "created_at": v.created_at })).collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Draws one saved view from local data. No model is asked, so this works as it does offline.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn dashboard_show(id: i64) -> Result<serde_json::Value, serde_json::Value> {
    use store::Drawn;
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_store().map_err(|_| serde_json::json!({ "kind": "store", "message": "Could not read your views." }))?;
        match store.draw_dashboard(id, now_secs()) {
            Ok(Drawn::Ready { title, widgets }) => Ok(serde_json::json!({ "title": title, "widgets": widgets })),
            Ok(Drawn::Missing) => Err(serde_json::json!({ "kind": "missing", "message": "That view is gone." })),
            Ok(Drawn::Unreadable) => Err(serde_json::json!({ "kind": "unreadable", "message": "That view cannot be drawn. Delete it and ask again." })),
            Err(_) => Err(serde_json::json!({ "kind": "store", "message": "Could not read your views." })),
        }
    })
    .await
    .map_err(|_| serde_json::json!({ "kind": "store", "message": "Could not read your views." }))?
}

/// Forgets a saved view.
#[cfg(feature = "prototype")]
#[tauri::command]
async fn dashboard_delete(id: i64) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || open_store()?.delete_dashboard(id).map_err(|e| e.to_string())).await.map_err(|e| e.to_string())?
}

/// The series the officer has muted. Titles go to the canvas only.
#[tauri::command]
async fn rules_muted() -> Result<Vec<serde_json::Value>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let muted = open_store()?.muted_rules().map_err(|e| e.to_string())?;
        Ok(muted
            .iter()
            .map(|m| serde_json::json!({ "rule": m.rule, "subject": m.subject, "title": m.title, "every": m.every.as_str() }))
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Unmutes a series, from the list's Undo or the settings tab.
#[tauri::command]
async fn rule_unmute(rule: String, subject: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        open_store()?.unmute(&rule, &subject, &rules::LocalZone, now_secs()).map_err(|e| e.to_string())?;
        rules::run_now();
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The other TD 2B events (a run ends, a list-run row changes, a task is saved) run the rules on a thread
/// of their own, so the caller never waits on them.
fn rules_soon() {
    std::thread::spawn(rules::run_now);
}

/// Starts the executor on demand, pings it, returns its version, and lets it exit.
#[tauri::command]
async fn ping_executor() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| executor::ping(&executor::executor_path()))
        .await
        .map_err(|e| e.to_string())?
}


const REVIEW: &str = "review";

/// What is in progress on screen. Memory only.
#[derive(Default)]
struct Session {
    /// The recorder run, or the draft it left for review.
    recording: std::sync::Arc<Mutex<recording::Phase>>,
    approval: Mutex<Option<PendingApproval>>,
    /// The replay on screen, or the last one's report.
    run: Mutex<Option<progress::ActiveRun>>,
    /// The one list run going now, if any.
    listrun: Mutex<Option<ActiveListRun>>,
    /// What went wrong with a list run, for the screen: (run, why).
    listrun_error: Mutex<Option<(String, String)>>,
    /// The pending to-do card of the prototype's main window. Memory only (decision 0018).
    #[cfg(feature = "prototype")]
    card: card::CardSlot,
    /// The quick-capture panel's draft, and the lines it handed to the main window's chat. Memory only (#255).
    #[cfg(feature = "prototype")]
    quick: quick::DraftSlot,
    #[cfg(feature = "prototype")]
    chat_line: quick::LineSlot,
}

/// A list run going on a background thread. The stop flag is read between rows.
struct ActiveListRun {
    run: String,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// Set when the officer asks to end the run: the thread records the end when it finishes its row.
    end_by: std::sync::Arc<Mutex<Option<String>>>,
}

/// The card on screen and where the officer's answer goes. One at a time: a run asks one question at a time.
struct PendingApproval {
    card: serde_json::Value,
    answer: std::sync::mpsc::Sender<bool>,
    /// The window asking. A window closing late must not answer for the next card.
    label: String,
}

fn open_approval_window(app: &AppHandle, label: &str) {
    let built = WebviewWindowBuilder::new(app, label, WebviewUrl::App("approval.html".into()))
        .title("Approval needed")
        .inner_size(620.0, 640.0)
        .always_on_top(true)
        .center()
        .build();
    let Ok(w) = built else {
        // No card could be shown, so the question is a no and the run stops rather than hangs.
        answer_approval(app, Some(label), false);
        return;
    };
    {
        // Closing the window without answering is a no. The question was never approved.
        let handle = app.clone();
        let mine = label.to_string();
        w.on_window_event(move |e| {
            if let WindowEvent::Destroyed = e {
                answer_approval(&handle, Some(&mine), false);
            }
        });
    }
}

/// Delivers the officer's decision to the waiting run. A second answer finds nothing waiting.
fn answer_approval(app: &AppHandle, from: Option<&str>, approved: bool) {
    let pending = app.state::<Session>().approval.lock().ok().and_then(|mut p| {
        if from.is_some_and(|l| p.as_ref().is_some_and(|q| q.label != l)) {
            return None;
        }
        p.take()
    });
    if let Some(p) = pending {
        let _ = p.answer.send(approved);
    }
}

/// The card the officer is being asked about, or nothing.
#[tauri::command]
fn approval_current(session: tauri::State<Session>, window: tauri::WebviewWindow) -> Option<serde_json::Value> {
    session
        .approval
        .lock()
        .ok()
        .and_then(|p| p.as_ref().filter(|p| p.label == window.label()).map(|p| p.card.clone()))
}

/// Only an explicit approve passes `true`. The window closes either way.
#[tauri::command]
fn approval_answer(app: AppHandle, window: tauri::WebviewWindow, approved: bool) {
    // The answer counts only from the window that holds the pending card.
    answer_approval(&app, Some(window.label()), approved);
    let _ = window.close();
}

/// Shows the approval card and waits for the officer. No timeout: waiting is not consent. A closed window or
/// a dropped sender is a no.
fn ask_officer(app: &AppHandle, card: &serde_json::Value) -> bool {
    if run_ui::stop_asked(app) {
        return false;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let label = format!(
        "approval-{:x}",
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
    );
    if let Ok(mut p) = app.state::<Session>().approval.lock() {
        *p = Some(PendingApproval { card: card.clone(), answer: tx, label: label.clone() });
    }
    // A card is never put up for a run the officer has stopped; one stopped while it is up is a no.
    if run_ui::stop_asked(app) {
        answer_approval(app, Some(&label), false);
    } else {
        open_approval_window(app, &label);
    }
    rx.recv().unwrap_or(false)
}

/// Runs a saved task through the executor. The officer is asked before every step that may commit; every
/// decision and the run's start and end are appended to the audit chain. Inputs stay in memory.
/// Returns the executor's report: outcome, completed and not-run step ids.
/// An error says whether the executor already had the task, so the chat never says "did not run" about
/// a run that may have acted (#148).
#[tauri::command]
async fn replay_start(
    app: AppHandle,
    task_id: String,
    version: i64,
    inputs: serde_json::Value,
    officer: String,
    pid: Option<i64>,
) -> Result<serde_json::Value, serde_json::Value> {
    if !approval::valid_officer(&officer) {
        return Err(replay_error("the officer's name is needed", false));
    }
    let started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let has_started = started.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // The list run and a single replay share the approval card and the progress window: one at a time.
        if app.state::<Session>().listrun.lock().map_err(|_| "busy")?.is_some() {
            return Err("a list run is going; wait for it to end".to_string());
        }
        let mut store = open_store()?;
        let body = store
            .task_body(&task_id, version)
            .map_err(|e| e.to_string())?
            .ok_or("no such task version")?;
        let task: serde_json::Value = serde_json::from_str(&body).map_err(|_| "the saved task is not readable")?;
        // Never start with an input missing: nothing is defaulted or guessed (#32). Names only in the error.
        let missing = router::missing_inputs(&task, &inputs);
        if !missing.is_empty() {
            return Err(format!("missing input: {}", missing.join(", ")));
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let run = format!("run_{nanos:x}");
        // The progress view, its Pause and Stop, and the stop shortcut, for as long as the run lasts.
        let guard = run_ui::begin(&app, progress::Progress::new(&run, &task))?;
        if let Err(e) = store.start_run(&run, &task_id, version, "shell", now_secs()) {
            let e = e.to_string();
            guard.finish(&app, &Err(e.clone()));
            return Err(e);
        }
        let ctx = approval::RunContext { officer, task_ref: format!("{task_id}@{version}"), run: run.clone(), item: None };
        let mut on_start = |h| {
            started.store(true, std::sync::atomic::Ordering::SeqCst);
            run_ui::attach(&app, h)
        };
        let mut on_progress = |p: &serde_json::Value| run_ui::on_progress(&app, p);
        let mut hooks = approval::Hooks { on_start: &mut on_start, on_progress: &mut on_progress, stop_grace: progress::STOP_GRACE };
        let result = usage::counted_replay(&usage::Tally::device(), &executor::executor_path(), &mut store, &ctx, &task, &inputs, pid, &mut |card| {
            // A card is never put up for a run the officer has stopped.
            if run_ui::stop_asked(&app) {
                return false;
            }
            let (tx, rx) = std::sync::mpsc::channel();
            let label = format!("approval-{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
            if let Ok(mut p) = app.state::<Session>().approval.lock() {
                *p = Some(PendingApproval { card: card.clone(), answer: tx, label: label.clone() });
            }
            // Checked again now the card is pending: a stop from here on answers it, and one just before is seen here.
            if run_ui::stop_asked(&app) {
                answer_approval(&app, Some(&label), false);
            } else {
                open_approval_window(&app, &label);
            }
            // No timeout: waiting is not consent. A closed window or a dropped sender is a no.
            rx.recv().unwrap_or(false)
        }, &mut hooks, &mut approval::NoObserver);
        guard.finish(&app, &result);
        let status = match &result {
            Ok(r) if r["outcome"] == "finished" => "finished",
            Ok(r) if r["outcome"] == "refused" => "refused",
            _ => "stopped",
        };
        let _ = store.finish_run(&run, status);
        rules_soon();
        // Remember which steps passed, and flag the version if a step that used to pass diverged (#42).
        // A failure to record is shown with the result, not dropped.
        let mut result = result;
        if let Ok(report) = &mut result {
            if let Some(note) = verification::record_or_note(&mut store, &task_id, version, report, now_secs()) {
                report["verification_note"] = serde_json::json!(note);
            }
        }
        result
    })
    .await
    // A panic could have been after the start, so it counts as started.
    .map_err(|e| replay_error(&e.to_string(), true))?
    .map_err(|e| replay_error(&e, has_started.load(std::sync::atomic::Ordering::SeqCst)))
}

/// What `replay_start` fails with. `chat.js` reads both fields.
fn replay_error(message: &str, started: bool) -> serde_json::Value {
    serde_json::json!({ "message": message, "started": started })
}

/// The saved tasks and the inputs each needs from the officer, for routing a request in the canvas (#32).
#[tauri::command]
async fn task_catalog() -> Result<Vec<serde_json::Value>, String> {
    tauri::async_runtime::spawn_blocking(|| router::catalog(&open_store()?))
        .await
        .map_err(|e| e.to_string())?
}

/// Verifies the whole audit trail with `executor-macos verify-audit`. Ok says the trail is intact;
/// Err names the sequence number where it breaks.
#[tauri::command]
async fn audit_verify() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let export = open_store()?.export_audit().map_err(|e| e.to_string())?;
        executor::verify_audit(&executor::executor_path(), &export)
    })
    .await
    .map_err(|e| e.to_string())?
}

const TASK: &str = "task";

fn open_task_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(TASK) {
        let _ = w.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(app, TASK, WebviewUrl::App("task.html".into()))
        .title("Task notes")
        .inner_size(760.0, 680.0)
        .center()
        .build();
}

/// A saved task's steps and the notes beside them (#44). Notes may hold personal data: they go to
/// this window only, and nothing here logs them.
#[tauri::command]
async fn task_detail(task_id: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_store()?;
        notes::detail(&store, &notes::LocalNotes(&store), &task_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn task_note_add(task_id: String, author: String, body: String) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use notes::NoteBackend;
        let store = open_store()?;
        let backend = notes::LocalNotes(&store);
        backend.add(&task_id, &author, &body, now_secs())?;
        notes::detail(&store, &backend, &task_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn task_note_remove(task_id: String, note_id: i64) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        use notes::NoteBackend;
        let store = open_store()?;
        let backend = notes::LocalNotes(&store);
        backend.remove(&task_id, note_id)?;
        notes::detail(&store, &backend, &task_id)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn open_review_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(REVIEW) {
        let _ = w.unminimize(); // focusing alone leaves a minimised window where it is
        let _ = w.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(app, REVIEW, WebviewUrl::App("review.html".into()))
        .title("Review recording")
        .inner_size(760.0, 680.0)
        .center()
        .build();
}

/// A finished recording: the draft, or why there is none, on screen and in front. The officer
/// stopped it from the recorded app, and a window left over from an earlier recording is redrawn.
fn show_review(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(REVIEW) {
        let _ = w.eval("window.location.reload()");
    }
    open_review_window(app);
    if let Some(w) = app.get_webview_window(REVIEW) {
        let _ = w.set_focus();
    }
}

fn close_review_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(REVIEW) {
        let _ = w.close();
    }
}

fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn open_store() -> Result<store::Store, String> {
    let path = store::default_path().ok_or("no home folder")?;
    store::Store::open(&path, &store::app_key()).map_err(|e| e.to_string())
}

#[tauri::command]
fn record_start(app: AppHandle, app_bundle: String) -> Result<(), String> {
    let phase = app.state::<Session>().recording.clone();
    let dir = recording::drafts_dir().ok_or("no home folder")?;
    let handle = app.clone();
    // The heartbeat is written on the main thread, so a hung event loop stops it.
    let main = app.clone();
    let on_main: recording::OnMain = std::sync::Arc::new(move |f| {
        let _ = main.run_on_main_thread(f);
    });
    let started = recording::begin(&phase, &executor::executor_path(), &app_bundle, &dir, on_main, move || {
        show_review(&handle);
    });
    // Refused for a draft still under review: bring it back, in case its window was closed.
    if started.is_err() && phase.lock().is_ok_and(|p| matches!(*p, recording::Phase::Review(_))) {
        open_review_window(&app);
    }
    started
}

/// Stop from the shell. The recorder turns the tap off, writes the file and exits, and the review
/// opens as it does for Stop recording in the REC menu.
#[tauri::command]
async fn record_stop(app: AppHandle) -> Result<(), String> {
    let stopper = match &*app.state::<Session>().recording.lock().map_err(|_| "busy")? {
        recording::Phase::Recording(r) => r.stopper(),
        _ => return Err("not recording".into()),
    };
    tauri::async_runtime::spawn_blocking(move || stopper.stop())
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn review_view(session: tauri::State<Session>) -> Result<serde_json::Value, String> {
    match &*session.recording.lock().map_err(|_| "busy")? {
        recording::Phase::Review(d) => Ok(d.view()),
        recording::Phase::Failed(why) => Err(why.clone()),
        _ => Err("nothing to review".into()),
    }
}

#[tauri::command]
fn review_edit(session: tauri::State<Session>, edit: serde_json::Value) -> Result<serde_json::Value, String> {
    let mut phase = session.recording.lock().map_err(|_| "busy")?;
    let recording::Phase::Review(draft) = &mut *phase else {
        return Err("nothing to review".into());
    };
    draft.apply(&edit)?;
    Ok(draft.view())
}

#[tauri::command]
fn review_save(app: AppHandle, author: String) -> Result<serde_json::Value, String> {
    let session = app.state::<Session>();
    let mut phase = session.recording.lock().map_err(|_| "busy")?;
    let recording::Phase::Review(draft) = &*phase else {
        return Err("nothing to review".into());
    };
    // The draft stays under review unless the save works, so a failure loses no edits.
    let (id, version) =
        open_store().and_then(|mut store| draft.clone_for_retry().save(&mut store, &author, now_secs()))?;
    *phase = recording::Phase::Idle;
    drop(phase);
    close_review_window(&app);
    rules_soon();
    Ok(serde_json::json!({ "id": id, "version": version }))
}

#[tauri::command]
fn review_discard(app: AppHandle) {
    if let Ok(mut phase) = app.state::<Session>().recording.lock() {
        match std::mem::take(&mut *phase) {
            recording::Phase::Review(d) => d.discard(),
            // A run in progress is not discarded from here.
            other => *phase = other,
        }
    }
    close_review_window(&app);
}

// MARK: list runs (#33)

const LISTRUN: &str = "listrun";

fn open_listrun_window(app: &AppHandle) {
    if let Some(w) = app.get_webview_window(LISTRUN) {
        let _ = w.set_focus();
        return;
    }
    let _ = WebviewWindowBuilder::new(app, LISTRUN, WebviewUrl::App("listrun.html".into()))
        .title("Run a task over a spreadsheet")
        .inner_size(760.0, 700.0)
        .center()
        .build();
}

fn saved_task(store: &store::Store, task_id: &str, version: i64) -> Result<serde_json::Value, String> {
    let body = store.task_body(task_id, version).map_err(|e| e.to_string())?.ok_or("no such task version")?;
    serde_json::from_str(&body).map_err(|_| "the saved task is not readable".to_string())
}

/// Reads the file on this machine and says what it holds: column names, a row count and the numbers of identical
/// rows, never a data cell. Until the officer says the first row is a header, no cell is shown as a name: the
/// columns are numbered.
#[tauri::command]
async fn listrun_preview(path: String, task_id: String, version: i64, header: bool) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_store()?;
        let task = saved_task(&store, &task_id, version)?;
        let (file, bytes) = csv::read_file(std::path::Path::new(&path), header)?;
        Ok(csv::preview(&file, &bytes, &task, header))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The slot that says a list run is going. Held from the moment the run is claimed until its thread ends,
/// however it ends. While held, a single replay is refused (they share the approval card).
struct ActiveGuard(AppHandle);
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        if let Ok(mut a) = self.0.state::<Session>().listrun.lock() {
            *a = None;
        }
    }
}

/// `_gate`: no slot is claimed for a task that may not run over a list (#113).
fn claim_listrun(app: &AppHandle, run: &str, _gate: listrun::AsksApproval) -> Result<(ActiveGuard, std::sync::Arc<std::sync::atomic::AtomicBool>, std::sync::Arc<Mutex<Option<String>>>), String> {
    use std::sync::{atomic::AtomicBool, Arc};
    if run_ui::is_live(app) {
        return Err("a replay is running; wait for it to end".into());
    }
    let stop = Arc::new(AtomicBool::new(false));
    let end_by = Arc::new(Mutex::new(None));
    let session = app.state::<Session>();
    let mut slot = session.listrun.lock().map_err(|_| "busy")?;
    if slot.is_some() {
        return Err("a list run is already going".into());
    }
    *slot = Some(ActiveListRun { run: run.to_string(), stop: stop.clone(), end_by: end_by.clone() });
    drop(slot);
    // A new go at a run clears what went wrong the last time.
    if let Ok(mut e) = session.listrun_error.lock() {
        *e = None;
    }
    Ok((ActiveGuard(app.clone()), stop, end_by))
}

fn set_listrun_error(app: &AppHandle, run: &str, why: String) {
    if let Ok(mut e) = app.state::<Session>().listrun_error.lock() {
        *e = Some((run.to_string(), why));
    }
}

/// One row through the executor, with the progress window and Stop (#28) for that row.
#[allow(clippy::too_many_arguments)]
fn replay_row(
    app: &AppHandle,
    store: &mut store::Store,
    ctx: &approval::RunContext,
    task: &serde_json::Value,
    inputs: &serde_json::Value,
    pid: Option<i64>,
    stop: &std::sync::atomic::AtomicBool,
    obs: &mut dyn approval::ItemObserver,
) -> Result<serde_json::Value, String> {
    let label = format!("{}, row {}", ctx.run, ctx.item.unwrap_or(0));
    let guard = run_ui::begin(app, progress::Progress::new(&label, task))?;
    let mut on_start = |h| run_ui::attach(app, h);
    let mut on_progress = |p: &serde_json::Value| run_ui::on_progress(app, p);
    let mut hooks = approval::Hooks { on_start: &mut on_start, on_progress: &mut on_progress, stop_grace: progress::STOP_GRACE };
    let result = usage::counted_replay(&usage::Tally::device(), &executor::executor_path(), store, ctx, task, inputs, pid, &mut |card| ask_officer(app, card), &mut hooks, obs);
    // A Stop pressed before the row's end was recorded: no more rows after it.
    guard.finish_row(app, &result, stop);
    result
}

/// Runs the rows on a thread. The officer sees progress through `listrun_status`; anything that goes wrong is
/// kept for the screen, not dropped.
#[allow(clippy::too_many_arguments)]
fn spawn_listrun(
    app: AppHandle,
    guard: ActiveGuard,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    end_by: std::sync::Arc<Mutex<Option<String>>>,
    run: String,
    task_id: String,
    version: i64,
    rows: Vec<serde_json::Value>,
    from: Option<i64>,
    officer: String,
    pid: Option<i64>,
) {
    use std::sync::atomic::Ordering;
    std::thread::spawn(move || {
        let _guard = guard;
        let outcome = (|| -> Result<(), String> {
            let mut store = open_store()?;
            let task = saved_task(&store, &task_id, version)?;
            let task_ref = format!("{task_id}@{version}");
            let stopped = || stop.load(Ordering::SeqCst);
            let tally = usage::Tally::device();
            let params = listrun::RunParams { run: &run, task_ref: &task_ref, officer: &officer, rows: &rows, from, stop: &stopped, usage: &tally };
            listrun::run_rows(&mut store, &params, &mut |store, ctx, inputs, obs| {
                let result = replay_row(&app, store, ctx, &task, inputs, pid, &stop, obs);
                // Each row's result counts toward the version's verification, the same as a single run (#42).
                if let Ok(report) = &result {
                    if let Some(note) = verification::record_or_note(store, &task_id, version, report, now_secs()) {
                        set_listrun_error(&app, &run, note);
                    }
                }
                result
            })?;
            Ok(())
        })();
        if let Err(e) = outcome {
            set_listrun_error(&app, &run, e);
        }
        if let Some(by) = end_by.lock().ok().and_then(|mut b| b.take()) {
            let ended = open_store().and_then(|mut s| listrun::end_run(&mut s, &run, &by, now_secs()));
            rules_soon();
            if let Err(e) = ended {
                set_listrun_error(&app, &run, format!("the run could not be ended: {e}"));
            }
        }
    });
}

fn run_id() -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("run_{nanos:x}")
}

/// Starts a run over the file. `mapping` is input name to column position (from 1), and `fingerprint` the one the
/// preview gave. If the task has an unfinished run with this version and file (after a crash or
/// a restart), that one is picked up: rows done are not asked again and a row that was mid-commit shows as
/// unknown. Any other unfinished run of the task refuses the start (`listrun::start_or_resume`).
#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn listrun_start(
    app: AppHandle,
    path: String,
    task_id: String,
    version: i64,
    header: bool,
    mapping: std::collections::BTreeMap<String, usize>,
    fingerprint: String,
    officer: String,
    pid: Option<i64>,
) -> Result<String, String> {
    if !approval::valid_officer(&officer) {
        return Err("the officer's name is needed".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let mut store = open_store()?;
        let gate = listrun::require_approval_step(&store, &task_id, version)?;
        // The slot before the run is made: a start that cannot go leaves no run behind.
        let new_run = run_id();
        let (guard, stop, end_by) = claim_listrun(&app, &new_run, gate)?;
        let inputs = csv::task_inputs(&saved_task(&store, &task_id, version)?);
        let loaded = listrun::start_or_resume(&mut store, std::path::Path::new(&path), &task_id, version, &inputs, header, &mapping, &fingerprint, &new_run, now_secs())?;
        if let Ok(mut s) = app.state::<Session>().listrun.lock() {
            if let Some(a) = s.as_mut() {
                a.run = loaded.run.clone();
            }
        }
        drop(store);
        usage::Tally::device().list_run_loaded(&loaded);
        let run = loaded.run.clone();
        spawn_listrun(app, guard, stop, end_by, loaded.run, task_id, version, loaded.rows, None, officer, pid);
        Ok(run)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Continues a stopped run. The same file is needed again: values are never stored. `from` is the row to
/// start at; a diverged or rejected row there is asked again, and that is recorded as the officer's act.
#[tauri::command]
async fn listrun_resume(
    app: AppHandle,
    run: String,
    path: String,
    from: Option<i64>,
    officer: String,
    pid: Option<i64>,
) -> Result<(), String> {
    if !approval::valid_officer(&officer) {
        return Err("the officer's name is needed".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let store = open_store()?;
        let gate = listrun::require_approval_step_of_run(&store, &run)?;
        let (guard, stop, end_by) = claim_listrun(&app, &run, gate)?;
        let (task_id, version, _, _) = store.run_info(&run).map_err(|e| e.to_string())?.ok_or("no such run")?;
        let inputs = csv::task_inputs(&saved_task(&store, &task_id, version)?);
        let rows = listrun::rows_for_run(&store, &run, std::path::Path::new(&path), &inputs)?;
        drop(store);
        spawn_listrun(app, guard, stop, end_by, run, task_id, version, rows, from, officer, pid);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A run's rows and what went wrong with it, if anything. A run nobody holds is first made safe to read:
/// a row that died mid-commit shows as unknown.
#[tauri::command]
fn listrun_status(app: AppHandle, run: String) -> Result<serde_json::Value, String> {
    let session = app.state::<Session>();
    let active = session.listrun.lock().map_err(|_| "busy")?.as_ref().is_some_and(|a| a.run == run);
    let mut store = open_store()?;
    if !active {
        listrun::settle_orphans(&mut store, &run)?;
    }
    let mut v = listrun::status(&store, &run)?;
    v["active"] = serde_json::json!(active);
    let err = session.listrun_error.lock().map_err(|_| "busy")?.clone();
    if let Some((r, why)) = err {
        if r == run {
            v["error"] = serde_json::json!(why);
        }
    }
    Ok(v)
}

/// Unfinished runs, so a restart can find them.
#[tauri::command]
fn listrun_unfinished() -> Result<serde_json::Value, String> {
    listrun::unfinished(&open_store()?)
}

/// The officer's answer for a stopped row: `mark_done`, `mark_not_done`, `skip`, `fixed_by_hand` or `retry`.
#[tauri::command]
fn listrun_answer(session: tauri::State<Session>, run: String, item: i64, answer: String, officer: String) -> Result<(), String> {
    if session.listrun.lock().map_err(|_| "busy")?.is_some() {
        return Err("the run is still going".into());
    }
    let a = match answer.as_str() {
        "mark_done" => listrun::Answer::MarkDone,
        "mark_not_done" => listrun::Answer::MarkNotDone,
        "skip" => listrun::Answer::Skip,
        "fixed_by_hand" => listrun::Answer::FixedByHand,
        "retry" => listrun::Answer::Retry,
        _ => return Err("not an answer".into()),
    };
    let mut store = open_store()?;
    listrun::settle_orphans(&mut store, &run)?;
    let answered = listrun::officer_answer(&mut store, &run, item, a, &officer, now_secs());
    rules_soon();
    answered
}

/// Ends the run. If it is going, it stops after the row it is on and the end is recorded then; if that
/// fails, the screen is told.
#[tauri::command]
fn listrun_end(session: tauri::State<Session>, run: String, officer: String) -> Result<(), String> {
    if !approval::valid_officer(&officer) {
        return Err("the officer's name is needed".into());
    }
    let active = session.listrun.lock().map_err(|_| "busy")?;
    if let Some(a) = active.as_ref().filter(|a| a.run == run) {
        *a.end_by.lock().map_err(|_| "busy")? = Some(officer);
        a.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        return Ok(());
    }
    drop(active);
    let ended = listrun::end_run(&mut open_store()?, &run, &officer, now_secs());
    rules_soon();
    ended
}

/// Stops between rows without ending: the run can be resumed.
#[tauri::command]
fn listrun_pause(session: tauri::State<Session>, run: String) {
    if let Ok(active) = session.listrun.lock() {
        if let Some(a) = active.as_ref().filter(|a| a.run == run) {
            a.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
}

#[tauri::command]
fn listrun_open(app: AppHandle) {
    open_listrun_window(&app);
}

pub fn run() {
    // Before Tauri's event loop starts (decision 0010 point 8): a click that launches the app is delivered to
    // the delegate, and without a bundle the centre is never touched.
    #[cfg(target_os = "macos")]
    notify_macos::launch(rules_soon);
    let shortcut = Shortcut::new(Some(Modifiers::SUPER | Modifiers::SHIFT), Code::Space);
    let app = tauri::Builder::default()
        .manage(Session::default())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_shortcuts([shortcut])
                .expect("register shortcut")
                .with_handler(|app, s, event| {
                    if event.state == ShortcutState::Pressed {
                        // The stop shortcut is registered only while a replay runs.
                        if *s == run_ui::stop_shortcut() {
                            run_ui::stop_active(app);
                        } else {
                            open_from_shortcut_or_tray(app);
                        }
                    }
                })
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            close_canvas,
            chat_send,
            #[cfg(feature = "prototype")]
            chat_discuss,
            chat_attach,
            profile_info,
            expand_canvas,
            ping_executor,
            record_start,
            record_stop,
            review_view,
            review_edit,
            review_save,
            review_discard,
            approval_current,
            approval_answer,
            listrun_open,
            listrun_preview,
            listrun_start,
            listrun_resume,
            listrun_unfinished,
            listrun_status,
            listrun_answer,
            listrun_end,
            listrun_pause,
            replay_start,
            task_catalog,
            run_ui::progress_current,
            run_ui::run_pause,
            run_ui::run_resume,
            run_ui::run_stop,
            audit_verify,
            task_detail,
            task_note_add,
            task_note_remove,
            items_list,
            todo_add,
            item_act,
            item_edit,
            assistant_task_add,
            assistant_task_start,
            assistant_task_output,
            todo_repeat,
            idea_repeat,
            #[cfg(feature = "prototype")]
            ideas_ask,
            #[cfg(feature = "prototype")]
            dashboard_ask,
            #[cfg(feature = "prototype")]
            dashboards_list,
            #[cfg(feature = "prototype")]
            dashboard_show,
            #[cfg(feature = "prototype")]
            dashboard_delete,
            rules_muted,
            rule_unmute,
            notify_settings_get,
            #[cfg(feature = "prototype")]
            briefing_take,
            notify_settings_set,
            notify_status,
            #[cfg(feature = "prototype")]
            feed_get,
            #[cfg(feature = "prototype")]
            feed_source_add,
            #[cfg(feature = "prototype")]
            feed_source_remove,
            #[cfg(feature = "prototype")]
            feed_refresh,
            #[cfg(feature = "prototype")]
            item_open,
            #[cfg(feature = "prototype")]
            card_get,
            #[cfg(feature = "prototype")]
            card_set,
            #[cfg(feature = "prototype")]
            connections_view,
            #[cfg(feature = "prototype")]
            connection_add,
            #[cfg(feature = "prototype")]
            connections_pause,
            #[cfg(feature = "prototype")]
            connection_remove,
            #[cfg(feature = "prototype")]
            quick_get,
            #[cfg(feature = "prototype")]
            quick_set,
            #[cfg(feature = "prototype")]
            quick_close,
            #[cfg(feature = "prototype")]
            quick_open_item,
            #[cfg(feature = "prototype")]
            quick_to_chat,
            #[cfg(feature = "prototype")]
            chat_line_take,
            #[cfg(feature = "prototype")]
            approval_waiting,
            #[cfg(feature = "prototype")]
            approval_show,
            #[cfg(feature = "prototype")]
            gmail_refresh,
            #[cfg(feature = "prototype")]
            gmail_confirm,
            #[cfg(feature = "prototype")]
            gmail_cancel,
            #[cfg(feature = "prototype")]
            schedule_add,
            #[cfg(feature = "prototype")]
            schedules_list,
            #[cfg(feature = "prototype")]
            schedule_pause,
            #[cfg(feature = "prototype")]
            schedule_delete,
            #[cfg(feature = "prototype")]
            calendar_refresh,
            #[cfg(feature = "prototype")]
            calendar_meetings,
            #[cfg(feature = "prototype")]
            tasks_lists,
            #[cfg(feature = "prototype")]
            tasks_link,
            #[cfg(feature = "prototype")]
            tasks_unlink,
            #[cfg(feature = "prototype")]
            tasks_sender,
            #[cfg(feature = "prototype")]
            tasks_refresh,
            #[cfg(feature = "prototype")]
            tasks_changes,
            #[cfg(feature = "prototype")]
            tasks_decide,
            #[cfg(feature = "prototype")]
            tasks_resolve,
            #[cfg(feature = "prototype")]
            task_delete,
            #[cfg(feature = "prototype")]
            notes_connect,
            #[cfg(feature = "prototype")]
            notes_refresh,
            #[cfg(feature = "prototype")]
            notes_confirm,
            #[cfg(feature = "prototype")]
            notes_cancel
        ])
        .setup(|app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(match window::activation(window::current()) {
                window::Activation::Accessory => tauri::ActivationPolicy::Accessory,
                window::Activation::Regular => tauri::ActivationPolicy::Regular,
            });

            recording::sweep_at_launch(recording::drafts_dir());
            // A task still `working` died with the last run: failed, never started again (#171). Before the rules
            // run, and with no UserStart, so launch can only end a task.
            if let Ok(mut store) = open_store() {
                let _ = store.fail_interrupted(now_secs());
            }
            // Tokens left in the keychain by a crash between a sign-in's two writes, or a disconnect that died
            // before its last step, are revoked and deleted. Only when the store opens (decision 0017).
            #[cfg(all(feature = "prototype", not(feature = "no-keychain")))]
            std::thread::spawn(|| {
                if let Ok(store) = open_store() {
                    connectors::sweep_orphans(&store, &connectors::vault::KeychainVault::google(), &connectors::Endpoints::google());
                }
            });

            // Scheduled runs need their drafter before the first rule pass, so a run due at launch starts (#261).
            #[cfg(feature = "prototype")]
            install_scheduled_runner(app.handle().clone());
            // The rules run on events, never a timer (#164): launch here, wake below, the rest in the commands.
            rules_soon();
            wake::on_wake(rules_soon);
            // A clicked notification opens the canvas on its item. A click that launched the app waits here.
            let handle = app.handle().clone();
            notify::set_click_handler(move |item| open_on_item(&handle, item));
            // The prototype's window opens at launch, after the click handler above: a click that launched the
            // app has already built it on that item, so only a plain launch builds it here.
            #[cfg(feature = "prototype")]
            if app.get_webview_window(window::MAIN).is_none() {
                show_main(app.handle(), None);
            }

            let quit = tauri::menu::MenuItem::with_id(app, "quit", "Quit Companion", true, None::<&str>)?;
            let list = tauri::menu::MenuItem::with_id(app, "listrun", "Run a task over a spreadsheet...", true, None::<&str>)?;
            let notes = tauri::menu::MenuItem::with_id(app, "notes", "Task notes", true, None::<&str>)?;
            // The way back to a review whose window was closed: no new recording starts until it ends.
            let review = tauri::menu::MenuItem::with_id(app, "review", "Review recording", true, None::<&str>)?;
            let menu = tauri::menu::Menu::with_items(app, &[&review, &list, &notes, &quit])?;
            TrayIconBuilder::new()
                .icon(tauri::image::Image::from_bytes(include_bytes!("../icons/icon.png"))?)
                .icon_as_template(true)
                .tooltip("Companion")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(|app, e| {
                    if e.id() == "quit" {
                        app.exit(0);
                    } else if e.id() == "review" {
                        open_review_window(app);
                    } else if e.id() == "listrun" {
                        open_listrun_window(app);
                    } else if e.id() == "notes" {
                        open_task_window(app);
                    }
                })
                .on_tray_icon_event(|tray, e| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = e
                    {
                        open_from_shortcut_or_tray(tray.app_handle());
                    }
                })
                .build(app)?;
            Ok(())
        })
        .build(context())
        .expect("build app");

    app.run(|app, event| match event {
        // The canvas closing must not end the app: it lives in the menu bar.
        RunEvent::ExitRequested { api, code: None, .. } => api.prevent_exit(),
        // The Dock icon clicked with no window showing (decision 0018).
        #[cfg(all(target_os = "macos", feature = "prototype"))]
        RunEvent::Reopen { .. } => show_main(app, None),
        _ => on_run_event(&event, &app.state::<Session>().recording),
    });
}

/// The app's own config and permissions, generic over the runtime so a test can run them under the mock one (#255).
/// `tauri::generate_context!()` is called here once and nowhere else.
pub fn context<R: tauri::Runtime>() -> tauri::Context<R> {
    tauri::generate_context!()
}

/// What the app does when the run loop reports an event, apart from keeping the app alive (which
/// needs the exit request's handle). However the app is quit, a recording in progress is ended.
/// A crash or a kill never gets here; the recorder sees that itself.
pub fn on_run_event(event: &RunEvent, recording: &Mutex<recording::Phase>) {
    if matches!(event, RunEvent::Exit) {
        recording::quit(recording);
    }
}
