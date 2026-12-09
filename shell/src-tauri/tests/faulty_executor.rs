//! What a faulty or hostile executor could still distort after #112, each refused (#130). Made-up data only.

use companion_shell::approval::{drive_with, record_forced_stop, run_replay, ItemObserver, Observed, RunContext};
use companion_shell::listrun::{require_approval_step, run_rows, Outcome, RunParams, AWAITING, PENDING, UNKNOWN};
use companion_shell::store::{Fixed, Store};
use companion_shell::usage::Tally;
use serde_json::{json, Value};
use std::io::Cursor;
use std::path::Path;

static NO_LOG: Tally = Tally::off();

const GATED: &str = r#"{"steps":[{"id":"s1","action":"press","target":{"role":"AXButton"},"consequential":"yes"}]}"#;

fn store() -> Store {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let k = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("companion-faulty-{}-{n}-{k}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Store::open(&dir.join("s.db"), &Fixed([5u8; 32])).unwrap()
}

fn ctx() -> RunContext {
    RunContext { officer: "officer-1".into(), task_ref: "tsk_x@1".into(), run: "run_1".into(), item: None }
}

fn line(v: Value) -> String {
    format!("{v}\n")
}

/// A card with every key the executor sends.
fn full_card(step: &str) -> Value {
    json!({"step":step,"task":"Test task","app":"com.example.test","will_do":"press the AXButton \"Create\"",
           "unknown":false,"undoable_claim":false,"inputs":[{"name":"full_name","value":"Test Person"}],"constants":[]})
}

fn with(mut card: Value, key: &str, value: Value) -> Value {
    card[key] = value;
    card
}

fn card(card: Value) -> String {
    line(json!({"jsonrpc":"2.0","id":"c","method":"approval.request","params":{"card":card}}))
}

fn append(id: &str, event: &str, step: &str) -> String {
    line(json!({"jsonrpc":"2.0","id":id,"method":"audit.append","params":{"event":event,"step":step}}))
}

fn approved() -> String {
    append("a", "approved", "s5")
}

fn progress(state: &str, step: &str) -> String {
    line(json!({"jsonrpc":"2.0","method":"run.progress","params":{"state":state,"step":step}}))
}

#[derive(Default)]
struct Commits(u32);
impl ItemObserver for Commits {
    fn commit_begins(&mut self, _store: &mut Store) -> bool {
        self.0 += 1;
        true
    }
}

struct Seen {
    cards: Vec<Value>,
    /// Whether each `approved` was accepted.
    accepted: Vec<bool>,
    records: Vec<Value>,
    commits: u32,
}

/// Drives `input`, saying yes to every card that is shown.
fn drive(input: String) -> Seen {
    let mut s = store();
    let mut out = Vec::new();
    let mut cards = Vec::new();
    let mut commits = Commits::default();
    let input = input + &line(json!({"jsonrpc":"2.0","id":1,"result":{}}));
    let mut yes = |c: &Value| {
        cards.push(c.clone());
        true
    };
    drive_with(Cursor::new(input), &mut out, &mut s, &ctx(), 1, &|| 1, &mut yes, &mut |_| {}, &mut Observed::default(), &mut commits, &mut |_| None).unwrap();
    let accepted = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .filter(|r| r["id"] == "a")
        .map(|r| r.get("error").is_none())
        .collect();
    let records = s.export_audit().unwrap().lines().skip(1).map(|l| serde_json::from_str(l).unwrap()).collect();
    Seen { cards, accepted, records, commits: commits.0 }
}

#[test]
fn an_unused_yes_ends_at_any_other_record() {
    for event in ["rejected", "run_stopped", "run_finished"] {
        let r = drive(card(full_card("s5")) + &append("o", event, "s5") + &approved());
        assert_eq!((r.accepted, r.records.len(), r.commits), (vec![false], 1, 0), "{event}");
    }
}

#[test]
fn an_unused_yes_ends_when_progress_moves_past_its_step() {
    for (state, step) in [("done", "s5"), ("started", "s6")] {
        let r = drive(card(full_card("s5")) + &progress(state, step) + &approved());
        assert_eq!((r.accepted, r.records.len(), r.commits), (vec![false], 0, 0), "{state}");
    }
}

#[test]
fn a_pause_between_the_yes_and_the_record_keeps_the_yes() {
    let r = drive(card(full_card("s5")) + &progress("paused", "s5") + &progress("resumed", "s5") + &approved());
    assert_eq!((r.accepted, r.records.len(), r.commits), (vec![true], 1, 1));
}

#[test]
fn the_card_is_rebuilt_from_known_fields_and_a_mistyped_one_is_a_no() {
    let r = drive(card(with(full_card("s5"), "extra", json!("x"))) + &approved());
    assert_eq!(r.cards[0].get("extra"), None);
    let kept: Value = serde_json::from_str(r.records[0]["shown"].as_str().unwrap()).unwrap();
    assert_eq!(kept, r.cards[0]);

    let mut no_will_do = full_card("s5");
    no_will_do.as_object_mut().unwrap().remove("will_do");
    for bad in [
        with(full_card("s5"), "summary", json!({"text":"x"})),
        with(full_card("s5"), "undoable_claim", json!("false")),
        with(full_card("s5"), "inputs", json!([{"name":"n","value":7}])),
        with(full_card("s5"), "constants", json!([{"name":"n","value":"v","note":"never drawn"}])),
        no_will_do,
    ] {
        let r = drive(card(bad.clone()) + &approved());
        assert_eq!((r.cards.len(), r.accepted, r.records.len(), r.commits), (0, vec![false], 0, 0), "{bad}");
    }
}

#[test]
fn an_oversize_card_is_a_no_and_an_unknown_large_field_is_dropped() {
    let r = drive(card(with(full_card("s5"), "summary", json!("x".repeat(20_000)))) + &approved());
    assert_eq!((r.cards.len(), r.accepted, r.records.len()), (0, vec![false], 0));
    let r = drive(card(with(full_card("s5"), "extra", json!("x".repeat(3 * 1024 * 1024)))) + &approved());
    assert_eq!((r.cards.len(), r.accepted), (1, vec![true]));
    let shown = r.records[0]["shown"].as_str().unwrap();
    assert!(shown.len() <= 16 * 1024 && !shown.contains("extra"), "{} bytes", shown.len());
}

#[test]
fn a_task_with_a_step_id_outside_the_schema_does_not_start() {
    let mut s = store();
    let mut run = |task: Value| {
        run_replay(Path::new("/nonexistent/executor"), &mut s, &ctx(), &task, &json!({}), None, &mut |_| false).unwrap_err()
    };
    let why = run(json!({"steps":[{"id":"s1\u{7}"}]}));
    assert!(why.contains("step id"), "{why}");
    // A good id gets as far as starting the executor.
    let why = run(json!({"steps":[{"id":"s1"}]}));
    assert!(why.contains("cannot start"), "{why}");
    assert_eq!(s.audit_count().unwrap(), 0);
}

#[test]
fn a_forced_stop_after_the_executor_recorded_the_finish_writes_nothing() {
    let mut s = store();
    let seen = Observed { finish_recorded: true, ..Observed::default() };
    record_forced_stop(&mut s, &ctx(), &json!({"steps":[{"id":"s1"}]}), &seen, 1).unwrap();
    assert_eq!(s.audit_count().unwrap(), 0);
}

/// A list run `run_1` of three rows over a task with one approval step.
fn list_store() -> Store {
    let mut s = store();
    s.save_task("tsk_x", "Test task", GATED, 1).unwrap();
    s.start_run("run_1", "tsk_x", 1, "{}", 1).unwrap();
    s.create_run_items("run_1", 3).unwrap();
    s
}

fn params<'a>(rows: &'a [Value], stop: &'a dyn Fn() -> bool) -> RunParams<'a> {
    RunParams { run: "run_1", task_ref: "tsk_x@1", officer: "Test Officer", rows, from: None, stop, usage: &NO_LOG }
}

#[test]
fn a_list_run_with_a_step_id_outside_the_schema_does_not_start() {
    let mut s = store();
    s.save_task("tsk_id", "Bad id", &GATED.replace(r#""id":"s1""#, r#""id":"s1\u0007""#), 1).unwrap();
    let why = require_approval_step(&s, "tsk_id", 1).unwrap_err();
    assert!(why.contains("step id"), "{why}");
}

#[test]
fn a_row_finished_without_any_approval_is_unknown() {
    let mut s = list_store();
    let rows = vec![json!({}); 3];
    let never = || false;
    let out = run_rows(&mut s, &params(&rows, &never), &mut |_, _, _, _| Ok(json!({"outcome":"finished"}))).unwrap();
    assert_eq!(out, Outcome::Stopped { item: 1, state: UNKNOWN.into() });
    assert_eq!(s.item_state("run_1", 1).unwrap().as_deref(), Some(UNKNOWN));
}

#[test]
fn a_refusal_whose_mark_was_not_saved_still_ends_the_row_unknown() {
    let mut s = list_store();
    let rows = vec![json!({}); 3];
    let never = || false;
    let out = run_rows(&mut s, &params(&rows, &never), &mut |st, _, _, obs| {
        obs.approval_asked(st);
        // The row is moved from under the refusal, so its write misses, as a failed save would.
        assert!(st.move_run_item("run_1", 1, &[AWAITING], PENDING, None).unwrap());
        obs.approval_refused(st);
        Ok(json!({"outcome":"stopped","step":"s1"}))
    })
    .unwrap();
    assert_eq!(out, Outcome::Stopped { item: 1, state: UNKNOWN.into() });
    let out = run_rows(&mut s, &params(&rows, &never), &mut |_, _, _, _| panic!("must not run")).unwrap();
    assert_eq!(out, Outcome::Blocked { unknown: vec![1], diverged: vec![] });
}
