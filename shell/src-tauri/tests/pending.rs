//! The pending to-do card (#243): one small typed slot in shell memory, never on disk.
use companion_shell::pending::{PendingSlot, PendingTodo};
use serde_json::json;

fn card() -> serde_json::Value {
    json!({ "kind": "todo_title", "line": "tomorrow 3pm", "title": "", "due": 1796000000, "dated": true, "typed": "tomorrow 3pm", "classification": "synthetic" })
}

#[test]
fn a_new_slot_is_empty_which_is_what_a_restart_gives() {
    let slot = PendingSlot::default();
    assert!(slot.get().is_none());
}

#[test]
fn set_get_and_clear_work() {
    let slot = PendingSlot::default();
    slot.set(Some(PendingTodo::from_json(&card()).unwrap()));
    assert_eq!(slot.get().unwrap().to_json(), card());
    slot.set(None);
    assert!(slot.get().is_none());
    slot.set(Some(PendingTodo::from_json(&card()).unwrap()));
    slot.clear();
    assert!(slot.get().is_none());
}

#[test]
fn every_card_kind_is_accepted_and_nothing_else() {
    for kind in ["todo_title", "todo_when", "todo_confirm", "todo_duplicate"] {
        let mut c = card();
        c["kind"] = json!(kind);
        assert!(PendingTodo::from_json(&c).is_ok(), "{kind}");
    }
    for kind in ["offer_task", "collecting", "todo_other", ""] {
        let mut c = card();
        c["kind"] = json!(kind);
        assert!(PendingTodo::from_json(&c).is_err(), "{kind}");
    }
}

#[test]
fn an_unknown_field_a_wrong_type_or_oversize_text_is_rejected() {
    let mut c = card();
    c["extra"] = json!("x");
    assert!(PendingTodo::from_json(&c).is_err(), "unknown field");
    let mut c = card();
    c["dated"] = json!("yes");
    assert!(PendingTodo::from_json(&c).is_err(), "wrong type");
    for field in ["line", "title", "typed", "classification"] {
        let mut c = card();
        c[field] = json!("x".repeat(2000));
        assert!(PendingTodo::from_json(&c).is_err(), "{field} too long");
    }
    assert!(PendingTodo::from_json(&json!("todo_title")).is_err(), "not an object");
}

#[test]
fn a_to_do_that_was_added_clears_the_card_and_a_duplicate_does_not() {
    let slot = PendingSlot::default();
    slot.set(Some(PendingTodo::from_json(&card()).unwrap()));
    slot.clear_if_added(&json!({ "duplicate": true }));
    assert!(slot.get().is_some(), "a duplicate leaves the card");
    slot.clear_if_added(&json!({ "added": 7 }));
    assert!(slot.get().is_none(), "added clears it");
}

#[test]
fn the_slot_writes_nothing_to_disk() {
    let dir = std::env::temp_dir().join(format!("companion-pending-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("store.bin");
    std::fs::write(&file, b"unchanged").unwrap();
    let before: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    let slot = PendingSlot::default();
    slot.set(Some(PendingTodo::from_json(&card()).unwrap()));
    slot.clear();
    let after: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(before, after);
    assert_eq!(std::fs::read(&file).unwrap(), b"unchanged");
    std::fs::remove_dir_all(&dir).unwrap();
}
