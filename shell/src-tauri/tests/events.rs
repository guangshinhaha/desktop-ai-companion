// What each window may listen for (#286). The drop target in the main window hears `tauri://drag-drop` through
// `plugin:event|listen`, which a page may call only when a capability grants it. App commands skip that check;
// plugin commands do not. This test sends the call as each window's page would, against the app's own context.

use tauri::test::{get_ipc_response, mock_builder, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{ipc::InvokeBody, Manager, WebviewWindowBuilder};

fn call(app: &tauri::App<tauri::test::MockRuntime>, label: &str, cmd: &str, body: serde_json::Value) -> Result<(), String> {
    let w = app.get_webview_window(label).unwrap_or_else(|| WebviewWindowBuilder::new(app, label, Default::default()).build().unwrap());
    let res = get_ipc_response(
        &w,
        InvokeRequest {
            cmd: cmd.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "tauri://localhost".parse().unwrap(),
            body: InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        },
    );
    res.map(|_| ()).map_err(|e| e.to_string())
}

fn listen(app: &tauri::App<tauri::test::MockRuntime>, label: &str) -> Result<(), String> {
    call(
        app,
        label,
        "plugin:event|listen",
        serde_json::json!({ "event": "tauri://drag-drop", "target": { "kind": "WebviewWindow", "label": label }, "handler": 7 }),
    )
}

#[test]
fn only_the_main_window_may_listen() {
    let app = mock_builder().build(companion_shell::context()).unwrap();
    assert_eq!(listen(&app, "main"), Ok(()), "the main window must be allowed to listen for a dropped file");
    // Every window the app builds (lib.rs: canvas, main, approval-N, task, review, listrun, progress).
    for other in ["canvas", "progress", "approval-1", "task", "review", "listrun"] {
        for (cmd, body) in other_calls(other) {
            let r = call(&app, other, cmd, body);
            assert!(r.as_ref().err().map_or(false, |e| e.contains("not allowed")), "{other}: {cmd} must stay refused, got {r:?}");
        }
    }
}

// What a window with no grant must not reach: listening, emitting, closing, creating a window.
fn other_calls(label: &str) -> Vec<(&'static str, serde_json::Value)> {
    vec![
        ("plugin:event|listen", serde_json::json!({ "event": "tauri://drag-drop", "target": { "kind": "WebviewWindow", "label": label }, "handler": 7 })),
        ("plugin:event|emit", serde_json::json!({ "event": "x" })),
        ("plugin:window|close", serde_json::json!({ "label": label })),
        ("plugin:webview|create_webview_window", serde_json::json!({ "options": { "label": "evil", "url": "index.html" } })),
    ]
}

// `core:default` would let the main page reach the app, window, webview and path APIs. The capability grants one
// permission and no more, so each of these plugin calls is refused for the main window. This fails if `core:default`
// (or any permission that opens these) is added to a capability for `main`.
#[test]
fn the_main_window_may_not_reach_anything_else() {
    let app = mock_builder().build(companion_shell::context()).unwrap();
    assert_eq!(listen(&app, "main"), Ok(()));
    let calls = [
        ("plugin:app|version", serde_json::json!({})),
        ("plugin:app|name", serde_json::json!({})),
        ("plugin:window|title", serde_json::json!({ "label": "main" })),
        ("plugin:webview|webview_size", serde_json::json!({ "label": "main" })),
        ("plugin:path|resolve_directory", serde_json::json!({ "directory": 14 })),
        ("plugin:event|emit", serde_json::json!({ "event": "x" })),
        ("plugin:event|unlisten", serde_json::json!({ "event": "tauri://drag-drop", "eventId": 1 })),
        ("plugin:window|close", serde_json::json!({ "label": "main" })),
        ("plugin:webview|create_webview_window", serde_json::json!({ "options": { "label": "evil", "url": "index.html" } })),
    ];
    for (cmd, body) in calls {
        let r = call(&app, "main", cmd, body);
        assert!(r.as_ref().err().map_or(false, |e| e.contains("not allowed")), "{cmd} must be refused for main, got {r:?}");
    }
}
