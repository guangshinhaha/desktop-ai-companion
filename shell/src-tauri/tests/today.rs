//! Today view and typed to-dos (#163). Made-up items only, a fixed key and a fake clock.

use companion_shell::store::*;
use companion_shell::today::{act, add_todo, list};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const NOW: i64 = 1_000_000;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("companion-today-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open(name: &str) -> (PathBuf, Store) {
    let d = tmp(name);
    let s = Store::open(&d.join("s.db"), &Fixed([1u8; 32])).unwrap();
    (d, s)
}

fn count(dir: &Path, sql: &str) -> i64 {
    let c = Connection::open(dir.join("s.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "01".repeat(32))).unwrap();
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn add(s: &mut Store, title: &str, key: &str) -> i64 {
    add_todo(s, title, Some(NOW + 100), "", false, key, NOW).unwrap()["added"].as_i64().expect("added")
}

fn row(s: &Store, id: i64, now: i64) -> Value {
    list(s, now).unwrap().into_iter().find(|r| r["id"] == id).expect("listed")
}

#[test]
fn a_typed_to_do_is_open_and_keeps_its_classification() {
    let (_d, mut s) = open("add");
    let id = add_todo(&mut s, "  Water the made-up plants ", Some(NOW + 100), "restricted", false, "a", NOW).unwrap()
        ["added"].as_i64().unwrap();
    let r = row(&s, id, NOW);
    assert_eq!(r["state"], "open");
    assert_eq!(r["kind"], "todo");
    assert_eq!(r["owner"], "me");
    assert_eq!(r["work"], Value::Null);
    assert_eq!(r["title"], "Water the made-up plants");
    assert_eq!(r["why"], "You added this");
    assert_eq!(r["due_at"], NOW + 100);
    assert_eq!(r["woke"], false);
    assert_eq!(r["closed_why"], Value::Null);
    assert_eq!(s.list_items().unwrap()[0].classification, "restricted");
}

#[test]
fn no_classification_chosen_is_stored_as_unknown_and_a_date_is_optional() {
    let (_d, mut s) = open("unknown");
    let id = add_todo(&mut s, "File the made-up claim", None, "", false, "a", NOW).unwrap()["added"].as_i64().unwrap();
    assert_eq!(row(&s, id, NOW)["due_at"], Value::Null);
    assert_eq!(s.list_items().unwrap()[0].classification, "unknown");
}

#[test]
fn an_empty_title_and_an_unknown_classification_are_refused() {
    let (_d, mut s) = open("refuse");
    assert!(add_todo(&mut s, "   ", None, "", false, "a", NOW).is_err());
    let e = add_todo(&mut s, "File the made-up claim", None, "top-secret", false, "b", NOW).unwrap_err();
    assert!(!e.contains("made-up"), "no item text in an error: {e}");
    assert!(add_todo(&mut s, "File the made-up claim", None, "personal", false, "c", NOW).is_err());
    assert!(list(&s, NOW).unwrap().is_empty());
}

#[test]
fn the_same_title_is_a_duplicate_until_the_officer_says_add_anyway() {
    let (_d, mut s) = open("dup");
    add(&mut s, "Send the made-up return", "a");
    let again = add_todo(&mut s, "  send THE   made-up Return ", None, "", false, "b", NOW).unwrap();
    assert_eq!(again, json!({ "duplicate": true }));
    assert_eq!(list(&s, NOW).unwrap().len(), 1);
    let anyway = add_todo(&mut s, "send the made-up return", None, "", true, "c", NOW).unwrap();
    assert!(anyway["added"].is_i64());
    assert_eq!(list(&s, NOW).unwrap().len(), 2);
}

#[test]
fn a_snoozed_to_do_is_still_a_duplicate_and_a_closed_one_is_not() {
    let (_d, mut s) = open("dupstate");
    let id = add(&mut s, "Send the made-up return", "a");
    act(&mut s, id, "snooze", Some(NOW + 500), NOW).unwrap();
    assert_eq!(add_todo(&mut s, "Send the made-up return", None, "", false, "b", NOW).unwrap(), json!({ "duplicate": true }));
    act(&mut s, id, "done", None, NOW).unwrap();
    assert!(add_todo(&mut s, "Send the made-up return", None, "", false, "c", NOW).unwrap()["added"].is_i64());
}

#[test]
fn done_dismiss_and_snooze_each_take_one_call_by_the_officer() {
    let (d, mut s) = open("one");
    for (key, action, until, state) in
        [("a", "done", None, "done"), ("b", "dismiss", None, "dismissed"), ("c", "snooze", Some(NOW + 500), "snoozed")]
    {
        let id = add(&mut s, key, key);
        assert_eq!(act(&mut s, id, action, until, NOW).unwrap(), json!({ "state": state }));
        assert_eq!(row(&s, id, NOW)["state"], state);
    }
    assert_eq!(count(&d, "SELECT COUNT(*) FROM item_events WHERE via <> 'shell'"), 0);
}

#[test]
fn undo_returns_a_done_or_dismissed_item_to_open() {
    let (_d, mut s) = open("undo");
    for (key, action) in [("a", "done"), ("b", "dismiss")] {
        let id = add(&mut s, key, key);
        act(&mut s, id, action, None, NOW).unwrap();
        assert_eq!(act(&mut s, id, "undo", None, NOW).unwrap(), json!({ "state": "open" }));
    }
}

#[test]
fn undo_of_a_snooze_wakes_the_item() {
    let (_d, mut s) = open("unsnooze");
    let id = add(&mut s, "Send the made-up return", "a");
    act(&mut s, id, "snooze", Some(NOW + 500), NOW).unwrap();
    assert_eq!(act(&mut s, id, "undo", None, NOW).unwrap(), json!({ "state": "open" }));
    assert_eq!(row(&s, id, NOW)["snooze_until"], Value::Null);
}

#[test]
fn reading_shows_a_passed_snooze_as_open_and_writes_nothing() {
    let (d, mut s) = open("woke");
    let id = add(&mut s, "Send the made-up return", "a");
    act(&mut s, id, "snooze", Some(NOW + 500), NOW).unwrap();
    let before = count(&d, "SELECT COUNT(*) FROM item_events");

    let early = row(&s, id, NOW + 499);
    assert_eq!((early["state"].as_str(), early["woke"].as_bool()), (Some("snoozed"), Some(false)));
    let due = row(&s, id, NOW + 500);
    assert_eq!((due["state"].as_str(), due["woke"].as_bool()), (Some("open"), Some(true)));

    assert_eq!(s.list_items().unwrap()[0].state, State::Snoozed);
    assert_eq!(count(&d, "SELECT COUNT(*) FROM item_events"), before);
}

#[test]
fn a_woken_item_can_be_snoozed_again() {
    let (_d, mut s) = open("resnooze");
    let id = add(&mut s, "Send the made-up return", "a");
    act(&mut s, id, "snooze", Some(NOW + 500), NOW).unwrap();
    assert_eq!(act(&mut s, id, "snooze", Some(NOW + 2000), NOW + 600).unwrap(), json!({ "state": "snoozed" }));
    assert_eq!(row(&s, id, NOW + 600)["snooze_until"], NOW + 2000);
}

#[test]
fn a_snooze_needs_a_time_ahead_and_unknown_actions_are_refused() {
    let (_d, mut s) = open("badsnooze");
    let id = add(&mut s, "Send the made-up return", "a");
    assert!(act(&mut s, id, "snooze", None, NOW).is_err());
    assert!(act(&mut s, id, "snooze", Some(NOW), NOW).is_err());
    assert!(act(&mut s, id, "expire", None, NOW).is_err());
    assert!(act(&mut s, id + 99, "done", None, NOW).is_err());
    assert_eq!(row(&s, id, NOW)["state"], "open");
}

#[test]
fn a_proposal_is_accepted_in_one_call() {
    let (_d, mut s) = open("accept");
    let draft = ItemDraft {
        kind: Kind::FollowUp, title: "Reply to the made-up note", why: "A made-up note asks", rule: "followup",
        owner: Owner::Me, account: None, external: None, subject: None, dedupe_key: "p", due_at: None,
        action: Action::None, classification: "synthetic", origin: Origin::Outside,
    };
    let id = s.upsert_item(&draft, Via::Rule, NOW).unwrap();
    assert_eq!(row(&s, id, NOW)["state"], "proposed");
    assert_eq!(act(&mut s, id, "accept", None, NOW).unwrap(), json!({ "state": "open" }));
}

#[test]
fn a_closed_item_says_why() {
    let (_d, mut s) = open("why");
    let done = add(&mut s, "a", "a");
    let dismissed = add(&mut s, "b", "b");
    let ruled = add(&mut s, "c", "c");
    act(&mut s, done, "done", None, NOW).unwrap();
    act(&mut s, dismissed, "dismiss", None, NOW).unwrap();
    s.apply(ruled, ItemEvent::Done, Via::Rule, Some("The made-up run finished"), NOW).unwrap();
    assert_eq!(row(&s, done, NOW)["closed_why"], "You marked this done");
    assert_eq!(row(&s, dismissed, NOW)["closed_why"], "You dismissed this");
    assert_eq!(row(&s, ruled, NOW)["closed_why"], "The made-up run finished");
}
