//! Tasks for the assistant (#171). Made-up tasks only, a fixed key, a fake clock and a fake chat service.
//! Done when: (1) a task shows Start and nothing runs before it, (2) the list shows the five states and a crash
//! shows failed, (3) the output stays in the app and the task path calls nothing beyond the adapter.

use companion_shell::assistant::{add_task, begin, run};
use companion_shell::chat::{Proposal, SendError, Service};
use companion_shell::rules::FixedZone;
use companion_shell::store::*;
use companion_shell::today::{act, list};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

const NOW: i64 = 1_000_000;

/// A level this build offers (made-up data in either build).
fn level() -> &'static str {
    companion_shell::chat::LEVELS[0]
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-assistant-{name}-{}-{nanos}", std::process::id()));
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

fn count(dir: &Path, sql: &str) -> i64 {
    let c = Connection::open(dir.join("s.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "01".repeat(32))).unwrap();
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

/// A fake chat service: counts and records every call, then replies, fails or panics.
struct Fake {
    seen: RefCell<Vec<Value>>,
    reply: std::result::Result<&'static str, SendError>,
    panics: bool,
    proposal: Option<&'static str>,
}
impl Fake {
    fn replying(text: &'static str) -> Fake {
        Fake { seen: RefCell::new(vec![]), reply: Ok(text), panics: false, proposal: None }
    }
    fn failing(e: SendError) -> Fake {
        Fake { seen: RefCell::new(vec![]), reply: Err(e), panics: false, proposal: None }
    }
    fn calls(&self) -> usize {
        self.seen.borrow().len()
    }
}
impl Service for Fake {
    fn chat(&self, body: &Value, on_text: &mut dyn FnMut(&str)) -> std::result::Result<Option<Proposal>, SendError> {
        self.seen.borrow_mut().push(body.clone());
        if self.panics {
            panic!("the service broke");
        }
        match &self.reply {
            Ok(t) => {
                on_text(t);
                Ok(self.proposal.map(|title| Proposal { title: title.into() }))
            }
            Err(SendError::AboveCeiling) => Err(SendError::AboveCeiling),
            Err(_) => Err(SendError::Unreachable),
        }
    }
}

fn task(s: &mut Store, title: &str, key: &str) -> i64 {
    add_task(s, title, level(), key, NOW).unwrap()["added"].as_i64().expect("added")
}

fn view(s: &Store, id: i64) -> ItemView {
    s.list_items().unwrap().into_iter().find(|i| i.id == id).expect("listed")
}

fn row(s: &Store, id: i64) -> Value {
    list(s, NOW).unwrap().into_iter().find(|r| r["id"] == id).expect("listed")
}

fn press() -> StartedBy<'static> {
    StartedBy::Button
}

// ---- Done when 1: it shows Start, and nothing runs before Start ----

#[test]
fn a_task_for_the_assistant_waits_open_and_not_started() {
    let (d, mut s) = open("add");
    let id = task(&mut s, "  Draft a reply to the made-up supplier  ", "a");
    let v = view(&s, id);
    assert_eq!((v.owner, v.work, v.state), (Owner::Assistant, Some(Work::NotStarted), State::Open));
    assert_eq!(v.title, "Draft a reply to the made-up supplier");
    assert_eq!(v.classification, level());
    let r = row(&s, id);
    assert_eq!((r["owner"].as_str(), r["work"].as_str(), r["state"].as_str()), (Some("assistant"), Some("not_started"), Some("open")));
    // Nothing but the creation is on its history: no start, no run.
    assert_eq!(count(&d, &format!("SELECT count(*) FROM item_events WHERE item = {id}")), 1);
    assert_eq!(count(&d, "SELECT count(*) FROM assistant_output"), 0);
}

#[test]
fn a_task_needs_a_title_and_a_known_classification() {
    let (_d, mut s) = open("bad");
    assert!(add_task(&mut s, "   ", level(), "a", NOW).is_err());
    assert!(add_task(&mut s, "x", "top-secret-ish", "b", NOW).is_err());
    // Nothing chosen is stored as unknown, which the adapter refuses, so the task fails rather than leaks.
    let id = add_task(&mut s, "x", "", "c", NOW).unwrap()["added"].as_i64().unwrap();
    assert_eq!(view(&s, id).classification, "unknown");
}

#[test]
fn accepting_a_proposal_changes_state_only_and_nothing_runs() {
    let (_d, mut s) = open("accept");
    let draft = ItemDraft {
        kind: Kind::Todo,
        title: "Summarise the made-up memo",
        why: "Suggested",
        rule: "chat",
        owner: Owner::Assistant,
        account: None,
        external: None,
        subject: None,
        dedupe_key: "prop",
        due_at: None,
        action: Action::None,
        classification: level(),
        origin: Origin::Proposed,
    };
    let id = s.upsert_item(&draft, Via::Assistant, NOW).unwrap();
    let svc = Fake::replying("never");
    assert_eq!((view(&s, id).state, view(&s, id).work), (State::Proposed, Some(Work::NotStarted)));
    // A proposed task cannot be started until the officer accepts it.
    assert!(begin(&mut s, id, press(), NOW).is_err());
    act(&mut s, id, "accept", None, NOW).unwrap();
    let v = view(&s, id);
    assert_eq!((v.state, v.work), (State::Open, Some(Work::NotStarted)));
    assert_eq!(svc.calls(), 0);
    assert_eq!(view(&s, id).work, Some(Work::NotStarted));
}

#[test]
fn a_restart_leaves_a_waiting_task_waiting() {
    let (d, mut s) = open("restart");
    let id = task(&mut s, "Draft the made-up agenda", "a");
    drop(s);
    let mut s = open_in(&d);
    assert_eq!(s.fail_interrupted(NOW + 5).unwrap(), 0);
    assert_eq!(view(&s, id).work, Some(Work::NotStarted));
}

#[test]
fn rules_notifications_and_wake_leave_a_waiting_task_waiting() {
    let (_d, mut s) = open("rules");
    let z = FixedZone(8 * 3600);
    let id = task(&mut s, "Draft the made-up agenda", "a");
    // What a launch, a wake, the canvas opening and a due time each run: the rule pass and the notification plan.
    for step in 0..4 {
        let now = NOW + step * 86_400;
        s.task_due_pass(&z, now).unwrap();
        s.notify_plan(&z, now).unwrap();
        s.fail_interrupted(now).unwrap();
    }
    assert_eq!((view(&s, id).state, view(&s, id).work), (State::Open, Some(Work::NotStarted)));
}

#[test]
fn only_one_function_builds_the_token_and_the_button_is_named_in_one_place() {
    // `UserStart` has a private field, so another crate cannot build one. Inside this crate, the one function that
    // does is called from one place, `assistant::begin`, and `StartedBy::Button` (the officer's press) is named in
    // one place, the Start command in lib.rs. A schedule's way in is a `Claim`, which only the store builds
    // (#261, decision 0023). This is a text check: it catches a plain second call, not a determined one (#313).
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let mut files = vec![];
    walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    // Code with every comment and every space, tab and line break removed, so `UserStart :: confirmed (` and a
    // call split over two lines are the same text as the plain one. A helper that wraps the call is one more
    // mention in its file, and is counted.
    let code = |text: &str| -> String {
        text.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<String>().split_whitespace().collect::<String>()
    };
    let (mut mints, mut buttons, mut ctors, mut claims) = (vec![], vec![], vec![], vec![]);
    for f in &files {
        let name = f.file_name().unwrap().to_string_lossy().into_owned();
        let text = code(&std::fs::read_to_string(f).unwrap());
        let n = |pat: &str| text.matches(pat).count();
        for (found, list) in [
            (n("UserStart::confirmed("), &mut mints),
            (n("StartedBy::Button"), &mut buttons),
            (n("UserStart("), &mut ctors),
            (n("Claim{schedule:"), &mut claims),
        ] {
            if found > 0 {
                list.push((name.clone(), found));
            }
        }
    }
    buttons.sort();
    assert_eq!(mints, vec![("assistant.rs".to_string(), 1)], "UserStart::confirmed is called in one place, wrapped or not");
    // The Start command in lib.rs, and the one match arm in items.rs that reads it.
    assert_eq!(buttons, vec![("items.rs".to_string(), 1), ("lib.rs".to_string(), 1)], "StartedBy::Button is named in two places");
    // items.rs holds the type's definition and the one constructor; no other file builds one.
    assert_eq!(ctors, vec![("items.rs".to_string(), 2)]);
    // A Claim is built in one place, where the run's row is inserted.
    assert_eq!(claims, vec![("schedules.rs".to_string(), 1)]);
}

#[test]
fn the_token_scan_sees_a_wrapped_call_and_a_spaced_path() {
    // The two ways round the scan the verifier found (#261): a helper whose name starts with `confirmed`, and
    // a path written with spaces. Both must read as the plain text the scan counts.
    let code = |text: &str| -> String {
        text.lines().map(|l| l.split("//").next().unwrap_or("")).collect::<String>().split_whitespace().collect::<String>()
    };
    let helper = code("fn confirmed_x(b: StartedBy) -> UserStart { UserStart::confirmed(b) }");
    assert_eq!(helper.matches("UserStart::confirmed(").count(), 1);
    assert_eq!(code("let b = StartedBy :: Button;").matches("StartedBy::Button").count(), 1);
    assert_eq!(code("UserStart\n    ::confirmed\n(by)").matches("UserStart::confirmed(").count(), 1);
    assert_eq!(code("// UserStart::confirmed(by)").matches("UserStart::confirmed(").count(), 0, "a comment is not a call");
}

// ---- Done when 2: the five states, a crash shows failed ----

#[test]
fn start_runs_the_draft_through_the_adapter_and_the_task_becomes_ready() {
    let (d, mut s) = open("ready");
    let id = task(&mut s, "Draft a reply to the made-up supplier", "a");
    let svc = Fake::replying("Dear supplier, thank you for your made-up note.");
    let (title, class) = begin(&mut s, id, press(), NOW + 1).unwrap();
    assert_eq!(view(&s, id).work, Some(Work::Working));
    assert_eq!(svc.calls(), 0, "begin only marks it working");
    run(&mut s, &svc, id, &title, &class, NOW + 2);
    assert_eq!(view(&s, id).work, Some(Work::Ready));
    assert_eq!(s.task_output(id).unwrap().as_deref(), Some("Dear supplier, thank you for your made-up note."));
    // One call, with the task's own classification, and the officer's words in it; no tools field.
    let seen = svc.seen.borrow();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0]["classification"], level());
    assert!(seen[0]["messages"][0]["content"].as_str().unwrap().contains("Draft a reply to the made-up supplier"));
    assert!(seen[0].get("tools").is_none());
    // History: created, started (by the officer, in the shell), ready.
    let events = |sql: &str| count(&d, &format!("SELECT count(*) FROM item_events WHERE item = {id} AND {sql}"));
    assert_eq!(events("event = 'work_started' AND via = 'shell'"), 1);
    assert_eq!(events("event = 'work_ready' AND via = 'assistant'"), 1);
    assert_eq!(count(&d, "SELECT count(*) FROM assistant_output"), 1);
}

#[test]
fn a_suggestion_in_the_reply_makes_no_item() {
    let (_d, mut s) = open("nosuggest");
    let id = task(&mut s, "Draft the made-up note", "a");
    let mut svc = Fake::replying("A draft.");
    svc.proposal = Some("Buy made-up milk");
    let (t, c) = begin(&mut s, id, press(), NOW).unwrap();
    run(&mut s, &svc, id, &t, &c, NOW);
    assert_eq!(s.list_items().unwrap().len(), 1);
}

#[test]
fn an_adapter_error_fails_the_task_with_a_plain_reason() {
    let (_d, mut s) = open("fail");
    let id = task(&mut s, "Draft the made-up note", "a");
    let svc = Fake::failing(SendError::AboveCeiling);
    let (t, c) = begin(&mut s, id, press(), NOW).unwrap();
    run(&mut s, &svc, id, &t, &c, NOW + 1);
    assert_eq!(view(&s, id).work, Some(Work::Failed));
    assert_eq!(s.task_output(id).unwrap(), None);
    let r = row(&s, id);
    assert_eq!(r["work"], "failed");
    assert!(r["work_note"].as_str().unwrap().contains("higher than the model is cleared for"));
}

#[test]
fn an_empty_reply_and_a_broken_service_both_end_failed_not_working() {
    let (_d, mut s) = open("broken");
    let a = task(&mut s, "Draft one", "a");
    let b = task(&mut s, "Draft two", "b");
    let empty = Fake::replying("   ");
    let (t, c) = begin(&mut s, a, press(), NOW).unwrap();
    run(&mut s, &empty, a, &t, &c, NOW);
    let mut broken = Fake::replying("x");
    broken.panics = true;
    let (t, c) = begin(&mut s, b, press(), NOW).unwrap();
    run(&mut s, &broken, b, &t, &c, NOW);
    assert_eq!((view(&s, a).work, view(&s, b).work), (Some(Work::Failed), Some(Work::Failed)));
}

#[test]
fn a_working_task_at_launch_is_failed_interrupted_and_never_started_again() {
    let (d, mut s) = open("crash");
    let id = task(&mut s, "Draft the made-up note", "a");
    begin(&mut s, id, press(), NOW).unwrap();
    assert_eq!(view(&s, id).work, Some(Work::Working));
    drop(s); // the app died here
    let mut s = open_in(&d);
    assert_eq!(s.fail_interrupted(NOW + 60).unwrap(), 1);
    assert_eq!(view(&s, id).work, Some(Work::Failed));
    assert_eq!(count(&d, &format!("SELECT count(*) FROM item_events WHERE item = {id} AND event = 'work_interrupted'")), 1);
    assert!(row(&s, id)["work_note"].as_str().unwrap().contains("app closed"));
    // A second launch does not touch it, and a failed task is not started again.
    assert_eq!(s.fail_interrupted(NOW + 120).unwrap(), 0);
    assert!(begin(&mut s, id, press(), NOW + 130).is_err());
    assert_eq!(view(&s, id).work, Some(Work::Failed));
}

#[test]
fn the_waiting_for_approval_state_is_in_the_table_and_the_list() {
    // Nothing in M1 makes it (no send or change outside the app), but a task that reaches it shows it.
    let (_d, mut s) = open("wait");
    let id = task(&mut s, "Draft the made-up note", "a");
    begin(&mut s, id, press(), NOW).unwrap();
    s.finish_work(id, WorkEnd::WaitingApproval, None, None, NOW).unwrap();
    assert_eq!(row(&s, id)["work"], "waiting_approval");
}

#[test]
fn every_move_outside_the_table_is_refused() {
    use Work::*;
    let all = [NotStarted, Working, WaitingApproval, Ready, Failed];
    let allowed = [(NotStarted, Working), (Working, Ready), (Working, Failed), (Working, WaitingApproval), (WaitingApproval, Working), (WaitingApproval, Failed)];
    for from in all {
        for to in all {
            assert_eq!(next_work(from, to), allowed.contains(&(from, to)), "{from:?} to {to:?}");
        }
    }
}

#[test]
fn start_is_refused_on_anything_but_an_open_task_that_has_not_started() {
    let (_d, mut s) = open("refuse");
    let svc = Fake::replying("a draft");
    // Ready and failed are final.
    let ready = task(&mut s, "one", "a");
    let (t, c) = begin(&mut s, ready, press(), NOW).unwrap();
    run(&mut s, &svc, ready, &t, &c, NOW);
    assert!(begin(&mut s, ready, press(), NOW).is_err());
    // A second press on a working task.
    let busy = task(&mut s, "two", "b");
    begin(&mut s, busy, press(), NOW).unwrap();
    assert!(begin(&mut s, busy, press(), NOW).is_err());
    // A closed task, an officer's own to-do, an unknown id.
    let closed = task(&mut s, "three", "c");
    act(&mut s, closed, "dismiss", None, NOW).unwrap();
    assert!(begin(&mut s, closed, press(), NOW).is_err());
    let mine = add_task_for_me(&mut s);
    assert!(begin(&mut s, mine, press(), NOW).is_err());
    assert!(begin(&mut s, 9999, press(), NOW).is_err());
    assert_eq!(svc.calls(), 1);
}

fn add_task_for_me(s: &mut Store) -> i64 {
    companion_shell::today::add_todo(s, "My own made-up to-do", None, "", false, "mine", NOW).unwrap()["added"].as_i64().unwrap()
}

#[test]
fn finishing_needs_a_working_task_and_a_draft_only_when_ready() {
    let (_d, mut s) = open("finish");
    let id = task(&mut s, "Draft", "a");
    assert!(s.finish_work(id, WorkEnd::Ready, Some("early"), None, NOW).is_err(), "not started");
    begin(&mut s, id, press(), NOW).unwrap();
    assert!(s.finish_work(id, WorkEnd::Ready, None, None, NOW).is_err(), "ready needs its draft");
    assert!(s.finish_work(id, WorkEnd::Failed, Some("a draft"), None, NOW).is_err(), "failed has none");
    s.finish_work(id, WorkEnd::Ready, Some("the draft"), None, NOW).unwrap();
    assert!(s.finish_work(id, WorkEnd::Failed, None, None, NOW).is_err(), "ready is final");
}

// ---- Done when 3: the output stays in the app ----

#[test]
fn the_draft_is_removed_with_its_item_at_purge() {
    let (d, mut s) = open("purge");
    let id = task(&mut s, "Draft the made-up note", "a");
    let svc = Fake::replying("secret-looking made-up draft");
    let (t, c) = begin(&mut s, id, press(), NOW).unwrap();
    run(&mut s, &svc, id, &t, &c, NOW);
    act(&mut s, id, "done", None, NOW + 10).unwrap();
    assert_eq!(s.purge_items(NOW + 100 * 86_400, 90).unwrap(), 1);
    assert_eq!(count(&d, "SELECT count(*) FROM assistant_output"), 0);
    assert_eq!(s.task_output(id).unwrap(), None);
}

#[test]
fn the_task_path_reaches_nothing_but_the_chat_service() {
    // The module that runs a task imports the store, the chat service trait and json, and nothing that can send:
    // no network, process, file, notification, executor or approval code.
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/assistant.rs")).unwrap();
    let uses: Vec<&str> = text.lines().filter(|l| l.starts_with("use ")).collect();
    assert_eq!(
        uses,
        vec![
            "use crate::chat::{self, SendError, Service};",
            "use crate::store::{Action, ItemDraft, Origin, Owner, StartedBy, State, Store, UserStart, Via, WorkEnd};",
            "use serde_json::{json, Value};",
        ]
    );
    for banned in ["std::net", "std::process", "std::fs", "ureq", "Command", "notify", "executor", "approval", "listrun", "env::var"] {
        assert!(!text.lines().filter(|l| !l.trim_start().starts_with("//")).any(|l| l.contains(banned)), "{banned}");
    }
    let _ = json!({});
}

#[test]
fn a_run_that_ends_after_the_officer_closed_the_task_does_not_postpone_its_purge() {
    let (_d, mut s) = open("closed");
    let id = task(&mut s, "Draft the made-up note", "a");
    begin(&mut s, id, press(), NOW).unwrap();
    act(&mut s, id, "dismiss", None, NOW + 10).unwrap();
    s.finish_work(id, WorkEnd::Failed, None, Some("interrupted"), NOW + 500).unwrap();
    assert_eq!(view(&s, id).work, Some(Work::Failed), "it does not stay working");
    // Closed at NOW+10: purged once 90 days have passed from then, not from NOW+500.
    assert_eq!(s.purge_items(NOW + 10 + 90 * 86_400 + 1, 90).unwrap(), 1);
}

// ---- the verifier's findings on #306 ----

/// Start, close the task while it runs, and the run ends. `close` is the officer's action.
fn closed_while_running(name: &str, close: &str, end: WorkEnd, note: Option<&str>) -> (PathBuf, Store, i64) {
    let (d, mut s) = open(name);
    let id = task(&mut s, "Draft the made-up note", "a");
    begin(&mut s, id, press(), NOW).unwrap();
    act(&mut s, id, close, None, NOW + 10).unwrap();
    s.finish_work(id, end, if end == WorkEnd::Ready { Some("draft") } else { None }, note, NOW + 20).unwrap();
    (d, s, id)
}

#[test]
fn undo_reopens_a_task_dismissed_while_it_was_running() {
    let (_d, mut s, id) = closed_while_running("undo-dismiss", "dismiss", WorkEnd::Ready, None);
    assert_eq!(view(&s, id).state, State::Dismissed);
    act(&mut s, id, "undo", None, NOW + 30).unwrap();
    assert_eq!(view(&s, id).state, State::Open, "undo must reopen it, not move dismissed to dismissed");
}

#[test]
fn undo_reopens_a_task_done_while_running_after_a_restart() {
    let d = tmp("undo-restart");
    {
        let mut s = open_in(&d);
        let id = task(&mut s, "Draft the made-up note", "a");
        begin(&mut s, id, press(), NOW).unwrap();
        act(&mut s, id, "done", None, NOW + 10).unwrap();
    }
    let mut s = open_in(&d);
    s.fail_interrupted(NOW + 20).unwrap();
    let id = s.list_items().unwrap()[0].id;
    assert_eq!(view(&s, id).state, State::Done);
    act(&mut s, id, "undo", None, NOW + 30).unwrap();
    assert_eq!(view(&s, id).state, State::Open);
}

#[test]
fn a_closed_task_shows_why_it_was_closed_not_how_its_run_ended() {
    let (_d, s, id) = closed_while_running("why", "dismiss", WorkEnd::Failed, Some("unreachable"));
    let why = row(&s, id)["closed_why"].as_str().map(String::from);
    assert_eq!(why.as_deref(), Some("You dismissed this"));
}

#[test]
fn a_ready_ending_keeps_the_closing_reason_of_a_task_done_while_running() {
    let (_d, s, id) = closed_while_running("why-ready", "done", WorkEnd::Ready, None);
    let control = {
        let (_d2, mut c) = open("why-control");
        let cid = task(&mut c, "Draft the made-up note", "a");
        act(&mut c, cid, "done", None, NOW + 10).unwrap();
        row(&c, cid)["closed_why"].clone()
    };
    assert_eq!(row(&s, id)["closed_why"], control);
}

#[test]
fn the_ending_write_is_tried_twice() {
    use companion_shell::assistant::retry_once;
    let mut calls = 0;
    let r: std::result::Result<u8, &str> = retry_once(std::time::Duration::ZERO, || {
        calls += 1;
        if calls == 1 { Err("busy") } else { Ok(7) }
    });
    assert_eq!((r, calls), (Ok(7), 2));
    let mut calls = 0;
    let r: std::result::Result<u8, &str> = retry_once(std::time::Duration::ZERO, || {
        calls += 1;
        Err("busy")
    });
    assert_eq!((r, calls), (Err("busy"), 2), "tried twice and no more");
}

#[test]
fn a_clock_before_1970_gives_no_task_key() {
    use companion_shell::assistant::typed_key;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    let before = UNIX_EPOCH.duration_since(SystemTime::now());
    assert!(typed_key(before).is_err(), "a pre-1970 clock must not give a key");
    assert_ne!(typed_key(Ok(Duration::from_nanos(1))), typed_key(Ok(Duration::from_nanos(2))));
}
