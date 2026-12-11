//! The one list (#162, TD 2A). Made-up items only, a fixed key and a fake clock.

use companion_shell::store::*;
use rusqlite::Connection;
use std::path::{Path, PathBuf};

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("companion-items-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open(dir: &Path) -> Store {
    Store::open(&dir.join("s.db"), &Fixed([1u8; 32])).unwrap()
}

/// A separate connection to the same file, as code that bypasses `Store` would have.
fn side(dir: &Path) -> Connection {
    let c = Connection::open(dir.join("s.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "01".repeat(32))).unwrap();
    c
}

fn count(dir: &Path, sql: &str) -> i64 {
    side(dir).query_row(sql, [], |r| r.get(0)).unwrap()
}

fn typed(key: &str) -> ItemDraft<'_> {
    ItemDraft {
        kind: Kind::Todo,
        title: "Water the made-up plants",
        why: "You added this",
        rule: "typed",
        owner: Owner::Me,
        account: None,
        external: None,
        subject: None,
        dedupe_key: key,
        due_at: None,
        action: Action::None,
        classification: "synthetic",
        origin: Origin::Typed,
    }
}

fn proposal(key: &str) -> ItemDraft<'_> {
    ItemDraft { kind: Kind::FollowUp, rule: "followup", origin: Origin::Outside, ..typed(key) }
}

fn view(s: &Store, id: i64) -> ItemView {
    s.list_items().unwrap().into_iter().find(|i| i.id == id).expect("item is listed")
}

/// (event, via, from, to) of one item, oldest first.
fn events(dir: &Path, id: i64) -> Vec<(String, String, Option<String>, String)> {
    let c = side(dir);
    let mut st = c
        .prepare("SELECT event, via, from_state, to_state FROM item_events WHERE item = ?1 ORDER BY id")
        .unwrap();
    let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap();
    rows.map(|r| r.unwrap()).collect()
}

/// A new item driven into `state` by the officer.
fn item_in(s: &mut Store, key: &str, state: State) -> i64 {
    let draft = if state == State::Proposed { proposal(key) } else { typed(key) };
    let id = s.upsert_item(&draft, Via::Shell, 1).unwrap();
    let step = match state {
        State::Proposed | State::Open => None,
        State::Snoozed => Some(ItemEvent::Snooze { until: 500 }),
        State::Done => Some(ItemEvent::Done),
        State::Dismissed => Some(ItemEvent::Dismiss),
        State::Expired => Some(ItemEvent::Expire),
    };
    if let Some(e) = step {
        s.apply(id, e, Via::Shell, None, 2).unwrap();
    }
    assert_eq!(view(s, id).state, state);
    id
}

/// One row of the TD 2A table: the item moves, and one event records the move.
fn moves(name: &str, from: State, event: ItemEvent, to: State, recorded: &str) {
    let d = tmp(name);
    let mut s = open(&d);
    let id = item_in(&mut s, "k", from);
    let before = events(&d, id).len();
    assert_eq!(s.apply(id, event, Via::Shell, None, 3).unwrap(), to);
    assert_eq!(view(&s, id).state, to);
    let after = events(&d, id);
    assert_eq!(after.len(), before + 1);
    assert_eq!(
        after.last().unwrap(),
        &(recorded.to_string(), "shell".to_string(), Some(from.as_str().to_string()), to.as_str().to_string())
    );
}

#[test]
fn proposed_to_open_when_accepted() {
    moves("p-open", State::Proposed, ItemEvent::Accept, State::Open, "accepted");
}

#[test]
fn proposed_to_dismissed() {
    moves("p-dis", State::Proposed, ItemEvent::Dismiss, State::Dismissed, "dismissed");
}

#[test]
fn proposed_to_expired() {
    moves("p-exp", State::Proposed, ItemEvent::Expire, State::Expired, "expired");
}

#[test]
fn open_to_snoozed_keeps_the_snooze_time() {
    moves("o-snz", State::Open, ItemEvent::Snooze { until: 500 }, State::Snoozed, "snoozed");
    let d = tmp("snz-time");
    let mut s = open(&d);
    let id = item_in(&mut s, "k", State::Snoozed);
    assert_eq!(view(&s, id).snooze_until, Some(500));
}

#[test]
fn snoozed_to_open_on_wake_clears_the_snooze_time() {
    moves("s-wake", State::Snoozed, ItemEvent::Wake, State::Open, "woken");
    let d = tmp("wake-time");
    let mut s = open(&d);
    let id = item_in(&mut s, "k", State::Snoozed);
    s.apply(id, ItemEvent::Wake, Via::Rule, None, 600).unwrap();
    assert_eq!(view(&s, id).snooze_until, None);
}

#[test]
fn open_and_snoozed_to_done() {
    moves("o-done", State::Open, ItemEvent::Done, State::Done, "done");
    moves("s-done", State::Snoozed, ItemEvent::Done, State::Done, "done");
}

#[test]
fn open_and_snoozed_to_dismissed() {
    moves("o-dis", State::Open, ItemEvent::Dismiss, State::Dismissed, "dismissed");
    moves("s-dis", State::Snoozed, ItemEvent::Dismiss, State::Dismissed, "dismissed");
}

#[test]
fn open_and_snoozed_to_expired() {
    moves("o-exp", State::Open, ItemEvent::Expire, State::Expired, "expired");
    moves("s-exp", State::Snoozed, ItemEvent::Expire, State::Expired, "expired");
}

/// Every pair of state and event: exactly the TD 2A rows are allowed.
#[test]
fn next_state_allows_the_table_and_nothing_else() {
    use ItemEvent as E;
    use State::*;
    let allowed = [
        (Proposed, E::Accept, Open),
        (Proposed, E::Dismiss, Dismissed),
        (Proposed, E::Expire, Expired),
        (Open, E::Snooze { until: 9 }, Snoozed),
        (Snoozed, E::Wake, Open),
        (Open, E::Done, Done),
        (Snoozed, E::Done, Done),
        (Open, E::Dismiss, Dismissed),
        (Snoozed, E::Dismiss, Dismissed),
        (Open, E::Expire, Expired),
        (Snoozed, E::Expire, Expired),
    ];
    for from in [Proposed, Open, Snoozed, Done, Dismissed, Expired] {
        for e in [E::Accept, E::Dismiss, E::Expire, E::Snooze { until: 9 }, E::Wake, E::Done, E::Undo] {
            let want = allowed.iter().find(|(f, ev, _)| *f == from && *ev == e).map(|(_, _, to)| *to);
            assert_eq!(next_state(from, &e), want, "{from:?} {e:?}");
        }
    }
}

#[test]
fn a_refused_transition_changes_nothing() {
    let d = tmp("refused");
    let mut s = open(&d);
    let cases = [
        (State::Proposed, ItemEvent::Snooze { until: 9 }),
        (State::Proposed, ItemEvent::Done),
        (State::Open, ItemEvent::Undo),
        (State::Proposed, ItemEvent::Undo),
        (State::Snoozed, ItemEvent::Undo),
        (State::Expired, ItemEvent::Accept),
        (State::Expired, ItemEvent::Dismiss),
        (State::Expired, ItemEvent::Expire),
        (State::Expired, ItemEvent::Snooze { until: 9 }),
        (State::Expired, ItemEvent::Wake),
        (State::Expired, ItemEvent::Done),
        (State::Expired, ItemEvent::Undo),
    ];
    for (n, (from, event)) in cases.into_iter().enumerate() {
        let key = format!("k{n}");
        let id = item_in(&mut s, &key, from);
        let (item, history) = (view(&s, id), events(&d, id));
        assert!(s.apply(id, event, Via::Shell, None, 3).is_err(), "{from:?} {event:?}");
        assert_eq!(view(&s, id), item);
        assert_eq!(events(&d, id), history);
    }
    assert!(s.apply(999, ItemEvent::Done, Via::Shell, None, 3).is_err(), "no such item");
}

#[test]
fn undo_returns_done_and_dismissed_items_to_their_earlier_state() {
    let d = tmp("undo");
    let mut s = open(&d);
    let cases = [
        (State::Open, ItemEvent::Done),
        (State::Snoozed, ItemEvent::Done),
        (State::Open, ItemEvent::Dismiss),
        (State::Snoozed, ItemEvent::Dismiss),
        (State::Proposed, ItemEvent::Dismiss),
    ];
    for (n, (from, close)) in cases.into_iter().enumerate() {
        let key = format!("k{n}");
        let id = item_in(&mut s, &key, from);
        let closed = s.apply(id, close, Via::Shell, None, 3).unwrap();
        assert_eq!(s.apply(id, ItemEvent::Undo, Via::Shell, None, 4).unwrap(), from);
        let item = view(&s, id);
        assert_eq!(item.state, from);
        // A snoozed item comes back with the time it was snoozed to, so it can still wake.
        assert_eq!(item.snooze_until, (from == State::Snoozed).then_some(500));
        assert_eq!(
            events(&d, id).last().unwrap(),
            &("undone".into(), "shell".into(), Some(closed.as_str().into()), from.as_str().into())
        );
    }
}

#[test]
fn undo_goes_back_to_where_the_latest_close_came_from() {
    let d = tmp("undo-latest");
    let mut s = open(&d);
    let id = item_in(&mut s, "k", State::Open);
    s.apply(id, ItemEvent::Done, Via::Shell, None, 2).unwrap();
    s.apply(id, ItemEvent::Undo, Via::Shell, None, 3).unwrap();
    s.apply(id, ItemEvent::Snooze { until: 700 }, Via::Shell, None, 4).unwrap();
    s.apply(id, ItemEvent::Done, Via::Shell, None, 5).unwrap();
    assert_eq!(s.apply(id, ItemEvent::Undo, Via::Shell, None, 6).unwrap(), State::Snoozed);
}

#[test]
fn only_the_officer_can_undo() {
    let d = tmp("undo-who");
    let mut s = open(&d);
    let id = item_in(&mut s, "k", State::Dismissed);
    for via in [Via::Rule, Via::Assistant] {
        assert!(s.apply(id, ItemEvent::Undo, via, Some("made-up reason"), 3).is_err(), "{via:?}");
    }
    assert_eq!(view(&s, id).state, State::Dismissed);
    assert_eq!(s.apply(id, ItemEvent::Undo, Via::Channel, None, 4).unwrap(), State::Open);
}

#[test]
fn only_the_officer_can_accept() {
    let d = tmp("accept-who");
    let mut s = open(&d);
    let id = item_in(&mut s, "k", State::Proposed);
    let before = events(&d, id);
    for via in [Via::Rule, Via::Assistant, Via::Sync] {
        let got = s.apply(id, ItemEvent::Accept, via, Some("made-up reason"), 3);
        assert!(got.is_err(), "{via:?} accepted a proposal: {got:?}");
    }
    assert_eq!(view(&s, id).state, State::Proposed);
    assert_eq!(events(&d, id), before);
    assert!(s.schedule_notification(id, 9).is_err());
    for (key, via) in [("shell", Via::Shell), ("channel", Via::Channel)] {
        let id = item_in(&mut s, key, State::Proposed);
        assert_eq!(s.apply(id, ItemEvent::Accept, via, None, 4).unwrap(), State::Open);
    }
}

#[test]
fn a_rule_close_records_why_and_the_list_shows_it() {
    let d = tmp("why");
    let mut s = open(&d);
    let by_rule = item_in(&mut s, "a", State::Open);
    // The assistant can only close what it proposed itself (#201).
    let by_assistant = s.upsert_item(&proposal("b"), Via::Assistant, 1).unwrap();
    let by_officer = item_in(&mut s, "c", State::Open);
    s.apply(by_rule, ItemEvent::Done, Via::Rule, Some("the run finished"), 3).unwrap();
    s.apply(by_assistant, ItemEvent::Expire, Via::Assistant, Some("a newer one replaced it"), 3).unwrap();
    s.apply(by_officer, ItemEvent::Done, Via::Shell, None, 3).unwrap();
    assert_eq!(view(&s, by_rule).close_reason.as_deref(), Some("the run finished"));
    assert_eq!(view(&s, by_assistant).close_reason.as_deref(), Some("a newer one replaced it"));
    assert_eq!(view(&s, by_officer).close_reason, None);
    // Reopened, the item no longer has a close reason; closed again by the officer, the old one stays gone.
    s.apply(by_rule, ItemEvent::Undo, Via::Shell, None, 4).unwrap();
    assert_eq!(view(&s, by_rule).close_reason, None);
    s.apply(by_rule, ItemEvent::Done, Via::Shell, None, 5).unwrap();
    assert_eq!(view(&s, by_rule).close_reason, None);
}

#[test]
fn a_rule_or_the_assistant_cannot_close_without_saying_why() {
    let d = tmp("no-why");
    let mut s = open(&d);
    let id = item_in(&mut s, "k", State::Open);
    for via in [Via::Rule, Via::Assistant] {
        for event in [ItemEvent::Done, ItemEvent::Dismiss, ItemEvent::Expire] {
            for reason in [None, Some(""), Some("  ")] {
                assert!(s.apply(id, event, via, reason, 3).is_err(), "{via:?} {event:?} {reason:?}");
            }
        }
    }
    assert_eq!(view(&s, id).state, State::Open);
    assert_eq!(events(&d, id).len(), 1);
}

#[test]
fn starting_state_comes_from_origin_not_the_caller() {
    let d = tmp("start");
    let mut s = open(&d);
    use Kind::*;
    let mut n = 0;
    for kind in [Todo, TaskDue, Unfinished, NeedsCheck, FollowUp, Idea, Update] {
        for origin in [Origin::Typed, Origin::UserScheduled, Origin::Proposed, Origin::Outside] {
            n += 1;
            let key = format!("k{n}");
            let id = s.upsert_item(&ItemDraft { kind, origin, ..typed(&key) }, Via::Rule, 1).unwrap();
            let want = if matches!(origin, Origin::Typed | Origin::UserScheduled)
                && !matches!(kind, FollowUp | Idea | Update)
            {
                State::Open
            } else {
                State::Proposed
            };
            assert_eq!(view(&s, id).state, want, "{kind:?} {origin:?}");
        }
    }
}

#[test]
fn an_item_reads_back_with_its_fields() {
    let d = tmp("fields");
    let mut s = open(&d);
    let id = s
        .upsert_item(
            &ItemDraft {
                kind: Kind::TaskDue,
                rule: "task_due",
                account: Some("made-up-account"),
                external: Some("made-up-provider-id"),
                subject: Some("tsk_1"),
                due_at: Some(900),
                action: Action::OpenTask("tsk_1".into()),
                classification: "personal",
                origin: Origin::UserScheduled,
                ..typed("due:tsk_1:2026-12-07")
            },
            Via::Rule,
            1,
        )
        .unwrap();
    assert_eq!(
        view(&s, id),
        ItemView {
            id,
            kind: Kind::TaskDue,
            title: "Water the made-up plants".into(),
            why: "You added this".into(),
            rule: "task_due".into(),
            account: Some("made-up-account".into()),
            owner: Owner::Me,
            work: None,
            state: State::Open,
            due_at: Some(900),
            snooze_until: None,
            action: Action::OpenTask("tsk_1".into()),
            classification: "personal".into(),
            close_reason: None,
        }
    );
    assert_eq!(events(&d, id), vec![("created".into(), "rule".into(), None, "open".into())]);
}

#[test]
fn every_action_and_classification_round_trips() {
    let d = tmp("actions");
    let mut s = open(&d);
    let r = || "made-up-ref".to_string();
    let actions = [
        Action::None,
        Action::OpenTask(r()),
        Action::OpenListRun(r()),
        Action::Draft(r()),
        Action::OpenLink(r()),
        Action::BuildDashboard(r()),
        Action::RecordTask(r()),
        Action::SetSchedule(r()),
    ];
    for (n, action) in actions.into_iter().enumerate() {
        let key = format!("a{n}");
        let id = s.upsert_item(&ItemDraft { action: action.clone(), ..typed(&key) }, Via::Shell, 1).unwrap();
        assert_eq!(view(&s, id).action, action);
    }
    for level in companion_shell::chat::OFFICER_LEVELS.into_iter().chain(["personal", "synthetic", "unknown"]) {
        let id = s.upsert_item(&ItemDraft { classification: level, ..typed(level) }, Via::Shell, 1).unwrap();
        assert_eq!(view(&s, id).classification, level);
    }
}

#[test]
fn the_assistants_item_has_a_work_status_and_the_officers_does_not() {
    let d = tmp("work");
    let mut s = open(&d);
    let mine = s.upsert_item(&typed("mine"), Via::Shell, 1).unwrap();
    let theirs = s
        .upsert_item(&ItemDraft { owner: Owner::Assistant, origin: Origin::Proposed, ..typed("theirs") }, Via::Assistant, 1)
        .unwrap();
    assert_eq!((view(&s, mine).owner, view(&s, mine).work), (Owner::Me, None));
    assert_eq!((view(&s, theirs).owner, view(&s, theirs).work), (Owner::Assistant, Some(Work::NotStarted)));
    // Accepting a proposal does not start the work.
    s.apply(theirs, ItemEvent::Accept, Via::Shell, None, 2).unwrap();
    assert_eq!(view(&s, theirs).work, Some(Work::NotStarted));
    // The schema holds the same rule against any other writer.
    let c = side(&d);
    for sql in [
        "UPDATE items SET work = 'working' WHERE owner = 'me'",
        "UPDATE items SET work = NULL WHERE owner = 'assistant'",
        "UPDATE items SET work = 'sleeping' WHERE owner = 'assistant'",
        "UPDATE items SET state = 'closed'",
        "UPDATE items SET action = 'run_task', action_ref = 'x'",
        "UPDATE items SET action = 'open_task'",
        "UPDATE items SET classification = 'public'",
    ] {
        assert!(c.execute(sql, []).is_err(), "{sql}");
    }
}

#[test]
fn a_draft_that_is_incomplete_or_outside_the_closed_sets_is_refused() {
    let d = tmp("bad");
    let mut s = open(&d);
    for bad in [
        ItemDraft { classification: "public", ..typed("k") },
        ItemDraft { classification: "", ..typed("k") },
        ItemDraft { title: " ", ..typed("k") },
        ItemDraft { why: "", ..typed("k") },
        ItemDraft { rule: "", ..typed("k") },
        typed(""),
        ItemDraft { action: Action::OpenTask(String::new()), ..typed("k") },
    ] {
        let err = s.upsert_item(&bad, Via::Shell, 1).unwrap_err().to_string();
        assert!(!err.contains("made-up"), "an error carried item text: {err}");
    }
    assert_eq!(count(&d, "SELECT count(*) FROM items"), 0);
    assert_eq!(count(&d, "SELECT count(*) FROM item_events"), 0);
}

#[test]
fn upserting_twice_leaves_one_item_and_one_created_event() {
    let d = tmp("twice");
    let mut s = open(&d);
    let first = s.upsert_item(&typed("todo:1"), Via::Shell, 1).unwrap();
    // Another row in between, so a stale last insert id would be caught.
    s.upsert_item(&typed("todo:2"), Via::Shell, 2).unwrap();
    let again = ItemDraft {
        title: "Second made-up title",
        why: "Second made-up reason",
        due_at: Some(50),
        action: Action::OpenLink("https://example.invalid".into()),
        ..typed("todo:1")
    };
    assert_eq!(s.upsert_item(&again, Via::Rule, 3).unwrap(), first);
    assert_eq!(count(&d, "SELECT count(*) FROM items WHERE dedupe_key = 'todo:1'"), 1);
    assert_eq!(events(&d, first).len(), 1);
    let item = view(&s, first);
    assert_eq!(item.title, "Second made-up title");
    assert_eq!(item.why, "Second made-up reason");
    assert_eq!(item.due_at, Some(50));
    assert_eq!(item.action, Action::OpenLink("https://example.invalid".into()));
}

#[test]
fn an_upsert_never_changes_the_state() {
    let d = tmp("upsert-state");
    let mut s = open(&d);
    for (n, state) in [State::Proposed, State::Open, State::Snoozed].into_iter().enumerate() {
        let key = format!("k{n}");
        let id = item_in(&mut s, &key, state);
        let history = events(&d, id);
        // A draft whose origin would start it the other way.
        let draft = if state == State::Proposed { typed(&key) } else { proposal(&key) };
        s.upsert_item(&draft, Via::Rule, 9).unwrap();
        assert_eq!(view(&s, id).state, state);
        assert_eq!(events(&d, id), history);
    }
}

#[test]
fn an_upsert_stores_a_new_classification() {
    let d = tmp("reclass");
    let mut s = open(&d);
    let id = s.upsert_item(&typed("k"), Via::Shell, 1).unwrap();
    s.upsert_item(&ItemDraft { classification: "unknown", ..typed("k") }, Via::Rule, 2).unwrap();
    assert_eq!(view(&s, id).classification, "unknown");
}

#[test]
fn a_closed_key_is_left_alone_and_a_dismissed_one_returns_only_by_undo() {
    let d = tmp("closed");
    let mut s = open(&d);
    for (n, state) in [State::Dismissed, State::Done, State::Expired].into_iter().enumerate() {
        let key = format!("k{n}");
        let id = item_in(&mut s, &key, state);
        let (item, history) = (view(&s, id), events(&d, id));
        let again = ItemDraft { title: "A new made-up title", classification: "personal", ..typed(&key) };
        assert_eq!(s.upsert_item(&again, Via::Rule, 9).unwrap(), id);
        assert_eq!(view(&s, id), item);
        assert_eq!(events(&d, id), history);
        if state == State::Dismissed {
            s.apply(id, ItemEvent::Undo, Via::Shell, None, 10).unwrap();
            assert_eq!(view(&s, id).state, State::Open);
        }
    }
}

#[test]
fn item_events_are_append_only() {
    let d = tmp("append");
    let mut s = open(&d);
    let id = item_in(&mut s, "k", State::Done);
    let history = events(&d, id);
    let c = side(&d);
    assert!(c.execute("UPDATE item_events SET reason = 'rewritten'", []).is_err());
    assert!(c.execute("DELETE FROM item_events", []).is_err());
    assert_eq!(events(&d, id), history);
}

fn notification_states(dir: &Path, id: i64) -> Vec<String> {
    let c = side(dir);
    let mut st = c.prepare("SELECT state FROM notifications WHERE item = ?1 ORDER BY id").unwrap();
    let rows = st.query_map([id], |r| r.get(0)).unwrap();
    rows.map(|r| r.unwrap()).collect()
}

#[test]
fn only_an_open_or_snoozed_item_gets_a_notification() {
    let d = tmp("notify");
    let mut s = open(&d);
    for (n, state) in
        [State::Proposed, State::Open, State::Snoozed, State::Done, State::Dismissed, State::Expired]
            .into_iter()
            .enumerate()
    {
        let key = format!("k{n}");
        let id = item_in(&mut s, &key, state);
        let allowed = matches!(state, State::Open | State::Snoozed);
        assert_eq!(s.schedule_notification(id, 100).is_ok(), allowed, "{state:?}");
        assert_eq!(notification_states(&d, id).len(), usize::from(allowed));
    }
    assert!(s.schedule_notification(999, 100).is_err(), "no such item");
}

#[test]
fn the_schema_refuses_a_scheduled_notification_for_a_proposed_item() {
    let d = tmp("notify-sql");
    let mut s = open(&d);
    let proposed = item_in(&mut s, "p", State::Proposed);
    let opened = item_in(&mut s, "o", State::Open);
    let n = s.schedule_notification(opened, 100).unwrap();
    let c = side(&d);
    let insert = "INSERT INTO notifications (item, fire_at, state) VALUES (?1, 1, 'scheduled')";
    assert!(c.execute(insert, [proposed]).is_err());
    // Nor can an existing one be moved onto it, or a cancelled one revived on it.
    assert!(c.execute("UPDATE notifications SET item = ?1 WHERE id = ?2", [proposed, n]).is_err());
    c.execute("INSERT INTO notifications (item, fire_at, state) VALUES (?1, 1, 'cancelled')", [proposed]).unwrap();
    assert!(c.execute("UPDATE notifications SET state = 'scheduled' WHERE item = ?1", [proposed]).is_err());
}

#[test]
fn closing_an_item_cancels_its_notifications_and_snoozing_does_not() {
    let d = tmp("cancel");
    let mut s = open(&d);
    for (n, close) in [ItemEvent::Done, ItemEvent::Dismiss, ItemEvent::Expire].into_iter().enumerate() {
        let key = format!("k{n}");
        let other = item_in(&mut s, &format!("other{n}"), State::Open);
        s.schedule_notification(other, 100).unwrap();
        let id = item_in(&mut s, &key, State::Open);
        s.schedule_notification(id, 100).unwrap();
        s.apply(id, ItemEvent::Snooze { until: 200 }, Via::Shell, None, 2).unwrap();
        assert_eq!(notification_states(&d, id), ["scheduled"]);
        s.apply(id, close, Via::Shell, None, 3).unwrap();
        assert_eq!(notification_states(&d, id), ["cancelled"]);
        assert_eq!(notification_states(&d, other), ["scheduled"]);
    }
}

const DAY: i64 = 86_400;

/// An item with every text field filled, closed at time 0 with a reason, with a notification.
fn closed_with_text(s: &mut Store, key: &str, close: ItemEvent) -> i64 {
    let draft = ItemDraft {
        account: Some("made-up-account"),
        external: Some("made-up-provider-id"),
        subject: Some("made-up-subject"),
        action: Action::OpenLink("https://example.invalid/made-up".into()),
        ..typed(key)
    };
    let id = s.upsert_item(&draft, Via::Shell, 0).unwrap();
    s.schedule_notification(id, 5).unwrap();
    s.apply(id, close, Via::Rule, Some("made-up reason"), 0).unwrap();
    id
}

#[test]
fn the_purge_removes_the_text_after_90_days_and_keeps_the_key() {
    let d = tmp("purge");
    let mut s = open(&d);
    let ids: Vec<i64> = [ItemEvent::Done, ItemEvent::Dismiss, ItemEvent::Expire]
        .into_iter()
        .enumerate()
        .map(|(n, close)| closed_with_text(&mut s, &format!("k{n}"), close))
        .collect();
    assert_eq!(s.purge_items(91 * DAY, 90).unwrap(), 3);
    assert!(s.list_items().unwrap().is_empty());
    assert_eq!(
        count(
            &d,
            "SELECT count(*) FROM items WHERE title = '' AND why = '' AND account IS NULL AND external IS NULL
               AND subject IS NULL AND action = 'none' AND action_ref IS NULL AND purged_at IS NOT NULL
               AND dedupe_key IN ('k0', 'k1', 'k2') AND rule = 'typed'"
        ),
        3
    );
    assert_eq!(count(&d, "SELECT count(*) FROM item_events"), 0);
    assert_eq!(count(&d, "SELECT count(*) FROM notifications"), 0);
    assert_eq!(count(&d, "SELECT count(*) FROM items WHERE state IN ('done', 'dismissed', 'expired')"), 3);
    assert_eq!(s.purge_items(200 * DAY, 90).unwrap(), 0, "a second run changes nothing");
    for (n, id) in ids.into_iter().enumerate() {
        // The key still holds: writing it again brings nothing back, and nothing can move it.
        assert_eq!(s.upsert_item(&typed(&format!("k{n}")), Via::Rule, 92 * DAY).unwrap(), id);
        assert!(s.apply(id, ItemEvent::Undo, Via::Shell, None, 92 * DAY).is_err());
        assert!(s.schedule_notification(id, 93 * DAY).is_err());
    }
    assert!(s.list_items().unwrap().is_empty());
    assert_eq!(count(&d, "SELECT count(*) FROM items"), 3);
    assert_eq!(count(&d, "SELECT count(*) FROM items WHERE title <> ''"), 0);
    assert_eq!(count(&d, "SELECT count(*) FROM item_events"), 0);
}

#[test]
fn the_purge_leaves_recent_and_live_items_alone() {
    let d = tmp("purge-keep");
    let mut s = open(&d);
    let recent = s.upsert_item(&typed("recent"), Via::Shell, 0).unwrap();
    s.apply(recent, ItemEvent::Done, Via::Shell, None, 61 * DAY).unwrap();
    // Closed exactly 90 days before the purge: not yet older than the limit.
    let edge = s.upsert_item(&typed("edge"), Via::Shell, 0).unwrap();
    s.apply(edge, ItemEvent::Done, Via::Shell, None, DAY).unwrap();
    for (n, state) in [State::Proposed, State::Open, State::Snoozed].into_iter().enumerate() {
        item_in(&mut s, &format!("live{n}"), state);
    }
    let before = s.list_items().unwrap();
    assert_eq!(s.purge_items(91 * DAY, 90).unwrap(), 0);
    assert_eq!(s.list_items().unwrap(), before);
    s.apply(recent, ItemEvent::Undo, Via::Shell, None, 91 * DAY).unwrap();
    assert_eq!(view(&s, recent).state, State::Open);
}

#[test]
fn the_purge_refuses_a_retention_of_zero_days() {
    let d = tmp("purge-zero");
    let mut s = open(&d);
    let id = closed_with_text(&mut s, "k", ItemEvent::Done);
    assert!(s.purge_items(91 * DAY, 0).is_err());
    assert_eq!(view(&s, id).title, "Water the made-up plants");
}

// Who may move an item (#201, TD 2A). A refused call changes nothing: same row, no new event.

/// The whole row and its history, to compare before and after a refused or ignored call.
fn snapshot(s: &Store, d: &Path, id: i64) -> (ItemView, usize) {
    (view(s, id), events(d, id).len())
}

#[test]
fn the_assistant_cannot_create_an_open_item() {
    let d = tmp("assistant-typed");
    let mut s = open(&d);
    assert!(s.upsert_item(&typed("k"), Via::Assistant, 1).is_err());
    assert_eq!(count(&d, "SELECT count(*) FROM items"), 0);
    assert_eq!(count(&d, "SELECT count(*) FROM item_events"), 0);
    // A reminder about the officer's own work also starts open, so it is refused too.
    let scheduled = ItemDraft { origin: Origin::UserScheduled, ..typed("rk") };
    assert!(s.upsert_item(&scheduled, Via::Assistant, 1).is_err());
    assert_eq!(count(&d, "SELECT count(*) FROM items"), 0);
    assert_eq!(count(&d, "SELECT count(*) FROM item_events"), 0);
    // It can still propose.
    let id = s.upsert_item(&proposal("p"), Via::Assistant, 1).unwrap();
    assert_eq!(view(&s, id).state, State::Proposed);
    // And it cannot slip a typed draft onto an existing key either.
    let before = snapshot(&s, &d, id);
    assert!(s.upsert_item(&typed("p"), Via::Assistant, 2).is_err());
    assert_eq!(snapshot(&s, &d, id), before);
}

#[test]
fn sync_cannot_undo_a_dismissal() {
    let d = tmp("sync-undo");
    let mut s = open(&d);
    let id = item_in(&mut s, "k", State::Dismissed);
    let before = snapshot(&s, &d, id);
    assert!(s.apply(id, ItemEvent::Undo, Via::Sync, None, 3).is_err());
    assert_eq!(snapshot(&s, &d, id), before);
    assert_eq!(view(&s, id).state, State::Dismissed);
    // A sync of the same key does not bring it back either.
    s.upsert_item(&typed("k"), Via::Sync, 4).unwrap();
    assert_eq!(snapshot(&s, &d, id), before);
}

#[test]
fn sync_can_reopen_a_done_item() {
    let d = tmp("sync-reopen");
    let mut s = open(&d);
    let id = item_in(&mut s, "k", State::Done);
    assert_eq!(s.apply(id, ItemEvent::Undo, Via::Sync, None, 3).unwrap(), State::Open);
    assert_eq!(events(&d, id).last().unwrap().1, "sync");
}

#[test]
fn the_assistant_cannot_rewrite_a_typed_todo() {
    let d = tmp("assistant-rewrite");
    let mut s = open(&d);
    for (key, via) in [("shell", Via::Shell), ("channel", Via::Channel), ("sync", Via::Sync)] {
        let id = s.upsert_item(&ItemDraft { due_at: Some(10), ..typed(key) }, via, 1).unwrap();
        let before = snapshot(&s, &d, id);
        let rewrite = ItemDraft {
            title: "A different made-up title",
            why: "A different made-up reason",
            due_at: Some(99),
            classification: "unknown",
            origin: Origin::Proposed,
            ..typed(key)
        };
        assert_eq!(s.upsert_item(&rewrite, Via::Assistant, 2).unwrap(), id);
        assert_eq!(snapshot(&s, &d, id), before, "{key}");
    }
    // An item the assistant made is still its own to update.
    let id = s.upsert_item(&proposal("own"), Via::Assistant, 1).unwrap();
    s.upsert_item(&ItemDraft { title: "Reworded", ..proposal("own") }, Via::Assistant, 2).unwrap();
    assert_eq!(view(&s, id).title, "Reworded");
}

#[test]
fn wake_before_the_snooze_time_is_refused() {
    let d = tmp("early-wake");
    let mut s = open(&d);
    let id = item_in(&mut s, "k", State::Snoozed); // until 500
    let before = snapshot(&s, &d, id);
    for via in [Via::Rule, Via::Assistant, Via::Sync] {
        assert!(s.apply(id, ItemEvent::Wake, via, None, 499).is_err(), "{via:?}");
    }
    assert_eq!(snapshot(&s, &d, id), before);
    assert_eq!(s.apply(id, ItemEvent::Wake, Via::Rule, None, 500).unwrap(), State::Open);
    // The officer undoing their own snooze (the list's "Undo snooze") may wake it early.
    let id = item_in(&mut s, "u", State::Snoozed);
    assert_eq!(s.apply(id, ItemEvent::Wake, Via::Shell, None, 10).unwrap(), State::Open);
}

#[test]
fn snooze_into_the_past_is_refused() {
    let d = tmp("past-snooze");
    let mut s = open(&d);
    let id = item_in(&mut s, "k", State::Open);
    let before = snapshot(&s, &d, id);
    for until in [3, 2] {
        assert!(s.apply(id, ItemEvent::Snooze { until }, Via::Shell, None, 3).is_err(), "{until}");
    }
    assert_eq!(snapshot(&s, &d, id), before);
    assert_eq!(s.apply(id, ItemEvent::Snooze { until: 4 }, Via::Shell, None, 3).unwrap(), State::Snoozed);
}

#[test]
fn the_assistant_cannot_move_the_officers_todo() {
    let d = tmp("assistant-move");
    let mut s = open(&d);
    for (n, from) in [State::Open, State::Snoozed].into_iter().enumerate() {
        let id = item_in(&mut s, &format!("k{n}"), from);
        let before = snapshot(&s, &d, id);
        let events_tried = [ItemEvent::Snooze { until: 900 }, ItemEvent::Dismiss, ItemEvent::Expire];
        for event in events_tried {
            let got = s.apply(id, event, Via::Assistant, Some("made-up reason"), 3);
            assert!(got.is_err(), "{from:?} {event:?}: {got:?}");
        }
        assert_eq!(snapshot(&s, &d, id), before);
    }
    // A proposal the assistant made is its own: it can still close it, with a reason.
    let mine = s.upsert_item(&proposal("mine"), Via::Assistant, 1).unwrap();
    assert_eq!(s.apply(mine, ItemEvent::Expire, Via::Assistant, Some("made-up reason"), 3).unwrap(), State::Expired);
}

// ---- Updates expire at 14 days and never notify (#181, TD 2A and 2D) ----

fn update_draft(key: &str) -> ItemDraft<'_> {
    ItemDraft {
        kind: Kind::Update,
        title: "A made-up article",
        why: "From a made-up feed",
        rule: "feed",
        subject: Some("https://feed.example/rss"),
        action: Action::OpenLink("https://feed.example/a".into()),
        classification: "personal",
        origin: Origin::Outside,
        ..typed(key)
    }
}

/// An update added at `t0`, moved into `state` by the officer.
fn update_in(s: &mut Store, key: &str, state: State, t0: i64) -> i64 {
    let id = s.upsert_item(&update_draft(key), Via::Rule, t0).unwrap();
    match state {
        State::Proposed => {}
        State::Open => {
            s.apply(id, ItemEvent::Accept, Via::Shell, None, t0).unwrap();
        }
        State::Snoozed => {
            s.apply(id, ItemEvent::Accept, Via::Shell, None, t0).unwrap();
            s.apply(id, ItemEvent::Snooze { until: t0 + 30 * DAY }, Via::Shell, None, t0 + 1).unwrap();
        }
        _ => unreachable!(),
    }
    id
}

#[test]
fn update_stays_at_13_days_23_hours() {
    let d = tmp("upd-13");
    let mut s = open(&d);
    let t0 = 1_000_000;
    let id = update_in(&mut s, "u", State::Proposed, t0);
    assert_eq!(s.expire_updates(t0 + 14 * DAY - 3600).unwrap(), 0);
    assert_eq!(view(&s, id).state, State::Proposed);
}

#[test]
fn update_expires_at_14_days_from_each_open_state() {
    for (n, from) in [State::Proposed, State::Open, State::Snoozed].into_iter().enumerate() {
        let d = tmp(&format!("upd-14-{n}"));
        let mut s = open(&d);
        let t0 = 1_000_000;
        let id = update_in(&mut s, "u", from, t0);
        assert_eq!(s.expire_updates(t0 + 14 * DAY).unwrap(), 1, "{from:?}");
        let v = view(&s, id);
        assert_eq!(v.state, State::Expired, "{from:?}");
        assert!(v.close_reason.is_some_and(|r| !r.is_empty()), "an expiry says why");
        // Running it again changes nothing.
        assert_eq!(s.expire_updates(t0 + 15 * DAY).unwrap(), 0);
    }
}

#[test]
fn a_todo_of_any_age_stays() {
    let d = tmp("upd-todo");
    let mut s = open(&d);
    let a = s.upsert_item(&typed("a"), Via::Shell, 1).unwrap();
    let b = s.upsert_item(&proposal("b"), Via::Rule, 1).unwrap();
    assert_eq!(s.expire_updates(1 + 400 * DAY).unwrap(), 0);
    assert_eq!(view(&s, a).state, State::Open);
    assert_eq!(view(&s, b).state, State::Proposed);
}

#[test]
fn a_closed_update_is_left_alone() {
    let d = tmp("upd-closed");
    let mut s = open(&d);
    let id = update_in(&mut s, "u", State::Open, 1_000_000);
    s.apply(id, ItemEvent::Done, Via::Shell, None, 1_000_100).unwrap();
    assert_eq!(s.expire_updates(1_000_000 + 20 * DAY).unwrap(), 0);
    assert_eq!(view(&s, id).state, State::Done);
}

#[test]
fn the_database_refuses_a_scheduled_notification_for_an_update() {
    let d = tmp("upd-trigger");
    let mut s = open(&d);
    let id = update_in(&mut s, "u", State::Open, 1_000_000);
    assert!(s.schedule_notification(id, 2_000_000).is_err());
    let todo = s.upsert_item(&typed("t"), Via::Shell, 1).unwrap();
    assert!(s.schedule_notification(todo, 2_000_000).is_ok(), "other kinds keep their behaviour");
    // A writer that bypasses `Store` is stopped by the trigger too.
    let got = side(&d).execute(
        "INSERT INTO notifications (item, fire_at, state) VALUES (?1, 5, 'scheduled')",
        [id],
    );
    assert!(got.is_err());
}
