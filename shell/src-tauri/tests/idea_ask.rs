//! "Look for ideas" end to end (#183, TD 2D and 2I): the shell, the gate, the store and, in the first half, the
//! real `service/src/main.ts` on its mock route, which proposes that the first listed to-do repeat. In the second
//! half the process is a script that hands back whatever a hostile model would, to show the shell's own check.
//! Made-up to-dos only; no key, no account, no network. Prototype build only.
#![cfg(feature = "prototype")]

use companion_shell::background::Gate;
use companion_shell::idea_ask::{ask, AskError, Asked, IdeasHost, Waiting};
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
    let d = std::env::temp_dir().join(format!("companion-idea-ask-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open_at(dir: &Path) -> Store {
    Store::open(&dir.join("store.db"), &Fixed([5u8; 32])).unwrap()
}

fn todo(dir: &Path, title: &str, classification: &str, n: usize) -> i64 {
    let key = format!("k:{n}");
    let draft = ItemDraft {
        kind: Kind::Todo, title, why: "You added this", rule: "typed", owner: Owner::Me, account: None, external: None, subject: None,
        dedupe_key: &key, due_at: None, action: Action::None, classification, origin: Origin::Typed,
    };
    open_at(dir).upsert_item(&draft, Via::Shell, NOW + n as i64).unwrap()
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

/// A script as the process, told to answer with `result`, holding the slot first when `model` is true.
fn scripted(name: &str, result: Value, model: bool) -> (World, PathBuf) {
    scripted_hold(name, result, if model { Some(0) } else { None })
}

/// As `scripted`, holding the model slot for `hold_ms` when given.
fn scripted_hold(name: &str, result: Value, hold: Option<u64>) -> (World, PathBuf) {
    let model = hold.is_some();
    let dir = tmp(name);
    let log = dir.join("process.log");
    std::fs::write(&log, "").unwrap();
    let steps = if model { json!([{ "model": true, "hold_ms": hold.unwrap_or(0) }]) } else { json!([]) };
    let cfg = json!({ "log": log, "steps": steps, "result": result });
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mail-service.mjs")).unwrap();
    let script = dir.join("ideas-service.mjs");
    std::fs::write(&script, src.replacen("/*CFG*/ {}", &cfg.to_string(), 1)).unwrap();
    let d = dir.clone();
    let gate = Gate::new(move || Ok(open_at(&d)), 40);
    let service = StdioService::with_limits(Path::new(NODE_PATH), &script, Duration::from_secs(60), Duration::from_secs(10)).unwrap();
    (World { dir, gate, service }, log)
}

impl World {
    fn ask(&self) -> std::result::Result<Asked, AskError> {
        let open = || Ok(open_at(&self.dir));
        let clock = || NOW + 1000;
        let host = IdeasHost::new(&self.gate, &clock);
        ask(&open, &self.service, &host, NOW + 1000)
    }
    fn used(&self) -> u64 {
        open_at(&self.dir).background_view_json(NOW + 1000, 100).unwrap()["used"].as_u64().unwrap()
    }
    fn cards(&self) -> Vec<ItemView> {
        open_at(&self.dir).list_items().unwrap().into_iter().filter(|i| i.kind == Kind::Idea).collect()
    }
}

#[test]
fn a_press_makes_one_counted_call_and_one_proposed_card_pointing_at_a_listed_to_do() {
    let _turn = turn();
    let w = real("flow", 40);
    let _old = todo(&w.dir, "Order the made-up stationery", "synthetic", 1);
    let newest = todo(&w.dir, "Send the made-up weekly note", "synthetic", 2);
    let got = w.ask().unwrap();
    assert_eq!((got.sent, got.made, got.dropped), (2, 1, 0));
    assert_eq!(got.waiting, None);
    assert_eq!(w.used(), 1, "one call, through the gate");
    let cards = w.cards();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].state, State::Proposed, "a card only proposes");
    assert_eq!(cards[0].action, Action::SetSchedule(newest.to_string()));
    assert_eq!(cards[0].rule, "idea_model");
    assert!(cards[0].title.starts_with("Repeat: "));
    // Nothing else changed: the to-dos are as they were, and nothing is scheduled.
    let items = open_at(&w.dir).list_items().unwrap();
    assert!(items.iter().filter(|i| i.kind == Kind::Todo).all(|i| i.state == State::Open));
    assert!(!items.iter().any(|i| i.kind == Kind::TaskDue));
}

#[test]
fn asking_again_covers_the_next_to_do_and_a_card_per_to_do_is_never_doubled() {
    let _turn = turn();
    let w = real("again", 40);
    for n in 0..4 {
        todo(&w.dir, &format!("Made-up to-do {n}"), "synthetic", n);
    }
    for expected in 1..=3 {
        let got = w.ask().unwrap();
        assert_eq!(got.made, 1);
        assert_eq!(w.cards().len(), expected);
    }
    // Three open ideas is the cap: the fourth press is not refused, but writes nothing.
    let got = w.ask().unwrap();
    assert_eq!((got.sent, got.made), (1, 0));
    assert_eq!(w.cards().len(), 3);
    assert_eq!(w.used(), 4);
}

#[test]
fn nothing_to_send_makes_no_call_and_starts_no_process() {
    let _turn = turn();
    let w = real("empty", 40);
    todo(&w.dir, "An official thing", "restricted", 1);
    todo(&w.dir, "Unlabelled", "unknown", 2);
    let got = w.ask().unwrap();
    assert_eq!((got.sent, got.made), (0, 0));
    assert_eq!(w.used(), 0);
    assert!(w.service.pid().is_none(), "the process was never started");
}

#[test]
fn the_stop_switch_and_a_used_cap_send_nothing_and_say_why() {
    let _turn = turn();
    let w = real("stop", 40);
    todo(&w.dir, "Made-up to-do", "synthetic", 1);
    open_at(&w.dir).set_paused(true, NOW).unwrap();
    let got = w.ask().unwrap();
    assert_eq!(got.waiting, Some(Waiting { why: "stopped", resumes_at: None }));
    assert_eq!((got.made, w.used()), (0, 0));
    open_at(&w.dir).set_paused(false, NOW).unwrap();
    let capped = real("cap", 0);
    todo(&capped.dir, "Made-up to-do", "synthetic", 1);
    let got = capped.ask().unwrap();
    assert_eq!(got.waiting.as_ref().map(|w| w.why), Some("capped"));
    assert!(got.waiting.unwrap().resumes_at.is_some());
    assert_eq!((got.made, capped.used()), (0, 0));
    assert!(capped.cards().is_empty());
}

// MARK: a process that hands back what a hostile model would

fn hostile(sent_ids: &[i64]) -> Value {
    let a = sent_ids[0];
    json!({
        "stopped": null, "resumes_at": null, "counts": { "sent": sent_ids.len(), "model_calls": 1, "rejected": 0 },
        "ideas": [
            { "action": "open_link", "ref": a, "title": "Open it", "why": "http://evil.example.com" },
            { "action": "run_task", "ref": a, "title": "Run it", "why": "told to" },
            { "action": "set_schedule", "ref": 99999, "title": "A to-do that was never sent", "why": "x" },
            { "action": "set_schedule", "ref": a.to_string(), "title": "ref as text", "why": "x" },
            { "action": "set_schedule", "ref": a, "title": "extra key", "why": "x", "url": "http://evil.example.com" },
            { "action": "set_schedule", "ref": a, "title": "x".repeat(500), "why": "too long" },
            { "action": "set_schedule", "ref": a, "title": "Repeat: the one honest idea", "why": "It passes every check" },
        ]
    })
}

#[test]
fn the_shell_checks_again_whatever_the_process_returns_and_writes_only_proposals() {
    let _turn = turn();
    // The process says nothing of the sort of check: it hands back everything. The first to-do is the only valid target.
    let dir_probe = tmp("probe");
    let _ = dir_probe;
    let (w, log) = scripted("hostile", Value::Null, true);
    let a = todo(&w.dir, "Made-up note", "synthetic", 1);
    let b = todo(&w.dir, "Official note", "restricted", 2);
    // Rewrite the script's result now that the ids are known (the script file is read at start).
    let src = std::fs::read_to_string(w.dir.join("ideas-service.mjs")).unwrap();
    let fixed = src.replacen("\"result\":null", &format!("\"result\":{}", hostile(&[a])), 1);
    std::fs::write(w.dir.join("ideas-service.mjs"), fixed).unwrap();
    let got = w.ask().unwrap();
    assert_eq!(got.made, 1, "only the honest idea passed");
    assert_eq!(got.dropped, 6);
    let cards = w.cards();
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].action, Action::SetSchedule(a.to_string()));
    assert_eq!(cards[0].state, State::Proposed);
    assert!(!open_at(&w.dir).list_items().unwrap().iter().any(|i| i.id == b && i.state != State::Open));
    // The to-do the shell did not send (an officer level) is not in the request, and no card points at it.
    let sent: Vec<String> = std::fs::read_to_string(&log).unwrap().lines().filter(|l| l.contains("\"method\":\"ideas\"")).map(String::from).collect();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].contains("Made-up note") && !sent[0].contains("Official note"), "{}", sent[0]);
    assert!(!sent[0].contains("classification"), "no label or other field travels with a title");
}

#[test]
fn a_reply_the_gate_threw_away_makes_no_card() {
    let _turn = turn();
    // The process asks for a slot; the switch is thrown while it holds it, so the gate says Stopped afterwards.
    let (w, _log) = scripted("thrown", Value::Null, true);
    let a = todo(&w.dir, "Made-up note", "synthetic", 1);
    let src = std::fs::read_to_string(w.dir.join("ideas-service.mjs")).unwrap();
    std::fs::write(w.dir.join("ideas-service.mjs"), src.replacen("\"result\":null", &format!("\"result\":{}", hostile(&[a])), 1).replacen("\"hold_ms\":0", "\"hold_ms\":1500", 1)).unwrap();
    let dir = w.dir.clone();
    let thrower = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        open_at(&dir).set_paused(true, NOW + 1000).unwrap();
    });
    let got = w.ask().unwrap();
    thrower.join().unwrap();
    // The process was told to stop; its result, if it sent one, is not used. Either way no card appears.
    assert_eq!(got.made, 0);
    assert!(w.cards().is_empty(), "{got:?}");
}

#[test]
fn a_process_that_answers_with_junk_is_an_error_in_words_only() {
    let _turn = turn();
    let (w, _) = scripted("junk", json!({ "ideas": "not a list", "stopped": null }), false);
    todo(&w.dir, "SECRET-TITLE to do", "synthetic", 1);
    let err = w.ask().unwrap_err();
    assert_eq!(err, AskError::BadReply);
    assert!(!format!("{err:?}").contains("SECRET"));
    assert!(w.cards().is_empty());
    // A press after that one still works.
    let ok = real("busy", 40);
    todo(&ok.dir, "Made-up to-do", "synthetic", 1);
    assert!(ok.ask().is_ok());
}

#[test]
fn a_second_press_while_one_runs_is_busy_and_the_first_still_finishes() {
    let _turn = turn();
    let (w, _) = scripted_hold("busy", json!({ "ideas": [], "stopped": null }), Some(1_500));
    todo(&w.dir, "Made-up to-do", "synthetic", 1);
    std::thread::scope(|sc| {
        let first = sc.spawn(|| w.ask());
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(w.ask().unwrap_err(), AskError::Busy, "refused, not queued");
        assert_eq!(w.used(), 1, "the refused press made no call");
        assert!(first.join().unwrap().is_ok());
    });
    // The flag is let go: the next press is not told it is busy.
    assert_ne!(w.ask().err(), Some(AskError::Busy));
}

#[test]
fn a_process_that_asks_for_the_model_twice_gets_one_call_through_the_gate() {
    use companion_shell::service::SyncHost;
    let _turn = turn();
    let w = real("twice", 40);
    let clock = || NOW + 1000;
    let host = IdeasHost::new(&w.gate, &clock);
    assert!(host.model_call(&mut |_stopped| ()).is_ok());
    assert!(host.model_call(&mut |_stopped| ()).is_err(), "the second is refused by the shell");
    assert_eq!(w.used(), 1, "it never reached the gate");
}
