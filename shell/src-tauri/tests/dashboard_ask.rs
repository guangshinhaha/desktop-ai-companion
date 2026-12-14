//! "Make a view" end to end (#184, PRD F-4, TD 2D): the shell, the gate, the store and, in the first half, the
//! real `service/src/main.ts` on its mock route. In the second half the process is a script that hands back
//! whatever a hostile model would, to show the shell's own check. The model is sent the request and nothing
//! else; a saved view is drawn later with no model. Made-up data only; no key, no account, no network.
//! Prototype build only.
#![cfg(feature = "prototype")]

use companion_shell::background::Gate;
use companion_shell::dashboard_ask::{ask, AskError, Asked};
use companion_shell::idea_ask::{IdeasHost, Waiting};
use companion_shell::service::{StdioService, NODE_PATH, SCRIPT_PATH};
use companion_shell::store::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const NOW: i64 = 1_800_000_000;

/// One press runs at a time in the shell, so the tests that press take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-dashboard-ask-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open_at(dir: &Path) -> Store {
    Store::open(&dir.join("store.db"), &Fixed([7u8; 32])).unwrap()
}

fn todo(dir: &Path, title: &str, n: usize) {
    let key = format!("k:{n}");
    let draft = ItemDraft {
        kind: Kind::Todo, title, why: "You added this", rule: "typed", owner: Owner::Me, account: None, external: None, subject: None,
        dedupe_key: &key, due_at: Some(NOW - 100), action: Action::None, classification: "synthetic", origin: Origin::Typed,
    };
    open_at(dir).upsert_item(&draft, Via::Shell, NOW + n as i64).unwrap();
}

struct World {
    dir: PathBuf,
    gate: Gate,
    service: StdioService,
}

/// The real process, on the mock route.
fn real(name: &str, cap: u32) -> World {
    let dir = tmp(name);
    let d = dir.clone();
    let gate = Gate::new(move || Ok(open_at(&d)), cap);
    let service = StdioService::with_limits(Path::new(NODE_PATH), Path::new(SCRIPT_PATH), Duration::from_secs(60), Duration::from_secs(20)).unwrap();
    World { dir, gate, service }
}

/// A script as the process, told to answer with `result`, taking `models` slots first.
fn scripted(name: &str, result: Value, models: usize) -> (World, PathBuf) {
    scripted_hold(name, result, models, 0)
}

fn scripted_hold(name: &str, result: Value, models: usize, hold_ms: u64) -> (World, PathBuf) {
    let dir = tmp(name);
    let log = dir.join("process.log");
    std::fs::write(&log, "").unwrap();
    let steps: Vec<Value> = (0..models).map(|_| json!({ "model": true, "hold_ms": hold_ms })).collect();
    let cfg = json!({ "log": log, "steps": steps, "result": result });
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mail-service.mjs")).unwrap();
    let script = dir.join("dashboard-service.mjs");
    std::fs::write(&script, src.replacen("/*CFG*/ {}", &cfg.to_string(), 1)).unwrap();
    let d = dir.clone();
    let gate = Gate::new(move || Ok(open_at(&d)), 40);
    let service = StdioService::with_limits(Path::new(NODE_PATH), &script, Duration::from_secs(60), Duration::from_secs(10)).unwrap();
    (World { dir, gate, service }, log)
}

impl World {
    fn ask(&self, request: &str) -> std::result::Result<Asked, AskError> {
        let open = || Ok(open_at(&self.dir));
        let clock = || NOW + 1000;
        let host = IdeasHost::new(&self.gate, &clock);
        ask(&open, &self.service, &host, request, NOW + 1000)
    }
    fn used(&self) -> u64 {
        open_at(&self.dir).background_view_json(NOW + 1000, 100).unwrap()["used"].as_u64().unwrap()
    }
    fn views(&self) -> Vec<Saved> {
        open_at(&self.dir).dashboards().unwrap()
    }
}

fn good() -> Value {
    json!({ "title": "What is overdue", "widgets": [
        { "kind": "count", "from": "items", "where": { "state": "open", "overdue": true } },
        { "kind": "table", "from": "items", "group_by": "kind" },
    ] })
}

fn result(view: Value) -> Value {
    json!({ "view": view, "stopped": null, "resumes_at": null, "counts": { "model_calls": 1, "rejected": 0 } })
}

// ---------------------------------------------------------------- the real process

#[test]
fn a_plain_request_makes_one_counted_call_and_saves_one_view_that_draws_with_no_model() {
    let _turn = turn();
    let w = real("flow", 40);
    todo(&w.dir, "Made-up late to-do", 1);
    let got = w.ask("show me what is overdue").unwrap();
    assert!(got.saved.is_some() && !got.rejected && got.waiting.is_none(), "{got:?}");
    assert_eq!(w.used(), 1, "one call, through the gate");
    let views = w.views();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].title, "What is overdue");
    // Showing it any number of times asks no model: no process is needed and no call is counted.
    let s = open_at(&w.dir);
    for _ in 0..3 {
        let Drawn::Ready { widgets, .. } = s.draw_dashboard(views[0].id, NOW + 2000).unwrap() else { panic!() };
        assert_eq!(widgets[0]["n"], 1);
    }
    assert_eq!(w.used(), 1);
}

#[test]
fn a_request_that_is_not_one_plain_line_is_refused_before_anything_is_sent() {
    let _turn = turn();
    let w = real("request", 40);
    for bad in ["", "   ", "a\nb", "a\u{202e}b", "a\u{200b}b", &"x".repeat(301)] {
        assert_eq!(w.ask(bad).unwrap_err(), AskError::Request, "{bad:?}");
    }
    assert_eq!(w.used(), 0);
    assert!(w.service.pid().is_none(), "the process was never started");
    assert!(w.views().is_empty());
}

#[test]
fn the_stop_switch_and_a_used_cap_send_nothing_and_say_why() {
    let _turn = turn();
    let w = real("stop", 40);
    open_at(&w.dir).set_paused(true, NOW).unwrap();
    let got = w.ask("what is overdue").unwrap();
    assert_eq!(got.waiting, Some(Waiting { why: "stopped", resumes_at: None }));
    assert_eq!((got.saved, w.used()), (None, 0));
    open_at(&w.dir).set_paused(false, NOW).unwrap();
    let capped = real("cap", 0);
    let got = capped.ask("what is overdue").unwrap();
    assert_eq!(got.waiting.as_ref().map(|x| x.why), Some("capped"));
    assert!(got.waiting.unwrap().resumes_at.is_some());
    assert_eq!((got.saved, capped.used()), (None, 0));
    assert!(capped.views().is_empty());
}

#[test]
fn twelve_saved_views_refuse_the_next_press_without_a_call() {
    let _turn = turn();
    let w = real("full", 40);
    for n in 0..MAX_VIEWS {
        let v = companion_shell::dashboard::parse(&json!({ "title": format!("V{n}"), "widgets": [{ "kind": "count", "from": "items" }] })).unwrap();
        open_at(&w.dir).save_dashboard(&v, NOW).unwrap().unwrap();
    }
    assert_eq!(w.ask("one more").unwrap_err(), AskError::Full);
    assert_eq!(w.used(), 0);
    assert!(w.service.pid().is_none());
}

// ---------------------------------------------------------------- what the process is sent

#[test]
fn the_process_is_sent_the_request_and_no_row() {
    let _turn = turn();
    let (w, log) = scripted("sent", result(good()), 1);
    todo(&w.dir, "SECRET-TITLE made-up to-do", 1);
    todo(&w.dir, "Another SECRET-TITLE", 2);
    let got = w.ask("what is overdue this week").unwrap();
    assert!(got.saved.is_some());
    let text = std::fs::read_to_string(&log).unwrap();
    let sent: Vec<&str> = text.lines().filter(|l| l.contains("\"method\":\"dashboard\"")).collect();
    assert_eq!(sent.len(), 1);
    let line: Value = serde_json::from_str(sent[0]).unwrap();
    assert_eq!(line["in"]["params"], json!({ "request": "what is overdue this week" }), "the request is the only param");
    assert!(!text.contains("SECRET"), "no to-do reached the process: {text}");
    assert!(!text.contains("classification"));
}

// ---------------------------------------------------------------- a process that hands back what a hostile model would

fn hostile_views() -> Vec<(&'static str, Value)> {
    let w = json!({ "kind": "count", "from": "items" });
    vec![
        ("an extra top key", json!({ "title": "T", "widgets": [w.clone()], "html": "<script>alert(1)</script>" })),
        ("an unknown source", json!({ "title": "T", "widgets": [{ "kind": "list", "from": "audit" }] })),
        ("an unknown filter", json!({ "title": "T", "widgets": [{ "kind": "count", "from": "items", "where": { "title": "x" } }] })),
        ("an operator as a value", json!({ "title": "T", "widgets": [{ "kind": "count", "from": "items", "where": { "state": { "$ne": "open" } } }] })),
        ("code in a widget", json!({ "title": "T", "widgets": [{ "kind": "count", "from": "items", "code": "fetch('http://evil.example.com')" }] })),
        ("five widgets", json!({ "title": "T", "widgets": [w.clone(), w.clone(), w.clone(), w.clone(), w] })),
        ("a title with a direction mark", json!({ "title": "a\u{202e}b", "widgets": [{ "kind": "count", "from": "items" }] })),
        ("not an object", json!("<b>a view</b>")),
        ("a list", json!([good()])),
    ]
}

#[test]
fn the_shell_checks_again_whatever_the_process_returns_and_saves_nothing_that_is_not_a_view_of_known_parts() {
    let _turn = turn();
    for (n, (why, view)) in hostile_views().into_iter().enumerate() {
        let (w, _log) = scripted(&format!("hostile{n}"), result(view), 1);
        let got = w.ask("what is overdue").unwrap();
        assert!(got.rejected, "{why}");
        assert_eq!(got.saved, None, "{why}");
        assert!(w.views().is_empty(), "{why}");
        assert_eq!(w.used(), 1, "{why}: the call was spent, the reply was not kept");
    }
}

#[test]
fn what_is_saved_is_rebuilt_from_the_allowed_words_not_copied_from_the_reply() {
    let _turn = turn();
    // The keys are written in a different order, and a filter is spelled in a way that is still allowed.
    let view = json!({ "widgets": [{ "where": { "overdue": true, "owner": "me", "state": "open" }, "group_by": "state", "from": "items", "kind": "table" }], "title": "Mine, overdue" });
    let (w, _) = scripted("canon", result(view), 1);
    let got = w.ask("mine and overdue").unwrap();
    assert!(got.saved.is_some());
    let s = open_at(&w.dir);
    let Drawn::Ready { title, widgets } = s.draw_dashboard(got.saved.unwrap(), NOW).unwrap() else { panic!() };
    assert_eq!(title, "Mine, overdue");
    assert_eq!(widgets[0]["group_by"], "state");
}

#[test]
fn a_process_that_returns_a_view_without_asking_the_gate_makes_no_view() {
    let _turn = turn();
    let (w, _) = scripted("nogate", result(good()), 0);
    assert_eq!(w.ask("what is overdue").unwrap_err(), AskError::BadReply);
    assert!(w.views().is_empty());
    assert_eq!(w.used(), 0);
}

#[test]
fn a_reply_the_gate_threw_away_makes_no_view() {
    let _turn = turn();
    // The process asks for a slot and holds it; the switch is thrown meanwhile, so the gate says Stopped afterwards.
    let (w, _log) = scripted_hold("thrown", result(good()), 1, 1500);
    let dir = w.dir.clone();
    let thrower = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        open_at(&dir).set_paused(true, NOW + 1000).unwrap();
    });
    let got = w.ask("what is overdue").unwrap();
    thrower.join().unwrap();
    assert_eq!(got.saved, None, "{got:?}");
    assert!(w.views().is_empty());
}

#[test]
fn a_process_that_answers_with_junk_is_an_error_in_words_only() {
    let _turn = turn();
    let (w, _) = scripted("junk", json!({ "stopped": null }), 1);
    let err = w.ask("SECRET-REQUEST what is overdue").unwrap_err();
    assert_eq!(err, AskError::BadReply, "no view at all");
    assert!(!format!("{err:?}").contains("SECRET"));
    let (w2, _) = scripted("junk2", json!({ "view": null, "stopped": "capped" }), 1);
    assert_eq!(w2.ask("x").unwrap_err(), AskError::BadReply, "a stop the gate never gave");
    assert!(w.views().is_empty() && w2.views().is_empty());
    // A press after that one still works.
    let ok = real("after", 40);
    assert!(ok.ask("what is overdue").is_ok());
}

#[test]
fn a_process_that_asks_for_the_model_twice_gets_one_call_through_the_gate() {
    let _turn = turn();
    let (w, _) = scripted("twice", result(good()), 2);
    let got = w.ask("what is overdue").unwrap();
    assert!(got.saved.is_some());
    assert_eq!(w.used(), 1, "the second ask never reached the gate");
}

#[test]
fn a_second_press_while_one_runs_is_busy_and_the_first_still_finishes() {
    let _turn = turn();
    let (w, _) = scripted_hold("busy", result(good()), 1, 1500);
    std::thread::scope(|sc| {
        let first = sc.spawn(|| w.ask("what is overdue"));
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(w.ask("again").unwrap_err(), AskError::Busy, "refused, not queued");
        assert_eq!(w.used(), 1, "the refused press made no call");
        assert!(first.join().unwrap().is_ok());
    });
    assert_ne!(w.ask("what is overdue").err(), Some(AskError::Busy));
}

/// The dashboard files hold no call of their own to the gate: the one press reaches it through the reviewed host
/// the idea cards use, so the per-file count in `gmail_sync.rs` is not widened for dashboards (#184).
#[test]
fn the_dashboard_code_never_reaches_the_gate_or_the_counter_itself() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for f in ["dashboard.rs", "dashboard_ask.rs", "store/dashboards.rs"] {
        let text = std::fs::read_to_string(src.join(f)).unwrap();
        for needle in [".model_call(", "spend_sync_call(", "impl SyncHost", "Gate::new", "Gate::device", "chat::", "reqwest", "TcpStream"] {
            assert!(!text.contains(needle), "{f} holds {needle}");
        }
    }
}
