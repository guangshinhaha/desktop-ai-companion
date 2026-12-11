// What each window may listen for (#286). The drop target in the main window hears `tauri://drag-drop` through
// `plugin:event|listen`, which a page may call only when a capability grants it. App commands skip that check;
// plugin commands do not. This test sends the call as each window's page would, against the app's own context.

use tauri::test::{get_ipc_response, mock_builder, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{ipc::InvokeBody, WebviewWindowBuilder};

fn listen(app: &tauri::App<tauri::test::MockRuntime>, label: &str) -> Result<(), String> {
    let w = WebviewWindowBuilder::new(app, label, Default::default()).build().unwrap();
    let res = get_ipc_response(
        &w,
        InvokeRequest {
            cmd: "plugin:event|listen".into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "tauri://localhost".parse().unwrap(),
            body: InvokeBody::Json(serde_json::json!({
                "event": "tauri://drag-drop",
                "target": { "kind": "WebviewWindow", "label": label },
                "handler": 7
            })),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        },
    );
    res.map(|_| ()).map_err(|e| e.to_string())
}

#[test]
fn only_the_main_window_may_listen() {
    let app = mock_builder().build(companion_shell::context()).unwrap();
    assert_eq!(listen(&app, "main"), Ok(()), "the main window must be allowed to listen for a dropped file");
    for other in ["canvas", "progress", "approval-1"] {
        let r = listen(&app, other);
        assert!(r.is_err(), "{other} must stay refused, got {r:?}");
    }
}
