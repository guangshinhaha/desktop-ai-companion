//! Repeating to-dos and mute (#164, TD 2B). Made-up titles, a fixed key and a fake clock.

use companion_shell::rules::{current_occurrence, Date, Every, FixedZone, LocalZone, Schedule, Zone};
use companion_shell::store::*;
use companion_shell::today::{act, add_todo};
use rusqlite::Connection;
use std::path::{Path, PathBuf};

const ZONE: FixedZone = FixedZone(8 * 3600);

fn d(y: i32, m: u32, day: u32) -> Date {
    Date { y, m, d: day }
}

fn schedule(every: Every, anchor: Date) -> Schedule {
    Schedule { every, anchor, minute: 540, title: "Water the made-up plants".into(), classification: "unknown".into() }
}

#[test]
fn calendar_monthly_on_the_31st_keeps_its_anchor_through_short_months() {
    let s = schedule(Every::Monthly, d(2027, 1, 31));
    assert_eq!(current_occurrence(&s, d(2027, 1, 31)), d(2027, 1, 31));
    assert_eq!(current_occurrence(&s, d(2027, 2, 27)), d(2027, 1, 31));
    assert_eq!(current_occurrence(&s, d(2027, 2, 28)), d(2027, 2, 28));
    assert_eq!(current_occurrence(&s, d(2027, 3, 1)), d(2027, 2, 28));
    assert_eq!(current_occurrence(&s, d(2027, 3, 31)), d(2027, 3, 31));
    assert_eq!(current_occurrence(&s, d(2027, 4, 29)), d(2027, 3, 31));
    assert_eq!(current_occurrence(&s, d(2027, 4, 30)), d(2027, 4, 30));
}

#[test]
fn calendar_monthly_in_a_leap_year_uses_the_29th() {
    let s = schedule(Every::Monthly, d(2028, 1, 31));
    assert_eq!(current_occurrence(&s, d(2028, 2, 29)), d(2028, 2, 29));
    assert_eq!(current_occurrence(&s, d(2028, 2, 28)), d(2028, 1, 31));
}

#[test]
fn calendar_monthly_crosses_a_year_end() {
    let s = schedule(Every::Monthly, d(2026, 11, 15));
    assert_eq!(current_occurrence(&s, d(2027, 1, 14)), d(2026, 12, 15));
    assert_eq!(current_occurrence(&s, d(2027, 1, 15)), d(2027, 1, 15));
}

#[test]
fn calendar_weekly_across_a_month_end_and_a_year_end() {
    let s = schedule(Every::Weekly, d(2026, 12, 7)); // a Monday
    assert_eq!(current_occurrence(&s, d(2026, 12, 13)), d(2026, 12, 7));
    assert_eq!(current_occurrence(&s, d(2026, 12, 14)), d(2026, 12, 14));
    assert_eq!(current_occurrence(&s, d(2026, 12, 29)), d(2026, 12, 28));
    assert_eq!(current_occurrence(&s, d(2027, 1, 3)), d(2026, 12, 28));
    assert_eq!(current_occurrence(&s, d(2027, 1, 4)), d(2027, 1, 4));
    let n = schedule(Every::Weekly, d(2026, 11, 24));
    assert_eq!(current_occurrence(&n, d(2026, 12, 1)), d(2026, 12, 1));
}

#[test]
fn calendar_a_date_before_the_anchor_gives_the_anchor() {
    for every in [Every::Weekly, Every::Monthly] {
        let s = schedule(every, d(2027, 3, 10));
        assert_eq!(current_occurrence(&s, d(2027, 3, 1)), d(2027, 3, 10));
        assert_eq!(current_occurrence(&s, d(2026, 1, 1)), d(2027, 3, 10));
    }
}

#[test]
fn calendar_days_weekday_and_key_agree() {
    assert_eq!(d(1970, 1, 1).days(), 0);
    assert_eq!(Date::from_days(d(2028, 2, 29).days()), d(2028, 2, 29));
    assert_eq!(d(2026, 12, 7).weekday(), 0, "Monday is 0");
    assert_eq!(d(2026, 12, 13).weekday(), 6);
    assert_eq!(d(2027, 2, 3).key(), "2027-02-03");
}

#[test]
fn calendar_the_local_zone_round_trips_every_day_of_2027() {
    let zone = LocalZone;
    let mut day = d(2027, 1, 1);
    while day.y == 2027 {
        assert_eq!(zone.date_of(zone.at(day, 540)), day, "{}", day.key());
        day = Date::from_days(day.days() + 1);
    }
    let fixed = FixedZone(8 * 3600);
    assert_eq!(fixed.at(d(1970, 1, 1), 0), -8 * 3600);
    assert_eq!(fixed.date_of(fixed.at(d(2027, 2, 3), 540)), d(2027, 2, 3));
}

// MARK: the pass and mute, on a temp store with a fixed key and a fake clock

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("companion-rules-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn open(name: &str) -> (PathBuf, Store) {
    let dir = tmp(name);
    let store = Store::open(&dir.join("s.db"), &Fixed([1u8; 32])).unwrap();
    (dir, store)
}

fn side(dir: &Path) -> Connection {
    let c = Connection::open(dir.join("s.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "01".repeat(32))).unwrap();
    c
}

fn count(dir: &Path, sql: &str) -> i64 {
    side(dir).query_row(sql, [], |r| r.get(0)).unwrap()
}

/// Local 09:00 (or `hour`) on a date, in the fake zone.
fn at(y: i32, m: u32, day: u32, hour: u32) -> i64 {
    ZONE.at(d(y, m, day), hour * 60)
}

fn todo(s: &mut Store, title: &str, due: Option<i64>, now: i64) -> i64 {
    let key = format!("k:{title}");
    add_todo(s, title, due, "restricted", false, &key, now).unwrap()["added"].as_i64().unwrap()
}

fn items(s: &Store, kind: Kind) -> Vec<ItemView> {
    s.list_items().unwrap().into_iter().filter(|i| i.kind == kind).collect()
}

fn open_periods(s: &Store) -> Vec<ItemView> {
    items(s, Kind::TaskDue).into_iter().filter(|i| i.state == State::Open).collect()
}

fn period(s: &Store, due: i64) -> ItemView {
    items(s, Kind::TaskDue).into_iter().find(|i| i.due_at == Some(due)).expect("a period item")
}

fn events(dir: &Path) -> i64 {
    count(dir, "SELECT COUNT(*) FROM item_events")
}

/// A weekly series anchored Monday 7 Dec 2026, made on 1 Dec. Returns the series' subject.
fn weekly(s: &mut Store) -> String {
    let id = todo(s, "Water the made-up plants", Some(at(2026, 12, 7, 9)), at(2026, 12, 1, 9));
    s.set_schedule(id, Every::Weekly, &ZONE, at(2026, 12, 1, 9)).unwrap();
    format!("todo:{id}")
}

/// One step on the period item due at `due`.
fn act_due(s: &mut Store, due: i64, action: &str, now: i64) {
    let id = period(s, due).id;
    act(s, id, action, None, now).unwrap();
}

#[test]
fn pass_set_schedule_turns_a_future_to_do_into_one_period_item() {
    let (_d, mut s) = open("set");
    let now = at(2026, 12, 1, 9);
    let id = todo(&mut s, "Water the made-up plants", Some(at(2026, 12, 7, 9)), now);
    s.set_schedule(id, Every::Weekly, &ZONE, now).unwrap();
    let to_do = items(&s, Kind::Todo).remove(0);
    assert_eq!(to_do.state, State::Expired);
    assert_eq!(to_do.close_reason.as_deref(), Some("Now repeats every week"));
    let periods = items(&s, Kind::TaskDue);
    assert_eq!(periods.len(), 1);
    let p = &periods[0];
    assert_eq!((p.state, p.owner, p.rule.as_str()), (State::Open, Owner::Me, "task_due"));
    assert_eq!(p.title, "Water the made-up plants");
    assert_eq!(p.classification, "restricted");
    assert_eq!(p.due_at, Some(at(2026, 12, 7, 9)));
    assert_eq!(p.why, "Repeats every week");
}

#[test]
fn pass_set_schedule_on_an_overdue_to_do_gives_the_current_occurrence_at_the_same_time() {
    let (_d, mut s) = open("overdue");
    let now = at(2026, 12, 7, 15);
    let id = todo(&mut s, "Send the made-up weekly note", Some(at(2026, 11, 23, 14)), now);
    s.set_schedule(id, Every::Weekly, &ZONE, now).unwrap();
    let open = open_periods(&s);
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].due_at, Some(at(2026, 12, 7, 14)), "a later date than the to-do's, at its time of day");
}

#[test]
fn pass_set_schedule_without_a_due_date_starts_at_the_next_nine() {
    let (_d, mut s) = open("undated");
    let id = todo(&mut s, "Tidy the made-up shelf", None, at(2026, 12, 1, 8));
    s.set_schedule(id, Every::Monthly, &ZONE, at(2026, 12, 1, 8)).unwrap();
    assert_eq!(open_periods(&s)[0].due_at, Some(at(2026, 12, 1, 9)));
    let (_d2, mut late) = open("undated-late");
    let id = todo(&mut late, "Tidy the made-up shelf", None, at(2026, 12, 1, 10));
    late.set_schedule(id, Every::Monthly, &ZONE, at(2026, 12, 1, 10)).unwrap();
    assert_eq!(open_periods(&late)[0].due_at, Some(at(2026, 12, 2, 9)));
}

#[test]
fn pass_only_an_open_to_do_of_yours_can_repeat_and_only_once() {
    let (_d, mut s) = open("refuse");
    let id = todo(&mut s, "Water the made-up plants", None, at(2026, 12, 1, 9));
    act(&mut s, id, "done", None, at(2026, 12, 1, 9)).unwrap();
    let e = s.set_schedule(id, Every::Weekly, &ZONE, at(2026, 12, 1, 9)).unwrap_err().to_string();
    assert!(!e.contains("made-up"), "no item text in an error: {e}");
    assert!(s.set_schedule(9999, Every::Weekly, &ZONE, at(2026, 12, 1, 9)).is_err());
    let (_d2, mut t) = open("twice");
    let id = todo(&mut t, "Water the made-up plants", None, at(2026, 12, 1, 9));
    t.set_schedule(id, Every::Weekly, &ZONE, at(2026, 12, 1, 9)).unwrap();
    assert!(t.set_schedule(id, Every::Weekly, &ZONE, at(2026, 12, 1, 9)).is_err());
}

#[test]
fn pass_a_three_week_gap_leaves_one_open_item_and_expires_the_older_one() {
    let (d, mut s) = open("gap");
    let subject = weekly(&mut s);
    s.task_due_pass(&ZONE, at(2026, 12, 29, 10)).unwrap();
    let open = open_periods(&s);
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].due_at, Some(at(2026, 12, 28, 9)));
    let old = period(&s, at(2026, 12, 7, 9));
    assert_eq!(old.state, State::Expired);
    assert_eq!(old.close_reason.as_deref(), Some("A newer one replaced this"));
    assert_eq!(count(&d, &format!("SELECT COUNT(*) FROM items WHERE dedupe_key = 'due:{subject}:2026-12-28'")), 1);
    assert_eq!(count(&d, "SELECT COUNT(*) FROM items WHERE dedupe_key LIKE '%2026-12-14' OR dedupe_key LIKE '%2026-12-21'"), 0);
}

#[test]
fn pass_monthly_on_the_31st_through_february_and_march() {
    let (_d, mut s) = open("monthly");
    let id = todo(&mut s, "Pay the made-up club fee", Some(at(2027, 1, 31, 9)), at(2027, 1, 20, 9));
    s.set_schedule(id, Every::Monthly, &ZONE, at(2027, 1, 20, 9)).unwrap();
    s.task_due_pass(&ZONE, at(2027, 2, 1, 9)).unwrap();
    assert_eq!(open_periods(&s).iter().map(|i| i.due_at).collect::<Vec<_>>(), vec![Some(at(2027, 1, 31, 9))]);
    s.task_due_pass(&ZONE, at(2027, 2, 28, 12)).unwrap();
    assert_eq!(open_periods(&s).iter().map(|i| i.due_at).collect::<Vec<_>>(), vec![Some(at(2027, 2, 28, 9))]);
    assert_eq!(period(&s, at(2027, 1, 31, 9)).state, State::Expired);
    s.task_due_pass(&ZONE, at(2027, 3, 31, 12)).unwrap();
    assert_eq!(open_periods(&s).iter().map(|i| i.due_at).collect::<Vec<_>>(), vec![Some(at(2027, 3, 31, 9))]);
    assert_eq!(period(&s, at(2027, 2, 28, 9)).state, State::Expired);
}

#[test]
fn pass_running_twice_in_a_period_changes_nothing() {
    let (d, mut s) = open("idempotent");
    weekly(&mut s);
    s.task_due_pass(&ZONE, at(2026, 12, 29, 10)).unwrap();
    let rows = s.list_items().unwrap();
    let logged = events(&d);
    s.task_due_pass(&ZONE, at(2026, 12, 30, 16)).unwrap();
    s.task_due_pass(&ZONE, at(2026, 12, 30, 16)).unwrap();
    assert_eq!(s.list_items().unwrap(), rows);
    assert_eq!(events(&d), logged);
}

/// Two series; a pass in a later period that fails on the second one's insert.
fn two_series(name: &str, with_fault: bool) -> (PathBuf, Store, Option<i64>) {
    let (d, mut s) = open(name);
    let now = at(2026, 12, 1, 9);
    let a = todo(&mut s, "Water the made-up plants", Some(at(2026, 12, 7, 9)), now);
    let b = todo(&mut s, "Send the made-up weekly note", Some(at(2026, 12, 7, 10)), now);
    s.set_schedule(a, Every::Weekly, &ZONE, now).unwrap();
    s.set_schedule(b, Every::Weekly, &ZONE, now).unwrap();
    if with_fault {
        side(&d)
            .execute_batch(&format!(
                "CREATE TRIGGER boom BEFORE INSERT ON items WHEN NEW.subject = 'todo:{b}'
                   AND NEW.dedupe_key LIKE '%2026-12-14' BEGIN SELECT RAISE(ABORT, 'boom'); END;"
            ))
            .unwrap();
    }
    (d, s, Some(b))
}

#[test]
fn pass_a_crash_midway_rolls_back_and_a_rerun_matches_a_clean_run() {
    let later = at(2026, 12, 15, 9);
    let (d, mut s, _) = two_series("crash", true);
    let before = s.list_items().unwrap();
    let logged = events(&d);
    assert!(s.task_due_pass(&ZONE, later).is_err());
    assert_eq!(s.list_items().unwrap(), before, "every row is as it was");
    assert_eq!(events(&d), logged);
    side(&d).execute_batch("DROP TRIGGER boom").unwrap();
    s.task_due_pass(&ZONE, later).unwrap();
    let (cd, mut clean, _) = two_series("crash-clean", false);
    clean.task_due_pass(&ZONE, later).unwrap();
    assert_eq!(s.list_items().unwrap(), clean.list_items().unwrap());
    assert_eq!(events(&d), events(&cd));
}

#[test]
fn mute_two_dismissals_in_a_row_mute_the_series_and_no_new_period_comes() {
    let (_d, mut s) = open("mute");
    weekly(&mut s);
    act_due(&mut s, at(2026, 12, 7, 9), "dismiss", at(2026, 12, 7, 10));
    assert!(s.muted_rules().unwrap().is_empty());
    s.task_due_pass(&ZONE, at(2026, 12, 14, 9)).unwrap();
    act_due(&mut s, at(2026, 12, 14, 9), "dismiss", at(2026, 12, 14, 10));
    let muted = s.muted_rules().unwrap();
    assert_eq!(muted.len(), 1);
    assert_eq!((muted[0].title.as_str(), muted[0].rule.as_str(), muted[0].every), ("Water the made-up plants", "task_due", Every::Weekly));
    s.task_due_pass(&ZONE, at(2026, 12, 21, 9)).unwrap();
    assert_eq!(items(&s, Kind::TaskDue).len(), 2, "no third period");
}

#[test]
fn mute_dismiss_done_dismiss_is_not_muted() {
    let (_d, mut s) = open("mute-done");
    weekly(&mut s);
    act_due(&mut s, at(2026, 12, 7, 9), "dismiss", at(2026, 12, 7, 10));
    s.task_due_pass(&ZONE, at(2026, 12, 14, 9)).unwrap();
    act_due(&mut s, at(2026, 12, 14, 9), "done", at(2026, 12, 14, 10));
    s.task_due_pass(&ZONE, at(2026, 12, 21, 9)).unwrap();
    act_due(&mut s, at(2026, 12, 21, 9), "dismiss", at(2026, 12, 21, 10));
    assert!(s.muted_rules().unwrap().is_empty());
    s.task_due_pass(&ZONE, at(2026, 12, 28, 9)).unwrap();
    assert_eq!(period(&s, at(2026, 12, 28, 9)).state, State::Open);
}

#[test]
fn mute_an_expired_period_neither_counts_nor_resets() {
    let (_d, mut s) = open("mute-expire");
    weekly(&mut s);
    act_due(&mut s, at(2026, 12, 7, 9), "dismiss", at(2026, 12, 7, 10));
    s.task_due_pass(&ZONE, at(2026, 12, 14, 9)).unwrap(); // left alone
    s.task_due_pass(&ZONE, at(2026, 12, 21, 9)).unwrap(); // expires the 14th
    assert_eq!(period(&s, at(2026, 12, 14, 9)).state, State::Expired);
    assert!(s.muted_rules().unwrap().is_empty());
    act_due(&mut s, at(2026, 12, 21, 9), "dismiss", at(2026, 12, 21, 10));
    assert_eq!(s.muted_rules().unwrap().len(), 1);
}

/// Dismissed on the 7th and the 14th: muted on the 14th.
fn muted_on_the_14th(name: &str) -> (PathBuf, Store, String) {
    let (d, mut s) = open(name);
    let subject = weekly(&mut s);
    act_due(&mut s, at(2026, 12, 7, 9), "dismiss", at(2026, 12, 7, 10));
    s.task_due_pass(&ZONE, at(2026, 12, 14, 9)).unwrap();
    act_due(&mut s, at(2026, 12, 14, 9), "dismiss", at(2026, 12, 14, 10));
    assert_eq!(s.muted_rules().unwrap().len(), 1);
    (d, s, subject)
}

#[test]
fn mute_undoing_the_dismissal_that_muted_restores_the_next_period() {
    let (_d, mut s, _) = muted_on_the_14th("mute-undo");
    act_due(&mut s, at(2026, 12, 14, 9), "undo", at(2026, 12, 14, 11));
    assert!(s.muted_rules().unwrap().is_empty());
    assert_eq!(period(&s, at(2026, 12, 14, 9)).state, State::Open);
    s.task_due_pass(&ZONE, at(2026, 12, 21, 9)).unwrap();
    assert_eq!(period(&s, at(2026, 12, 21, 9)).state, State::Open);
}

#[test]
fn mute_unmute_in_the_muted_period_reopens_the_dismissed_item() {
    let (d, mut s, subject) = muted_on_the_14th("unmute-same");
    s.unmute("task_due", &subject, &ZONE, at(2026, 12, 15, 9)).unwrap();
    assert!(s.muted_rules().unwrap().is_empty());
    assert_eq!(count(&d, "SELECT dismiss_streak FROM rule_state"), 0);
    assert_eq!(period(&s, at(2026, 12, 14, 9)).state, State::Open);
    assert_eq!(period(&s, at(2026, 12, 7, 9)).state, State::Dismissed, "older periods stay closed");
}

#[test]
fn mute_unmute_a_period_later_brings_the_new_periods_item() {
    let (d, mut s, subject) = muted_on_the_14th("unmute-later");
    s.task_due_pass(&ZONE, at(2026, 12, 22, 9)).unwrap();
    assert_eq!(items(&s, Kind::TaskDue).len(), 2);
    s.unmute("task_due", &subject, &ZONE, at(2026, 12, 22, 9)).unwrap();
    assert_eq!(count(&d, "SELECT dismiss_streak FROM rule_state"), 0);
    assert_eq!(period(&s, at(2026, 12, 21, 9)).state, State::Open);
    assert_eq!(period(&s, at(2026, 12, 14, 9)).state, State::Dismissed);
}

#[test]
fn mute_only_task_due_can_be_muted() {
    let (d, mut s) = open("mute-guard");
    side(&d).execute("INSERT INTO rule_state (rule, subject) VALUES ('check_row', 'run_1')", []).unwrap();
    for n in 0..2 {
        let key = format!("check:{n}");
        let draft = ItemDraft {
            kind: Kind::NeedsCheck, title: "Check the made-up row", why: "The made-up run was unsure", rule: "check_row",
            owner: Owner::Me, account: None, external: None, subject: Some("run_1"), dedupe_key: &key, due_at: None,
            action: Action::None, classification: "synthetic", origin: Origin::Proposed,
        };
        let id = s.upsert_item(&draft, Via::Rule, 100).unwrap();
        s.apply(id, ItemEvent::Dismiss, Via::Shell, None, 200).unwrap();
    }
    assert_eq!(count(&d, "SELECT muted FROM rule_state WHERE rule = 'check_row'"), 0);
    assert_eq!(count(&d, "SELECT dismiss_streak FROM rule_state WHERE rule = 'check_row'"), 0);
    assert!(s.unmute("check_row", "run_1", &ZONE, 300).is_err());
}
