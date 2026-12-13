//! Scheduled assistant runs (#261, decision 0023). Prototype build only. Made-up tasks only, a fixed key, a fake
//! clock (UTC+8) and a fake chat service. Done when: (1) a schedule appears, pauses, deletes and survives a restart,
//! (2) a due run makes a draft and no outside change, (3) a missed run runs once on wake, marked late, and not
//! twice, (4) no polling and no timer, (5) every run is in the audit trail with who set it.
#![cfg(feature = "prototype")]

use companion_shell::assistant::begin;
use companion_shell::background::Gate;
use companion_shell::chat::{Proposal, SendError, Service};
use companion_shell::notify::NotifySettings;
use companion_shell::rules::{Date, Every, FixedZone, Zone};
use companion_shell::schedules::{clock, describe, first_anchor, latest_due, next_after, Occurrence, Recurrence};
use companion_shell::scheduled::{execute, set_runner, start_due, tick};
use companion_shell::store::*;
use rusqlite::Connection;
use serde_json::Value;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const Z: FixedZone = FixedZone(8 * 3600);
const TITLE: &str = "Draft the made-up weekly report";

/// Local time on 2026-12-`day` (the 14th, 21st and 28th are Mondays).
fn at(day: u32, hour: u32, minute: u32) -> i64 {
    Z.at(Date { y: 2026, m: 12, d: day }, hour * 60 + minute)
}

fn level() -> &'static str {
    companion_shell::chat::LEVELS[0]
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-schedules-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open_in(d: &Path) -> Store {
    Store::open(&d.join("s.db"), &Fixed([1u8; 32])).unwrap()
}

fn open(name: &str) -> (PathBuf, Store) {
    let d = tmp(name);
    let s = open_in(&d);
    (d, s)
}

fn side(d: &Path) -> Connection {
    let c = Connection::open(d.join("s.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "01".repeat(32))).unwrap();
    c
}

fn count(d: &Path, sql: &str) -> i64 {
    side(d).query_row(sql, [], |r| r.get(0)).unwrap()
}

fn text(d: &Path, sql: &str) -> Vec<String> {
    let c = side(d);
    let mut st = c.prepare(sql).unwrap();
    let rows = st.query_map([], |r| r.get::<_, String>(0)).unwrap();
    rows.map(|r| r.unwrap()).collect()
}

fn gate(d: &Path, cap: u32) -> Gate {
    let d = d.to_path_buf();
    Gate::new(move || Store::open(&d.join("s.db"), &Fixed([1u8; 32])).map_err(|_| ()), cap)
}

/// A fake chat service: counts and records every call, then replies or fails.
struct Fake {
    seen: RefCell<Vec<Value>>,
    reply: std::result::Result<&'static str, SendError>,
}

impl Fake {
    fn replying(text: &'static str) -> Fake {
        Fake { seen: RefCell::new(vec![]), reply: Ok(text) }
    }

    fn calls(&self) -> usize {
        self.seen.borrow().len()
    }
}

impl Service for Fake {
    fn chat(&self, body: &Value, on_text: &mut dyn FnMut(&str)) -> std::result::Result<Option<Proposal>, SendError> {
        self.seen.borrow_mut().push(body.clone());
        match &self.reply {
            Ok(t) => {
                on_text(t);
                Ok(None)
            }
            Err(_) => Err(SendError::Unreachable),
        }
    }
}

/// "Every Monday 8am", set on Wednesday 9 December at 10:00, so the first run is Monday the 14th.
fn monday_8am(s: &mut Store) -> i64 {
    s.assistant_schedule_add(TITLE, level(), 0, 480, &Z, at(9, 10, 0)).unwrap()
}

fn item_of(d: &Path, key_like: &str) -> i64 {
    count(d, &format!("SELECT id FROM items WHERE dedupe_key LIKE '{key_like}'"))
}

fn view(s: &Store, id: i64) -> ItemView {
    s.list_items().unwrap().into_iter().find(|i| i.id == id).expect("listed")
}

// ---- Done when 1: set, listed, paused, deleted, survives a restart ----

#[test]
fn a_schedule_is_listed_for_settings_with_when_who_and_next() {
    let (_d, mut s) = open("list");
    let id = monday_8am(&mut s);
    let list = s.assistant_schedules(&Z, at(9, 10, 0)).unwrap();
    assert_eq!(list.len(), 1);
    let v = &list[0];
    assert_eq!(v["id"], id);
    assert_eq!(v["title"], TITLE);
    assert_eq!(v["when"], "Every Monday at 8am");
    assert_eq!(v["set_by"], "officer");
    assert_eq!(v["set_at"], at(9, 10, 0));
    assert_eq!(v["paused"], false);
    assert_eq!(v["next_at"], at(14, 8, 0));
    assert!(v["last"].is_null());
}

#[test]
fn a_schedule_survives_a_restart_and_pause_and_delete_each_hold() {
    let (d, mut s) = open("restart");
    let id = monday_8am(&mut s);
    drop(s);
    let mut s = open_in(&d);
    assert_eq!(s.assistant_schedules(&Z, at(9, 11, 0)).unwrap().len(), 1, "still there after a restart");

    s.assistant_schedule_pause(id, true, &Z, at(9, 12, 0)).unwrap();
    drop(s);
    let mut s = open_in(&d);
    let v = s.assistant_schedules(&Z, at(9, 13, 0)).unwrap();
    assert_eq!(v[0]["paused"], true, "pause survives a restart");
    assert!(v[0]["next_at"].is_null(), "a paused schedule has no next run");

    s.assistant_schedule_pause(id, false, &Z, at(9, 14, 0)).unwrap();
    assert_eq!(s.assistant_schedules(&Z, at(9, 14, 0)).unwrap()[0]["paused"], false);

    s.assistant_schedule_delete(id, at(9, 15, 0)).unwrap();
    drop(s);
    let mut s = open_in(&d);
    assert!(s.assistant_schedules(&Z, at(9, 16, 0)).unwrap().is_empty(), "delete survives a restart");
    assert_eq!(count(&d, "SELECT count(*) FROM assistant_schedules"), 0, "its text is gone");
    // Its waiting occurrence is closed, so nothing remains to remind about or to start.
    let item = view(&s, item_of(&d, "sched:%"));
    assert_eq!(item.state, State::Expired);
    assert!(s.assistant_schedule_delete(id, at(9, 17, 0)).is_err(), "a second delete finds nothing");
}

#[test]
fn a_schedule_needs_a_real_title_level_day_and_time() {
    let (_d, mut s) = open("bad");
    let now = at(9, 10, 0);
    assert!(s.assistant_schedule_add("   ", level(), 0, 480, &Z, now).is_err());
    assert!(s.assistant_schedule_add(&"x".repeat(201), level(), 0, 480, &Z, now).is_err());
    assert!(s.assistant_schedule_add(TITLE, "unknown", 0, 480, &Z, now).is_err(), "unknown would fail every run");
    assert!(s.assistant_schedule_add(TITLE, "top-secret-ish", 0, 480, &Z, now).is_err());
    assert!(s.assistant_schedule_add(TITLE, level(), 7, 480, &Z, now).is_err());
    assert!(s.assistant_schedule_add(TITLE, level(), 0, 24 * 60, &Z, now).is_err());
    assert!(s.assistant_schedules(&Z, now).unwrap().is_empty());
}

// ---- the reminder is held for the next occurrence, and nothing runs before it ----

#[test]
fn setting_a_schedule_runs_nothing_and_holds_a_reminder_for_its_time() {
    let (d, mut s) = open("remind");
    let now = at(9, 10, 0);
    monday_8am(&mut s);
    // The occurrence is a waiting assistant task, due at its time. Nothing started.
    let item = view(&s, item_of(&d, "sched:%"));
    assert_eq!((item.owner, item.work, item.state), (Owner::Assistant, Some(Work::NotStarted), State::Open));
    assert_eq!(item.due_at, Some(at(14, 8, 0)));
    assert_eq!(count(&d, "SELECT count(*) FROM schedule_runs"), 0);
    // The operating system is asked to remind at exactly that time, saying it is waiting to be opened.
    let run = s.notify_plan(&Z, now).unwrap();
    let mine: Vec<_> = run.planned.iter().filter(|p| p.item == Some(item.id)).collect();
    assert_eq!(mine.len(), 1);
    assert_eq!(mine[0].fire_at, at(14, 8, 0));
    assert_eq!(mine[0].body, format!("{TITLE}: open to run"));
}

#[test]
fn a_reminder_inside_quiet_hours_still_arrives_at_the_officers_time() {
    let (d, mut s) = open("quiet");
    // 7am is inside the default quiet hours (22:00 to 08:00): the officer chose it, so it is not moved.
    s.assistant_schedule_add(TITLE, level(), 0, 7 * 60, &Z, at(9, 10, 0)).unwrap();
    let id = item_of(&d, "sched:%");
    let planned = s.notify_plan(&Z, at(9, 10, 0)).unwrap().planned;
    assert_eq!(planned.iter().find(|p| p.item == Some(id)).unwrap().fire_at, at(14, 7, 0));
}

#[test]
fn hidden_names_hide_the_title_in_the_reminder() {
    let (d, mut s) = open("hidden");
    monday_8am(&mut s);
    s.set_notify_settings(&NotifySettings { hide_names: true, ..NotifySettings::default() }).unwrap();
    let id = item_of(&d, "sched:%");
    let planned = s.notify_plan(&Z, at(9, 10, 0)).unwrap().planned;
    assert_eq!(planned.iter().find(|p| p.item == Some(id)).unwrap().body, "1 thing due");
}

#[test]
fn nothing_is_claimed_before_the_first_occurrence() {
    let (d, mut s) = open("early");
    monday_8am(&mut s);
    for now in [at(9, 10, 0), at(12, 12, 0), at(14, 7, 59)] {
        assert!(s.assistant_schedule_pass(&Z, now, true).unwrap().is_empty());
    }
    assert_eq!(count(&d, "SELECT count(*) FROM schedule_runs"), 0);
}

// ---- Done when 2: a due run makes a draft, through the gate, and nothing outside ----

#[test]
fn a_due_run_starts_as_the_officer_and_makes_a_draft_through_the_gate() {
    let (d, mut s) = open("due");
    monday_8am(&mut s);
    let now = at(14, 8, 2);
    let started = start_due(&mut s, &Z, now, true);
    assert_eq!(started.len(), 1);
    let run = &started[0];
    assert!(!run.claim.late(), "two minutes is on time");
    let id = run.claim.item();
    assert_eq!(view(&s, id).work, Some(Work::Working));
    // History: started by the rule, as the schedule the officer confirmed.
    let event = |sql: &str| count(&d, &format!("SELECT count(*) FROM item_events WHERE item = {id} AND {sql}"));
    assert_eq!(event("event = 'work_started' AND via = 'rule' AND reason = 'scheduled'"), 1);
    assert_eq!(event("event = 'work_started' AND via = 'shell'"), 0, "the button did not start it");

    let svc = Fake::replying("Dear team, here is the made-up weekly report.");
    execute(&mut s, &gate(&d, 100), &svc, run, now + 3);
    assert_eq!(view(&s, id).work, Some(Work::Ready));
    assert_eq!(s.task_output(id).unwrap().as_deref(), Some("Dear team, here is the made-up weekly report."));
    // One call, with the task's own classification and no tools; it counted against today's background cap.
    let seen = svc.seen.borrow();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0]["classification"], level());
    assert!(seen[0].get("tools").is_none());
    assert!(seen[0]["messages"][0]["content"].as_str().unwrap().contains(TITLE));
    assert_eq!(s.background_view_json(now + 3, 100).unwrap()["used"], 1);
    // The next occurrence is already waiting, so the next reminder is held.
    assert_eq!(count(&d, &format!("SELECT count(*) FROM items WHERE dedupe_key = 'sched:1:{}'", at(21, 8, 0))), 1);
}

#[test]
fn the_stop_switch_and_a_spent_day_make_no_model_call_and_the_task_fails_plainly() {
    let (d, mut s) = open("gate");
    monday_8am(&mut s);
    s.set_paused(true, at(14, 7, 0)).unwrap();
    let svc = Fake::replying("never");
    let started = start_due(&mut s, &Z, at(14, 8, 1), true);
    execute(&mut s, &gate(&d, 100), &svc, &started[0], at(14, 8, 2));
    let id = started[0].claim.item();
    assert_eq!((svc.calls(), view(&s, id).work), (0, Some(Work::Failed)));
    assert_eq!(s.work_note(id).unwrap().as_deref(), Some("stopped"));
    assert_eq!(s.task_output(id).unwrap(), None);

    // A spent day: the cap is 1 and one call was already made today.
    s.set_paused(false, at(21, 7, 0)).unwrap();
    let g = gate(&d, 1);
    assert!(g.model_call(at(21, 7, 30), |_| ()).is_ok());
    let started = start_due(&mut s, &Z, at(21, 8, 1), true);
    execute(&mut s, &g, &svc, &started[0], at(21, 8, 2));
    assert_eq!((svc.calls(), view(&s, started[0].claim.item()).work), (0, Some(Work::Failed)));
    assert_eq!(s.work_note(started[0].claim.item()).unwrap().as_deref(), Some("capped"));
    assert_eq!(count(&d, "SELECT count(*) FROM schedule_runs WHERE outcome = 'failed'"), 2);
}

#[test]
fn a_run_that_waits_for_approval_is_never_answered_and_never_run_again() {
    // M1 has no step that needs an approval, so nothing produces this yet (decision 0022). The rule that matters
    // is that a scheduled run has no way to answer one: a waiting task stays waiting through every pass.
    let (d, mut s) = open("approval");
    monday_8am(&mut s);
    let started = start_due(&mut s, &Z, at(14, 8, 1), true);
    let claim = &started[0].claim;
    let id = claim.item();
    s.finish_work(id, WorkEnd::WaitingApproval, None, Some("approval"), at(14, 8, 2)).unwrap();
    for now in [at(14, 9, 0), at(15, 9, 0), at(20, 9, 0)] {
        assert!(start_due(&mut s, &Z, now, true).is_empty());
        s.fail_interrupted(now).unwrap();
    }
    assert_eq!(view(&s, id).work, Some(Work::WaitingApproval));
    // The same claim cannot start it again, and the closed table gives it no way to `ready` without a draft.
    assert!(begin(&mut s, id, StartedBy::Schedule(claim), at(21, 9, 0)).is_err());
    assert_eq!(count(&d, &format!("SELECT count(*) FROM item_events WHERE item = {id} AND event = 'work_started'")), 1);
}

#[test]
fn a_run_cut_short_by_a_quit_gets_its_end_in_the_trail_and_shows_failed() {
    let (d, mut s) = open("interrupted");
    monday_8am(&mut s);
    let started = start_due(&mut s, &Z, at(14, 8, 1), true);
    let id = started[0].claim.item();
    // The app quits mid-run. The launch sweep ends the task `failed`; the run has no outcome yet.
    assert_eq!(s.fail_interrupted(at(14, 9, 0)).unwrap(), 1);
    assert_eq!(s.assistant_schedules(&Z, at(14, 9, 0)).unwrap()[0]["last"]["outcome"], "failed");
    // The next pass writes the run's end, once.
    s.assistant_schedule_pass(&Z, at(14, 9, 1), true).unwrap();
    s.assistant_schedule_pass(&Z, at(14, 9, 2), true).unwrap();
    assert_eq!(count(&d, "SELECT count(*) FROM audit WHERE event = 'schedule_run_ended'"), 1);
    assert_eq!(count(&d, "SELECT count(*) FROM schedule_runs WHERE outcome = 'failed'"), 1);
    assert_eq!(view(&s, id).work, Some(Work::Failed));
}

#[test]
fn an_on_time_run_is_never_relabelled_late_by_a_later_pass_and_a_late_one_says_so_once() {
    let (d, mut s) = open("relabel");
    monday_8am(&mut s);
    let claims = s.assistant_schedule_pass(&Z, at(14, 8, 1), true).unwrap();
    assert!(!claims[0].late());
    let id = claims[0].item();
    let why = |d: &Path| text(d, &format!("SELECT why FROM items WHERE id = {id}")).remove(0);
    let before = why(&d);
    assert!(!before.contains("Ran late"), "{before}");
    // An hour on, and days on, other passes run (wake, canvas, an item changing): the reason does not move.
    for later in [at(14, 9, 0), at(14, 23, 0), at(16, 9, 0), at(20, 9, 0)] {
        assert!(s.assistant_schedule_pass(&Z, later, true).unwrap().is_empty());
        assert_eq!(why(&d), before);
    }
    // A truly late claim says so, exactly once, however many passes follow.
    let late = s.assistant_schedule_pass(&Z, at(22, 9, 0), true).unwrap();
    assert!(late[0].late());
    for later in [at(22, 9, 0) + 5, at(23, 9, 0)] {
        s.assistant_schedule_pass(&Z, later, true).unwrap();
    }
    let said = text(&d, &format!("SELECT why FROM items WHERE id = {}", late[0].item())).remove(0);
    assert_eq!(said.matches("Ran late").count(), 1, "{said}");
}

#[test]
fn a_claim_never_followed_by_a_start_gets_its_end_in_the_trail() {
    let (d, mut s) = open("claimed-not-started");
    monday_8am(&mut s);
    // The app dies between the claim and the start: the run has a claim and no start, and no outcome.
    let claims = s.assistant_schedule_pass(&Z, at(14, 8, 1), true).unwrap();
    assert_eq!(claims.len(), 1);
    let now = at(14, 8, 1);
    // A moment later it may just be starting, so it is left alone.
    s.assistant_schedule_pass(&Z, now + 10, true).unwrap();
    assert_eq!(count(&d, "SELECT count(*) FROM schedule_runs WHERE outcome IS NULL"), 1);
    // Once the claim is old, the next pass ends it, once.
    s.assistant_schedule_pass(&Z, now + 300, true).unwrap();
    s.assistant_schedule_pass(&Z, now + 301, true).unwrap();
    assert_eq!(count(&d, "SELECT count(*) FROM schedule_runs WHERE outcome = 'not_started'"), 1);
    assert_eq!(count(&d, "SELECT count(*) FROM audit WHERE event = 'schedule_run_ended'"), 1);
}

#[test]
fn a_run_waiting_for_an_approval_shows_as_waiting_in_settings() {
    let (_d, mut s) = open("waitshow");
    monday_8am(&mut s);
    let started = start_due(&mut s, &Z, at(14, 8, 1), true);
    s.finish_work(started[0].claim.item(), WorkEnd::WaitingApproval, None, Some("approval"), at(14, 8, 2)).unwrap();
    assert_eq!(s.assistant_schedules(&Z, at(14, 9, 0)).unwrap()[0]["last"]["outcome"], "waiting");
}

#[test]
fn a_claim_cannot_start_a_task_it_is_not_for() {
    let (_d, mut s) = open("elsewhere");
    monday_8am(&mut s);
    let started = start_due(&mut s, &Z, at(14, 8, 1), true);
    let other = companion_shell::assistant::add_task(&mut s, "Draft the made-up agenda", level(), "k", at(14, 8, 1)).unwrap()["added"].as_i64().unwrap();
    assert!(begin(&mut s, other, StartedBy::Schedule(&started[0].claim), at(14, 8, 2)).is_err());
    assert_eq!(view(&s, other).work, Some(Work::NotStarted));
}

#[test]
fn only_the_scheduled_code_that_can_make_a_draft_is_on_this_path() {
    // The run path imports nothing that could send or change anything outside the app: no network, process, file,
    // notification, executor or approval code. Read from the source, as the task path's own test does.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in ["scheduled.rs", "schedules.rs", "store/schedules.rs"] {
        let body = std::fs::read_to_string(src.join(file)).unwrap();
        for line in body.lines().filter(|l| l.trim_start().starts_with("use ")) {
            for banned in ["approval", "executor", "notify", "ureq", "reqwest", "std::process", "std::fs", "std::net", "tauri", "connectors", "service::"] {
                assert!(!line.contains(banned), "{file} imports {banned}: {line}");
            }
        }
    }
    // The run's one model call is the chat adapter's, inside the gate, and the gate is named once.
    let run = std::fs::read_to_string(src.join("scheduled.rs")).unwrap();
    assert_eq!(run.matches(".model_call(").count(), 1);
    assert_eq!(run.matches("assistant::draft(").count(), 1);
}

// ---- Done when 3: a missed run runs once on wake, is marked late, and does not run twice ----

#[test]
fn a_missed_run_runs_once_on_wake_marked_late_and_not_again() {
    let (d, mut s) = open("late");
    monday_8am(&mut s);
    // The Mac slept through Monday the 14th and the 21st, and wakes on Tuesday the 22nd.
    let wake = at(22, 9, 0);
    let claims = s.assistant_schedule_pass(&Z, wake, true).unwrap();
    assert_eq!(claims.len(), 1, "one run, not one per missed time");
    assert_eq!(claims[0].occurrence(), at(21, 8, 0), "the latest occurrence");
    assert!(claims[0].late());
    let id = claims[0].item();
    let why = text(&d, &format!("SELECT why FROM items WHERE id = {id}")).remove(0);
    assert!(why.contains("Ran late"), "{why}");
    // The earlier, unclaimed occurrence is closed, not run.
    assert_eq!(view(&s, item_of(&d, &format!("sched:1:{}", at(14, 8, 0)))).state, State::Expired);
    // Waking again, opening the canvas, an item changing: the same occurrence is never claimed twice.
    for later in [wake + 1, wake + 3600, at(23, 9, 0), at(27, 23, 59)] {
        assert!(s.assistant_schedule_pass(&Z, later, true).unwrap().is_empty());
    }
    assert_eq!(count(&d, "SELECT count(*) FROM schedule_runs"), 1);
    // And it is told apart from an on-time run: the next Monday's is not late.
    let next = s.assistant_schedule_pass(&Z, at(28, 8, 1), true).unwrap();
    assert_eq!((next.len(), next[0].late()), (1, false));
    // Claiming is not starting: `begin` writes the start, once, and the claim itself writes none.
    let start = text(&d, &format!("SELECT reason FROM item_events WHERE item = {id} AND event = 'work_started'"));
    assert!(start.is_empty());
}

#[test]
fn a_late_start_is_recorded_as_late_in_the_task_history() {
    let (d, mut s) = open("latestart");
    monday_8am(&mut s);
    let started = start_due(&mut s, &Z, at(22, 9, 0), true);
    let id = started[0].claim.item();
    assert!(started[0].claim.late());
    assert_eq!(text(&d, &format!("SELECT reason FROM item_events WHERE item = {id} AND event = 'work_started'")), ["scheduled, ran late"]);
}

#[test]
fn two_claimers_on_one_occurrence_make_exactly_one_run() {
    let (d, s) = open("race");
    let mut s = s;
    monday_8am(&mut s);
    drop(s);
    let total = Arc::new(Mutex::new(0usize));
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let (d, total) = (d.clone(), total.clone());
            std::thread::spawn(move || {
                // Each is a separate copy of the app on the same store file.
                let mut s = open_in(&d);
                let n = s.assistant_schedule_pass(&Z, at(14, 8, 5), true).unwrap().len();
                *total.lock().unwrap() += n;
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(*total.lock().unwrap(), 1);
    assert_eq!(count(&d, "SELECT count(*) FROM schedule_runs"), 1);
    assert_eq!(count(&d, "SELECT count(*) FROM audit WHERE event = 'schedule_run_started'"), 1);
}

#[test]
fn a_pause_skips_what_it_covered_and_a_deleted_schedule_runs_nothing() {
    let (d, mut s) = open("paused");
    let id = monday_8am(&mut s);
    s.assistant_schedule_pause(id, true, &Z, at(12, 9, 0)).unwrap();
    assert!(s.assistant_schedule_pass(&Z, at(14, 9, 0), true).unwrap().is_empty(), "paused: nothing runs");
    assert_eq!(count(&d, "SELECT count(*) FROM schedule_runs"), 0);
    // Resumed on Tuesday the 15th: Monday the 14th is not run late; the 21st is the next.
    s.assistant_schedule_pause(id, false, &Z, at(15, 9, 0)).unwrap();
    assert!(s.assistant_schedule_pass(&Z, at(16, 9, 0), true).unwrap().is_empty());
    assert_eq!(s.assistant_schedules(&Z, at(16, 9, 0)).unwrap()[0]["next_at"], at(21, 8, 0));
    assert_eq!(s.assistant_schedule_pass(&Z, at(21, 8, 1), true).unwrap().len(), 1);
    s.assistant_schedule_delete(id, at(21, 9, 0)).unwrap();
    assert!(s.assistant_schedule_pass(&Z, at(28, 9, 0), true).unwrap().is_empty());
}

#[test]
fn an_occurrence_the_officer_closed_or_started_by_hand_is_not_run() {
    let (d, mut s) = open("closed");
    monday_8am(&mut s);
    // The officer dismisses the 14th's reminder before it is due.
    let first = item_of(&d, "sched:%");
    s.apply(first, ItemEvent::Dismiss, Via::Shell, None, at(12, 9, 0)).unwrap();
    assert!(s.assistant_schedule_pass(&Z, at(14, 8, 1), true).unwrap().is_empty());
    assert_eq!(count(&d, "SELECT count(*) FROM schedule_runs WHERE outcome = 'skipped'"), 1);
    // The 21st: the officer presses Start themself first; the schedule does not start it a second time.
    let second = item_of(&d, &format!("sched:1:{}", at(21, 8, 0)));
    begin(&mut s, second, StartedBy::Button, at(19, 9, 0)).unwrap();
    assert!(s.assistant_schedule_pass(&Z, at(21, 8, 1), true).unwrap().is_empty());
    assert_eq!(count(&d, &format!("SELECT count(*) FROM item_events WHERE item = {second} AND event = 'work_started'")), 1);
}

#[test]
fn without_a_runner_a_pass_claims_nothing_and_with_one_it_starts_each_run_once() {
    // One test, in order: the runner is process-wide.
    let (d, mut s) = open("runner");
    monday_8am(&mut s);
    tick(&mut s, &Z, at(14, 8, 1));
    assert_eq!(count(&d, "SELECT count(*) FROM schedule_runs"), 0, "no way to make a draft, so nothing is claimed or lost");
    assert_eq!(view(&s, item_of(&d, &format!("sched:1:{}", at(14, 8, 0)))).work, Some(Work::NotStarted));

    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = seen.clone();
    set_runner(move |started| sink.lock().unwrap().extend(started.into_iter().map(|s| s.claim.occurrence())));
    tick(&mut s, &Z, at(14, 8, 2));
    tick(&mut s, &Z, at(14, 8, 3));
    assert_eq!(*seen.lock().unwrap(), vec![at(14, 8, 0)], "handed over once");
    assert_eq!(view(&s, item_of(&d, &format!("sched:1:{}", at(14, 8, 0)))).work, Some(Work::Working));
}

// ---- Done when 5: every run is in the audit trail with who set it ----

#[test]
fn every_run_is_in_the_audit_trail_with_who_set_it_and_no_text() {
    let (d, mut s) = open("audit");
    let id = monday_8am(&mut s);
    let started = start_due(&mut s, &Z, at(22, 9, 0), true);
    let svc = Fake::replying("A made-up draft.");
    execute(&mut s, &gate(&d, 100), &svc, &started[0], at(22, 9, 1));
    s.assistant_schedule_pause(id, true, &Z, at(22, 10, 0)).unwrap();
    s.assistant_schedule_delete(id, at(22, 11, 0)).unwrap();

    let events = text(&d, "SELECT event FROM audit ORDER BY seq");
    assert_eq!(events, ["schedule_set", "schedule_run_started", "schedule_run_ended", "schedule_changed", "schedule_changed"]);
    let shown = |event: &str| -> Value { serde_json::from_str(&text(&d, &format!("SELECT shown FROM audit WHERE event = '{event}' LIMIT 1")).remove(0)).unwrap() };
    let set = shown("schedule_set");
    assert_eq!((set["schedule"].as_i64(), set["set_by"].as_str()), (Some(id), Some("officer")));
    let run = shown("schedule_run_started");
    assert_eq!(run["schedule"], id);
    assert_eq!(run["occurrence"], at(21, 8, 0));
    assert_eq!(run["set_by"], "officer");
    assert_eq!(run["set_at"], at(9, 10, 0));
    assert_eq!(run["late"], true);
    let end = shown("schedule_run_ended");
    assert_eq!((end["outcome"].as_str(), end["set_by"].as_str(), end["late"].as_bool()), (Some("ready"), Some("officer"), Some(true)));
    // The run's record names its task, so the trail can be followed to the item.
    assert_eq!(count(&d, &format!("SELECT count(*) FROM audit WHERE event = 'schedule_run_started' AND item = {}", started[0].claim.item())), 1);
    // No title, draft or other text of the officer's is in any audit record.
    for all in text(&d, "SELECT coalesce(shown, '') FROM audit") {
        assert!(!all.contains("Draft") && !all.contains("made-up"), "{all}");
    }
    // A run's end is written once.
    s.assistant_run_end(&started[0].claim, "failed", at(22, 12, 0)).unwrap();
    assert_eq!(count(&d, "SELECT count(*) FROM audit WHERE event = 'schedule_run_ended'"), 1);
}

#[test]
fn the_audit_trail_stays_a_valid_chain_after_schedule_events() {
    let (d, mut s) = open("chain");
    monday_8am(&mut s);
    let started = start_due(&mut s, &Z, at(14, 8, 1), true);
    execute(&mut s, &gate(&d, 100), &Fake::replying("x"), &started[0], at(14, 8, 2));
    let export = s.export_audit().unwrap();
    // One control line, then a record per event, each with its hash.
    let lines: Vec<&str> = export.lines().collect();
    assert_eq!(lines.len(), 1 + 3);
    assert!(lines[1..].iter().all(|l| serde_json::from_str::<Value>(l).unwrap()["hash"].is_string()));
}

// ---- Done when 4: no polling and no timer while idle ----

#[test]
fn the_scheduled_code_starts_no_timer_and_polls_nothing() {
    // The schedule is checked when an event the app already has happens (launch, wake, the canvas opening, an
    // item changing) or the reminder the operating system held is clicked (decision 0010). Nothing here waits.
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in ["scheduled.rs", "schedules.rs", "store/schedules.rs"] {
        let body = std::fs::read_to_string(src.join(file)).unwrap();
        let code: String = body.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        let code = code.split("#[cfg(test)]").next().unwrap();
        for banned in ["sleep(", "Instant", "interval", "tokio", "Timer", "timer(", "thread::spawn", "loop {", "while ", "recv_timeout", "park_timeout", "schedule_at", " after("] {
            assert!(!code.contains(banned), "{file} uses {banned}");
        }
    }
    // The only thread the run path makes is the runner's, one per started run, in lib.rs: it ends with the run.
    let lib = std::fs::read_to_string(src.join("lib.rs")).unwrap();
    let runner = lib.split("fn install_scheduled_runner").nth(1).unwrap().split("\n}\n").next().unwrap();
    assert_eq!(runner.matches("thread::spawn").count(), 1);
    assert!(!runner.contains("sleep(") && !runner.contains("loop"));
    // And the pass that runs on events is the rules' own: no second entry point starts one.
    let rules = std::fs::read_to_string(src.join("rules.rs")).unwrap();
    assert_eq!(rules.matches("scheduled::tick(").count(), 1);
    for other in ["wake.rs", "notify.rs", "window.rs"] {
        assert!(!std::fs::read_to_string(src.join(other)).unwrap().contains("scheduled::"), "{other}");
    }
}

// ---- the pure part: which occurrence is due, which is next ----


fn day(d: u32) -> Date {
    Date { y: 2026, m: 12, d }
}

/// Monday 2026-12-14 is the anchor. 8am.
fn every_monday_8am() -> Recurrence {
    Recurrence { every: Every::Weekly, anchor: day(14), minute: 8 * 60, from_at: Z.at(day(10), 0) }
}

#[test]
fn nothing_is_due_before_the_first_occurrence_and_it_is_next() {
    let r = every_monday_8am();
    assert_eq!(day(14).weekday(), 0);
    let now = Z.at(day(13), 9 * 60);
    assert_eq!(latest_due(&r, &Z, now), None);
    assert_eq!(next_after(&r, &Z, now), Some(Occurrence { date: day(14), at: Z.at(day(14), 480) }));
}

#[test]
fn due_from_the_minute_it_falls_and_next_moves_a_week() {
    let r = every_monday_8am();
    let at = Z.at(day(14), 480);
    assert_eq!(latest_due(&r, &Z, at - 1), None);
    assert_eq!(latest_due(&r, &Z, at), Some(Occurrence { date: day(14), at }));
    assert_eq!(next_after(&r, &Z, at), Some(Occurrence { date: day(21), at: Z.at(day(21), 480) }));
}

#[test]
fn after_a_stretch_asleep_only_the_latest_occurrence_is_due() {
    let r = every_monday_8am();
    // Wednesday of the third week: Monday the 28th is the one due, not the 14th and 21st as well.
    let now = Z.at(day(30), 12 * 60);
    assert_eq!(latest_due(&r, &Z, now).unwrap().date, day(28));
}

#[test]
fn today_before_the_time_leaves_last_weeks_as_the_latest() {
    let r = every_monday_8am();
    let now = Z.at(day(21), 7 * 60);
    assert_eq!(latest_due(&r, &Z, now).unwrap().date, day(14));
}

#[test]
fn an_occurrence_before_from_at_never_runs() {
    let mut r = every_monday_8am();
    // Resumed on Wednesday the 16th: Monday the 14th is skipped, the 21st is next.
    r.from_at = Z.at(day(16), 10 * 60);
    let now = Z.at(day(17), 9 * 60);
    assert_eq!(latest_due(&r, &Z, now), None);
    assert_eq!(next_after(&r, &Z, now).unwrap().date, day(21));
}

#[test]
fn the_anchor_of_a_new_weekly_schedule_is_the_next_time_that_weekday_comes() {
    // Set Monday 14th at 9am for "Monday 8am": next Monday. Set Monday 7am: that day.
    assert_eq!(first_anchor(0, 480, &Z, Z.at(day(14), 9 * 60)), Some(day(21)));
    assert_eq!(first_anchor(0, 480, &Z, Z.at(day(14), 7 * 60)), Some(day(14)));
    assert_eq!(first_anchor(3, 480, &Z, Z.at(day(14), 9 * 60)), Some(day(17)));
}

#[test]
fn monthly_clamps_to_the_end_of_a_short_month() {
    let r = Recurrence { every: Every::Monthly, anchor: Date { y: 2027, m: 1, d: 31 }, minute: 540, from_at: 0 };
    let now = Z.at(Date { y: 2027, m: 2, d: 1 }, 0);
    assert_eq!(next_after(&r, &Z, now).unwrap().date, Date { y: 2027, m: 2, d: 28 });
}

#[test]
fn words() {
    assert_eq!(clock(480), "8am");
    assert_eq!(clock(8 * 60 + 30), "8:30am");
    assert_eq!(clock(0), "12am");
    assert_eq!(clock(13 * 60), "1pm");
    assert_eq!(describe(Every::Weekly, day(14), 480), "Every Monday at 8am");
}
