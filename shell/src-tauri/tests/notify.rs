//! Reconciling the list with the OS notification centre, and the settings that go with it (#166). A fake
//! centre, made-up items, a fixed key, a fixed zone and a fake clock.

use companion_shell::notify::*;
use companion_shell::rules::{Date, FixedZone, Zone};
use companion_shell::store::*;
use companion_shell::usage::{Event, Tally, UsageLog};
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const ZONE: FixedZone = FixedZone(8 * 3600);

fn at(day: u32, hour: u32) -> i64 {
    ZONE.at(Date { y: 2026, m: 12, d: day }, hour * 60)
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-notify-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open(dir: &Path) -> Store {
    Store::open(&dir.join("s.db"), &Fixed([1u8; 32])).unwrap()
}

fn side(dir: &Path) -> Connection {
    let c = Connection::open(dir.join("s.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "01".repeat(32))).unwrap();
    c
}

fn count(dir: &Path, sql: &str) -> i64 {
    side(dir).query_row(sql, [], |r| r.get(0)).unwrap()
}

fn draft<'a>(key: &'a str, due: Option<i64>) -> ItemDraft<'a> {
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
        due_at: due,
        action: Action::None,
        classification: "synthetic",
        origin: Origin::Typed,
    }
}

fn add(s: &mut Store, key: &str, due: Option<i64>) -> i64 {
    s.upsert_item(&draft(key, due), Via::Shell, at(1, 8)).unwrap()
}

/// A fake centre. `fire` moves what is due from pending to delivered, as the OS would.
#[derive(Default)]
struct State_ {
    pending: BTreeMap<String, Pending>,
    delivered: Vec<String>,
    refuse_add: bool,
    adds: usize,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State_>>);

impl Fake {
    fn ids(&self) -> Vec<String> {
        self.0.lock().unwrap().pending.keys().cloned().collect()
    }
    fn get(&self, id: &str) -> Option<Pending> {
        self.0.lock().unwrap().pending.get(id).cloned()
    }
    fn fire(&self, now: i64) {
        let mut s = self.0.lock().unwrap();
        let due: Vec<String> = s.pending.values().filter(|p| p.fire_at <= now).map(|p| p.id.clone()).collect();
        for id in due {
            s.pending.remove(&id);
            s.delivered.push(id);
        }
    }
    fn plant(&self, id: &str, fire_at: i64) {
        self.0.lock().unwrap().pending.insert(id.into(), Pending { id: id.into(), fire_at, body: "x".into() });
    }
}

impl Notifier for Fake {
    fn pending(&self) -> std::result::Result<Vec<Pending>, String> {
        Ok(self.0.lock().unwrap().pending.values().cloned().collect())
    }
    fn delivered(&self) -> std::result::Result<Vec<String>, String> {
        Ok(self.0.lock().unwrap().delivered.clone())
    }
    fn add(&self, p: &Planned) -> std::result::Result<(), String> {
        let mut s = self.0.lock().unwrap();
        if s.refuse_add {
            return Err("refused".into());
        }
        s.adds += 1;
        s.pending.insert(p.id.clone(), Pending { id: p.id.clone(), fire_at: p.fire_at, body: p.body.clone() });
        Ok(())
    }
    fn remove_pending(&self, ids: &[String]) {
        let mut s = self.0.lock().unwrap();
        for id in ids {
            s.pending.remove(id);
        }
    }
    fn remove_delivered(&self, ids: &[String]) {
        self.0.lock().unwrap().delivered.retain(|d| !ids.contains(d));
    }
}

fn run(s: &mut Store, n: &Fake, now: i64) {
    reconcile(s, n, &ZONE, now, &Tally::off()).unwrap();
}

fn rows(dir: &Path, item: i64) -> Vec<(i64, String)> {
    let c = side(dir);
    let mut st = c.prepare("SELECT fire_at, state FROM notifications WHERE item = ?1 ORDER BY id").unwrap();
    st.query_map([item], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
}

#[test]
fn todo_with_time_is_scheduled() {
    let dir = tmp("scheduled");
    let (mut s, n) = (open(&dir), Fake::default());
    let id = add(&mut s, "k1", Some(at(9, 14)));
    run(&mut s, &n, at(7, 8));
    let p = n.get(&format!("item:{id}")).expect("the request is held");
    assert_eq!((p.fire_at, p.body.as_str()), (at(9, 14), "Water the made-up plants"));
    assert_eq!(rows(&dir, id), [(at(9, 14), "scheduled".to_string())]);
}

#[test]
fn done_cancels_before_fire() {
    let dir = tmp("done");
    let (mut s, n) = (open(&dir), Fake::default());
    let id = add(&mut s, "k1", Some(at(9, 14)));
    run(&mut s, &n, at(7, 8));
    s.apply(id, ItemEvent::Done, Via::Shell, None, at(7, 9)).unwrap();
    run(&mut s, &n, at(7, 9));
    assert!(n.get(&format!("item:{id}")).is_none());
    assert_eq!(rows(&dir, id), [(at(9, 14), "cancelled".to_string())]);
}

#[test]
fn done_clears_delivered_banner() {
    let dir = tmp("banner");
    let (mut s, n) = (open(&dir), Fake::default());
    let (done, open_item) = (add(&mut s, "k1", Some(at(8, 10))), add(&mut s, "k2", Some(at(8, 10))));
    run(&mut s, &n, at(7, 8));
    n.fire(at(8, 10));
    s.apply(done, ItemEvent::Done, Via::Shell, None, at(8, 11)).unwrap();
    run(&mut s, &n, at(8, 11));
    let left: Vec<String> =
        n.0.lock().unwrap().delivered.iter().filter(|d| d.starts_with("item:")).cloned().collect();
    assert_eq!(left, [format!("item:{open_item}")], "an open item's banner stays");
}

#[test]
fn snooze_reschedules_to_wake_time() {
    let dir = tmp("snooze");
    let (mut s, n) = (open(&dir), Fake::default());
    let id = add(&mut s, "k1", Some(at(8, 10)));
    run(&mut s, &n, at(7, 8));
    s.apply(id, ItemEvent::Snooze { until: at(8, 16) }, Via::Shell, None, at(7, 9)).unwrap();
    run(&mut s, &n, at(7, 9));
    assert_eq!(n.get(&format!("item:{id}")).unwrap().fire_at, at(8, 16));
    let history = rows(&dir, id);
    assert_eq!(history, [(at(8, 10), "cancelled".to_string()), (at(8, 16), "scheduled".to_string())]);
}

#[test]
fn new_due_time_replaces() {
    let dir = tmp("replace");
    let (mut s, n) = (open(&dir), Fake::default());
    let id = add(&mut s, "k1", Some(at(9, 14)));
    run(&mut s, &n, at(7, 8));
    add(&mut s, "k1", Some(at(10, 11)));
    run(&mut s, &n, at(7, 9));
    assert_eq!(n.ids(), [format!("item:{id}"), "summary:2026-12-10".to_string()]);
    assert_eq!(n.get(&format!("item:{id}")).unwrap().fire_at, at(10, 11));
    assert_eq!(rows(&dir, id), [(at(9, 14), "cancelled".to_string()), (at(10, 11), "scheduled".to_string())]);
}

#[test]
fn stale_os_request_removed() {
    let dir = tmp("stale");
    let (mut s, n) = (open(&dir), Fake::default());
    n.plant("item:999", at(9, 9));
    n.plant("summary:2026-01-01", at(9, 9));
    run(&mut s, &n, at(7, 8));
    assert!(n.ids().is_empty());
}

#[test]
fn requests_that_are_not_ours_are_left_alone() {
    let dir = tmp("alien");
    let (mut s, n) = (open(&dir), Fake::default());
    n.plant("probe:1", at(9, 9));
    run(&mut s, &n, at(7, 8));
    assert_eq!(n.ids(), ["probe:1"]);
}

#[test]
fn second_run_changes_nothing() {
    let dir = tmp("again");
    let (mut s, n) = (open(&dir), Fake::default());
    add(&mut s, "k1", Some(at(9, 14)));
    add(&mut s, "k2", Some(at(10, 14)));
    run(&mut s, &n, at(7, 8));
    let adds = n.0.lock().unwrap().adds;
    let ids = n.ids();
    let rows_before = count(&dir, "SELECT COUNT(*) FROM notifications");
    run(&mut s, &n, at(7, 8));
    let adds_after = n.0.lock().unwrap().adds;
    assert_eq!(adds_after, adds, "nothing was added again");
    assert_eq!(n.ids(), ids);
    assert_eq!(count(&dir, "SELECT COUNT(*) FROM notifications"), rows_before);
}

#[test]
fn a_request_the_os_holds_but_the_ledger_lacks_is_recorded_next_run() {
    let dir = tmp("crash");
    let (mut s, n) = (open(&dir), Fake::default());
    let id = add(&mut s, "k1", Some(at(9, 14)));
    // As if a run added the request and crashed before writing the row.
    n.0.lock().unwrap().pending.insert(
        format!("item:{id}"),
        Pending { id: format!("item:{id}"), fire_at: at(9, 14), body: "Water the made-up plants".into() },
    );
    assert!(rows(&dir, id).is_empty());
    run(&mut s, &n, at(7, 8));
    assert_eq!(rows(&dir, id), [(at(9, 14), "scheduled".to_string())]);
}

fn usage_count(path: &Path) -> i64 {
    let log = UsageLog::open(path).unwrap();
    let v: serde_json::Value = serde_json::from_str(&log.export_json().unwrap()).unwrap();
    v["days"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["counts"][Event::ReminderDelivered.name()].as_i64().unwrap_or(0))
        .sum()
}

#[test]
fn delivered_counted_once() {
    let dir = tmp("counted");
    let log = dir.join("log").join("usage.db");
    let tally = Tally::at(log.clone());
    let (mut s, n) = (open(&dir), Fake::default());
    add(&mut s, "k1", Some(at(8, 10)));
    reconcile(&mut s, &n, &ZONE, at(7, 8), &tally).unwrap();
    assert!(!log.exists() || usage_count(&log) == 0);
    n.fire(at(8, 10));
    reconcile(&mut s, &n, &ZONE, at(8, 11), &tally).unwrap();
    reconcile(&mut s, &n, &ZONE, at(8, 12), &tally).unwrap();
    assert_eq!(usage_count(&log), 1);
    assert_eq!(count(&dir, "SELECT COUNT(*) FROM notifications WHERE delivered_at IS NOT NULL"), 1);
}

/// The live-check order: the banner fires, the officer marks it done before anything has read the list
/// again, then reconcile runs. The request fired, so it counts, once.
#[test]
fn a_reminder_that_fired_and_is_then_done_is_counted() {
    let dir = tmp("fired-then-done");
    let log = dir.join("log").join("usage.db");
    let tally = Tally::at(log.clone());
    let (mut s, n) = (open(&dir), Fake::default());
    let id = add(&mut s, "k1", Some(at(8, 10)));
    reconcile(&mut s, &n, &ZONE, at(7, 8), &tally).unwrap();
    n.fire(at(8, 10));
    s.apply(id, ItemEvent::Done, Via::Shell, None, at(8, 10) + 300).unwrap();
    reconcile(&mut s, &n, &ZONE, at(8, 11), &tally).unwrap();
    reconcile(&mut s, &n, &ZONE, at(8, 12), &tally).unwrap();
    assert_eq!(usage_count(&log), 1);
}

#[test]
fn a_cancelled_request_is_never_counted() {
    let dir = tmp("cancelled-count");
    let log = dir.join("log").join("usage.db");
    let tally = Tally::at(log.clone());
    let (mut s, n) = (open(&dir), Fake::default());
    let id = add(&mut s, "k1", Some(at(8, 10)));
    reconcile(&mut s, &n, &ZONE, at(7, 8), &tally).unwrap();
    s.apply(id, ItemEvent::Done, Via::Shell, None, at(7, 9)).unwrap();
    reconcile(&mut s, &n, &ZONE, at(8, 11), &tally).unwrap();
    assert!(!log.exists() || usage_count(&log) == 0);
}

#[test]
fn failed_add_writes_no_row() {
    let dir = tmp("refused");
    let log = dir.join("log").join("usage.db");
    let tally = Tally::at(log.clone());
    let (mut s, n) = (open(&dir), Fake::default());
    let id = add(&mut s, "k1", Some(at(8, 10)));
    n.0.lock().unwrap().refuse_add = true;
    assert!(reconcile(&mut s, &n, &ZONE, at(7, 8), &tally).is_err());
    assert!(rows(&dir, id).is_empty());
    reconcile(&mut s, &n, &ZONE, at(8, 11), &tally).ok();
    assert!(!log.exists() || usage_count(&log) == 0, "nothing was held, so nothing was delivered");
}

#[test]
fn no_notifier_does_nothing() {
    let dir = tmp("none");
    let mut s = open(&dir);
    let id = add(&mut s, "k1", Some(at(8, 10)));
    let log = dir.join("log").join("usage.db");
    reconcile(&mut s, &NoNotifier, &ZONE, at(7, 8), &Tally::at(log.clone())).unwrap();
    reconcile(&mut s, &NoNotifier, &ZONE, at(8, 11), &Tally::at(log.clone())).unwrap();
    assert!(rows(&dir, id).is_empty());
    assert!(!log.exists());
}

#[test]
fn hide_names_is_applied_and_changing_it_replaces_the_request() {
    let dir = tmp("hide");
    let (mut s, n) = (open(&dir), Fake::default());
    let id = add(&mut s, "k1", Some(at(9, 14)));
    run(&mut s, &n, at(7, 8));
    assert_eq!(n.get(&format!("item:{id}")).unwrap().body, "Water the made-up plants");
    let mut settings = s.notify_settings().unwrap();
    settings.hide_names = true;
    s.set_notify_settings(&settings).unwrap();
    run(&mut s, &n, at(7, 9));
    assert_eq!(n.get(&format!("item:{id}")).unwrap().body, "1 thing due");
}

#[test]
fn concurrent_reconciles_never_restore_done_item() {
    let dir = tmp("race");
    let n = Fake::default();
    let id = add(&mut open(&dir), "k1", Some(at(9, 14)));
    let busy = {
        let (dir, n) = (dir.clone(), n.clone());
        std::thread::spawn(move || {
            let mut s = open(&dir);
            for _ in 0..30 {
                reconcile(&mut s, &n, &ZONE, at(7, 8), &Tally::off()).ok();
            }
        })
    };
    let mut other = open(&dir);
    other.apply(id, ItemEvent::Done, Via::Shell, None, at(7, 9)).ok();
    reconcile(&mut other, &n, &ZONE, at(7, 9), &Tally::off()).ok();
    busy.join().unwrap();
    assert!(n.get(&format!("item:{id}")).is_none(), "{:?}", n.ids());
}

#[test]
fn settings_round_trip() {
    let dir = tmp("settings");
    let mut s = open(&dir);
    assert_eq!(s.notify_settings().unwrap(), NotifySettings::default());
    let changed = NotifySettings { hide_names: true, quiet_hours: Some(QuietHours { start: 21 * 60 + 30, end: 7 * 60 }) };
    s.set_notify_settings(&changed).unwrap();
    assert_eq!(open(&dir).notify_settings().unwrap(), changed);
    let off = NotifySettings { hide_names: false, quiet_hours: None };
    s.set_notify_settings(&off).unwrap();
    assert_eq!(s.notify_settings().unwrap(), off);
    // A value this build cannot read falls back to the default.
    side(&dir).execute("UPDATE settings SET value = 'nonsense'", []).unwrap();
    assert_eq!(s.notify_settings().unwrap(), NotifySettings::default());
}

#[test]
fn opening_twice_keeps_the_ledger_column_once() {
    let dir = tmp("migrate");
    drop(open(&dir));
    drop(open(&dir));
    assert_eq!(
        count(&dir, "SELECT COUNT(*) FROM pragma_table_info('notifications') WHERE name = 'delivered_at'"),
        1
    );
}

// MARK: the morning briefing (#260)

#[test]
fn the_briefing_is_handed_out_once_a_day() {
    let dir = tmp("briefing-once");
    let mut s = open(&dir);
    add(&mut s, "k1", Some(at(8, 15)));
    let first = s.briefing_take(&ZONE, at(8, 8)).unwrap().expect("the first open of the day gets it");
    assert_eq!(first.due_today.len(), 1);
    assert_eq!(first.due_today[0].reason, "due today 3pm");
    assert!(s.briefing_take(&ZONE, at(8, 9)).unwrap().is_none(), "the second open does not repeat it");
    assert!(s.briefing_take(&ZONE, at(8, 23)).unwrap().is_none(), "nor late the same evening");
    let next = s.briefing_take(&ZONE, at(9, 8)).unwrap().expect("the next day gets its own");
    assert!(next.due_today.is_empty() && next.overdue.len() == 1, "{next:?}");
    // A second store on the same file, as a second window would hold, sees the claim.
    let mut other = open(&dir);
    assert!(other.briefing_take(&ZONE, at(9, 8)).unwrap().is_none());
}

#[test]
fn an_empty_list_still_uses_up_the_day_and_says_nothing_due() {
    let dir = tmp("briefing-empty");
    let mut s = open(&dir);
    let b = s.briefing_take(&ZONE, at(8, 8)).unwrap().expect("a briefing, even when empty");
    assert!(b.is_empty());
    assert!(s.briefing_take(&ZONE, at(8, 9)).unwrap().is_none());
}

#[test]
fn the_briefing_counts_snoozes_from_the_item_history() {
    let dir = tmp("briefing-snooze");
    let mut s = open(&dir);
    let id = add(&mut s, "k1", Some(at(8, 15)));
    s.apply(id, ItemEvent::Snooze { until: at(8, 9) }, Via::Shell, None, at(7, 9)).unwrap();
    s.apply(id, ItemEvent::Wake, Via::Shell, None, at(8, 9)).unwrap();
    s.apply(id, ItemEvent::Snooze { until: at(8, 12) }, Via::Shell, None, at(8, 9)).unwrap();
    let b = s.briefing_take(&ZONE, at(8, 10)).unwrap().unwrap();
    assert_eq!(b.due_today[0].reason, "due today 3pm, snoozed twice");
}

#[test]
fn the_briefing_and_the_morning_summary_count_the_same_stored_items() {
    let dir = tmp("briefing-agree");
    let mut s = open(&dir);
    add(&mut s, "k1", Some(at(8, 15)));
    add(&mut s, "k2", Some(at(8, 11)));
    add(&mut s, "k3", Some(at(9, 11)));
    let run = s.notify_plan(&ZONE, at(8, 7)).unwrap();
    let summary = run.planned.iter().find(|p| p.id == "summary:2026-12-08").expect("a summary");
    let b = s.briefing_take(&ZONE, at(8, 7)).unwrap().unwrap();
    assert_eq!(summary.body, format!("{} things due today", b.due_today.len()));
}

/// The shell's `briefing_take` runs the rules pass before it reads (#260). Without it, a Mac that stayed awake
/// across a period change shows last week's repeating to-do as overdue and the day is used up.
#[test]
fn the_briefing_after_the_rules_pass_lists_a_repeating_to_do_due_today_not_last_weeks_as_overdue() {
    use companion_shell::rules::Every;
    let build = |name: &str| {
        let dir = tmp(name);
        let mut s = open(&dir);
        let id = add(&mut s, "k1", Some(at(7, 15)));
        s.set_schedule(id, Every::Weekly, &ZONE, at(1, 8)).unwrap();
        s.task_due_pass(&ZONE, at(7, 8)).unwrap();
        s
    };
    let now = at(14, 8);
    let mut stale = build("briefing-period-stale");
    let b = stale.briefing_take(&ZONE, now).unwrap().unwrap();
    assert!(b.due_today.is_empty() && b.overdue.len() == 1, "no pass: last week's item is overdue");
    let mut fresh = build("briefing-period-fresh");
    fresh.task_due_pass(&ZONE, now).unwrap();
    let b = fresh.briefing_take(&ZONE, now).unwrap().unwrap();
    assert_eq!(b.due_today.len(), 1, "this week's item is due today");
    assert!(b.overdue.is_empty(), "last week's is expired, not overdue");
}
