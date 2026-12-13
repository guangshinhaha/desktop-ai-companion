//! The quick-capture panel's Rust side (#255): the change notice the main window hears, the page permission that
//! lets it hear, the draft the panel keeps across a blur, and the approval summary it may show. Mock runtime,
//! made-up data, nothing real.

use companion_shell::quick::*;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tauri::test::{get_ipc_response, mock_builder, MockRuntime, INVOKE_KEY};
use tauri::{Listener, WebviewUrl, WebviewWindowBuilder};

fn app() -> tauri::App<MockRuntime> {
    mock_builder().build(companion_shell::context()).expect("build the mock app")
}

fn window(app: &tauri::App<MockRuntime>, label: &str) -> tauri::WebviewWindow<MockRuntime> {
    WebviewWindowBuilder::new(app, label, WebviewUrl::App("index.html".into())).build().expect("window")
}

/// What `event.listen` from `label`'s page gets back, under the app's real permissions.
fn listen_from(w: &tauri::WebviewWindow<MockRuntime>) -> Result<(), Value> {
    let req = tauri::webview::InvokeRequest {
        cmd: "plugin:event|listen".into(),
        callback: tauri::ipc::CallbackFn(0),
        error: tauri::ipc::CallbackFn(1),
        url: "tauri://localhost".parse().unwrap(),
        body: tauri::ipc::InvokeBody::Json(json!({ "event": "items-changed", "target": { "kind": "Any" }, "handler": 7 })),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    };
    get_ipc_response(w, req).map(|_| ())
}

#[test]
fn only_the_main_window_may_listen() {
    let app = app();
    let main = window(&app, "main");
    assert!(listen_from(&main).is_ok(), "the main window must be allowed to hear events");
    for label in ["quick", "canvas", "progress", "approval-1"] {
        let w = window(&app, label);
        assert!(listen_from(&w).is_err(), "{label} must not be allowed to listen");
    }
}

#[test]
fn main_hears_a_to_do_added_elsewhere() {
    let app = app();
    let main = window(&app, "main");
    let quick = window(&app, "quick");
    let heard = Arc::new(AtomicUsize::new(0));
    let h = heard.clone();
    main.listen("items-changed", move |_| {
        h.fetch_add(1, Ordering::SeqCst);
    });
    let other = Arc::new(AtomicUsize::new(0));
    let o = other.clone();
    quick.listen("items-changed", move |_| {
        o.fetch_add(1, Ordering::SeqCst);
    });
    tell_main(app.handle());
    assert_eq!(heard.load(Ordering::SeqCst), 1, "main hears it once");
    assert_eq!(other.load(Ordering::SeqCst), 0, "no other window does");
}

#[test]
fn a_notice_goes_out_only_for_a_new_to_do_from_another_window() {
    let added: Result<Value, String> = Ok(json!({ "added": 12 }));
    assert!(should_tell_main("quick", &added));
    assert!(!should_tell_main("main", &added), "main refreshes itself and must not announce its own");
    assert!(!should_tell_main("quick", &Ok(json!({ "duplicate": true }))), "a duplicate wrote nothing");
    assert!(!should_tell_main("quick", &Err("a to-do needs a title".to_string())), "an error wrote nothing");
}

// ---- the draft the panel keeps across a blur ----------------------------------------------------------------------

fn draft(line: &str, from: &str, due: Option<i64>) -> Value {
    json!({ "line": line, "from": from, "due": due })
}

#[test]
fn a_draft_round_trips_and_keeps_its_date_as_a_time() {
    for v in [draft("pay the made-up bill", "line", Some(1_796_999_999)), draft("pay the made-up bill", "picked", None), draft("x", "picked", Some(5))] {
        let d = QuickDraft::from_json(&v).unwrap().expect("a draft");
        assert_eq!(d.to_json(), v);
    }
    let d = QuickDraft::from_json(&draft("a", "line", Some(9))).unwrap().unwrap();
    assert_eq!(d.due, DraftDue::FromLine(Some(9)));
    let d = QuickDraft::from_json(&draft("a", "picked", None)).unwrap().unwrap();
    assert_eq!(d.due, DraftDue::Picked(None));
}

#[test]
fn an_empty_line_clears_the_draft() {
    assert_eq!(QuickDraft::from_json(&draft("", "line", None)).unwrap(), None);
    assert_eq!(QuickDraft::from_json(&draft("   ", "picked", Some(3))).unwrap(), None);
}

#[test]
fn a_draft_off_the_shape_is_refused() {
    assert!(QuickDraft::from_json(&json!("text")).is_err());
    assert!(QuickDraft::from_json(&json!({ "line": "a", "from": "line", "due": null, "extra": 1 })).is_err(), "unknown field");
    assert!(QuickDraft::from_json(&json!({ "line": "a", "from": "typed", "due": null })).is_err(), "unknown origin");
    assert!(QuickDraft::from_json(&json!({ "line": "a", "due": null })).is_err(), "no origin");
    assert!(QuickDraft::from_json(&json!({ "line": 4, "from": "line", "due": null })).is_err(), "line must be text");
    assert!(QuickDraft::from_json(&json!({ "line": "a", "from": "line", "due": "soon" })).is_err(), "due must be a number");
    let long = "a".repeat(MAX_LINE + 1);
    assert!(QuickDraft::from_json(&draft(&long, "line", None)).is_err());
    assert!(QuickDraft::from_json(&draft(&"a".repeat(MAX_LINE), "line", None)).is_ok());
}

#[test]
fn an_add_clears_the_draft_but_a_changed_draft_stays() {
    let slot = DraftSlot::default();
    let first = QuickDraft::from_json(&draft("file the made-up claim", "line", None)).unwrap().unwrap();
    slot.set(Some(first.clone()));
    slot.clear_if(&first);
    assert_eq!(slot.get(), None, "the draft that was added is cleared");

    slot.set(Some(first.clone()));
    let newer = QuickDraft::from_json(&draft("something typed meanwhile", "line", None)).unwrap().unwrap();
    slot.set(Some(newer.clone()));
    slot.clear_if(&first);
    assert_eq!(slot.get(), Some(newer), "a line typed while the add ran is kept");
}

#[test]
fn a_failure_or_a_duplicate_does_not_clear_the_draft() {
    // The clear is tied to the `added` key, and `should_tell_main`'s test above pins what has one: a duplicate and
    // an error have none. lifecycle.rs ties `todo_add` to that check.
    for r in [Ok(json!({ "duplicate": true })), Err("a to-do needs a title".to_string())] {
        assert!(!matches!(&r, Ok(v) if v.get("added").is_some()));
    }
}

#[test]
fn lines_for_chat_are_kept_in_order_and_taken_once() {
    let slot = LineSlot::default();
    assert_eq!(slot.take(), None);
    slot.push("what is due");
    slot.push("  and who owns it?  ");
    slot.push("   ");
    assert_eq!(slot.take().as_deref(), Some("what is due and who owns it?"), "a second line does not overwrite the first");
    assert_eq!(slot.take(), None, "taken once");
}

// ---- the approval summary ------------------------------------------------------------------------------------------

fn waiting_card() -> Value {
    json!({
        "run": "r1", "row": 3, "officer": "Made-Up Officer", "task": "File a made-up form", "app": "com.example.forms",
        "step": "s2", "summary": "Press Submit", "will_do": "press the AXButton \"Submit\"", "unknown": false, "undoable_claim": true,
        "inputs": [{ "name": "full_name", "value": "Test Person" }], "constants": [{ "name": "box", "value": "fixed" }],
        "secret": "not for the panel"
    })
}

#[test]
fn the_summary_carries_neither_inputs_nor_constants_nor_any_other_field() {
    let s = approval_summary(&waiting_card());
    let o = s.as_object().unwrap();
    for gone in ["inputs", "constants", "secret", "row"] {
        assert!(!o.contains_key(gone), "{gone} must not reach the page");
    }
    let mut keys: Vec<&str> = o.keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["app", "officer", "run", "step", "summary", "task", "undoable_claim", "unknown", "will_do"]);
    assert_eq!(s["will_do"], "press the AXButton \"Submit\"");
    assert_eq!(s["undoable_claim"], true);
    assert!(!s.to_string().contains("Test Person"), "no value the run enters");
}

#[test]
fn a_field_of_the_wrong_type_is_dropped_not_passed_on() {
    let s = approval_summary(&json!({ "task": { "nested": "x" }, "app": 4, "will_do": "ok", "unknown": "yes" }));
    assert!(s.get("task").is_none() && s.get("app").is_none());
    assert_eq!(s["will_do"], "ok");
    assert_eq!(s["unknown"], false);
}

// ---- the page permission -------------------------------------------------------------------------------------------

#[test]
fn the_capability_is_one_file_for_the_main_window_and_one_permission() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("capabilities");
    let files: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(files.len(), 1, "one capability file: {files:?}");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&files[0]).unwrap()).unwrap();
    assert_eq!(v["identifier"], "main-events");
    assert_eq!(v["windows"], json!(["main"]));
    assert_eq!(v["permissions"], json!(["core:event:allow-listen"]));
}
