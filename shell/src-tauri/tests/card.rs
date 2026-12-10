//! The pending to-do card is held in memory only (#253): validated at the boundary, never written anywhere.

use companion_shell::card::*;
use serde_json::json;

fn sample() -> serde_json::Value {
    json!({"kind": "todo_confirm", "title": "file the made-up claim", "due": 1700000000, "dated": true, "typed": "tomorrow 3pm"})
}

#[test]
fn set_then_get_returns_the_same_card_and_none_clears_it() {
    let slot = CardSlot::default();
    let card = PendingCard::from_json(&sample()).unwrap();
    slot.set(Some(card.clone()));
    assert_eq!(slot.get(), Some(card.clone()));
    assert_eq!(slot.get().unwrap().to_json(), sample());
    slot.set(None);
    assert_eq!(slot.get(), None);
}

#[test]
fn a_new_slot_is_empty() {
    assert_eq!(CardSlot::default().get(), None);
}

#[test]
fn every_kind_round_trips() {
    for k in ["todo_title", "todo_when", "todo_confirm", "todo_duplicate"] {
        let v = json!({"kind": k, "title": "t", "due": null, "dated": false, "typed": null});
        assert_eq!(PendingCard::from_json(&v).unwrap().to_json(), v, "{k}");
    }
}

#[test]
fn bad_input_is_refused() {
    let bad = [
        json!({"kind": "task_offer", "title": "t", "due": null, "dated": false}),
        json!({"kind": "todo_title", "title": 5, "due": null, "dated": false}),
        json!({"kind": "todo_title", "title": "x".repeat(2001), "due": null, "dated": false}),
        json!({"kind": "todo_title", "title": "t", "due": null, "dated": false, "typed": "x".repeat(2001)}),
        json!({"kind": "todo_title", "title": "t", "due": 1.5, "dated": false}),
        json!({"kind": "todo_title", "title": "t", "due": "tomorrow", "dated": false}),
        json!({"kind": "todo_title", "title": "t", "due": null, "dated": "yes"}),
        json!("todo_title"),
        json!(null),
    ];
    for v in bad {
        assert!(PendingCard::from_json(&v).is_err(), "{v}");
    }
}

#[test]
fn missing_optional_fields_are_fine() {
    let c = PendingCard::from_json(&json!({"kind": "todo_title", "title": "", "dated": false})).unwrap();
    assert_eq!(c.due, None);
    assert_eq!(c.typed, None);
}

#[test]
fn the_module_never_touches_disk_the_store_chat_or_the_network() {
    let src = include_str!("../src/card.rs");
    // Only the code above the tests counts; the module has none, so scan it all.
    for banned in ["std::fs", "File", "store::", "chat::", "ureq"] {
        assert!(!src.contains(banned), "card.rs mentions {banned}");
    }
}
