//! Mail follow-ups on the shell's side (#174, decision 0017 sections 2, 5 and 6, TD 2E and 2I). Prototype
//! build only, no `no-keychain`. Made-up connections, tokens, addresses and mail; the "provider" is a recording
//! fake and the background process is a script that does what each test says, so no request leaves the machine
//! and no model is called. The end-to-end run with the real process is in `gmail_service.rs`.
#![cfg(all(feature = "prototype", not(feature = "no-keychain")))]

use companion_shell::background::Gate;
use companion_shell::connectors::gmail::{self, Host, MailError, Outcome};
use companion_shell::connectors::relay::{HashKey, Incoming, Outgoing, Relay, TokenError, TokenSource, Transport, TransportError};
use companion_shell::connectors::GMAIL_SCOPE;
use companion_shell::rules::FixedZone;
use companion_shell::service::{StdioService, NODE_PATH};
use companion_shell::store::{Fixed, ItemEvent, Label, State, Store, Via};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const OTHER: &str = "cfedcba9876543210fedcba987654321f";
const ACCESS: &str = "MARKER-ACCESS-7f3a";
const REFRESH: &str = "MARKER-REFRESH-2c9d";
const NOW: i64 = 1_800_000_000;
const CONNECTED: i64 = NOW - 2 * 86_400;
const D1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const D2: &str = "2222222222222222222222222222222222222222222222222222222222222222";

/// One connection id per test, so tests that run side by side do not share the one-sync-at-a-time lock.
fn cid(name: &str) -> String {
    let fnv = |seed: u64| name.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("c{:016x}{:016x}", fnv(0xcbf2_9ce4_8422_2325), fnv(0x8422_2325_cbf2_9ce4))
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-gmail-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open_at(dir: &Path) -> Store {
    Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap()
}

fn mail_scopes() -> String {
    format!("openid email {GMAIL_SCOPE}")
}

/// A store with one personal account connected with mail, and one more with sign-in only.
fn seeded(dir: &Path, conn: &str) -> Store {
    let mut s = open_at(dir);
    s.add_connection(conn, "google", "ana@example.com", Label::Personal, &mail_scopes(), CONNECTED).unwrap();
    s.add_connection(OTHER, "google", "ben@example.com", Label::Personal, "openid email", CONNECTED).unwrap();
    s
}

// ---------------------------------------------------------------- fakes

#[derive(Clone, Default)]
struct Recorder {
    seen: Arc<Mutex<Vec<(String, String, String, Vec<(String, String)>)>>>,
}
impl Transport for Recorder {
    fn send(&self, out: &Outgoing) -> Result<Incoming, TransportError> {
        let headers: Vec<(String, String)> = out.headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
        self.seen.lock().unwrap().push((out.method.as_str().into(), out.host.into(), out.path.clone(), headers));
        Ok(Incoming { status: 200, body: br#"{"threads":[],"resultSizeEstimate":0}"#.to_vec() })
    }
}
impl Recorder {
    fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
}

struct Fixedtoken;
impl TokenSource for Fixedtoken {
    fn access_token(&self, _: &str) -> Result<String, TokenError> {
        Ok(ACCESS.to_string())
    }
    fn forget(&self, _: &str) {}
}

struct World {
    conn: String,
    dir: PathBuf,
    rec: Recorder,
    relay: Relay,
    gate: Gate,
    service: StdioService,
    log: PathBuf,
}

/// A world whose background process is the script in `tests/fixtures/mail-service.mjs`, told to follow `runs`.
fn world(name: &str, runs: Value, cap: u32) -> World {
    let dir = tmp(name);
    let conn = cid(name);
    drop(seeded(&dir, &conn));
    let log = dir.join("process.log");
    std::fs::write(&log, "").unwrap();
    let cfg = json!({ "log": log, "runs": runs });
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/mail-service.mjs")).unwrap();
    let script = dir.join("mail-service.mjs");
    std::fs::write(&script, src.replacen("/*CFG*/ {}", &cfg.to_string(), 1)).unwrap();
    let rec = Recorder::default();
    let d = dir.clone();
    let allowed = Box::new(move |id: &str| open_at(&d).may_sync(id));
    let relay = Relay::new(Box::new(rec.clone()), Box::new(Fixedtoken), allowed).with_hash_key(HashKey::from_bytes([7u8; 32]));
    let d = dir.clone();
    let gate = Gate::new(move || Ok(open_at(&d)), cap);
    let service = StdioService::with_limits(Path::new(NODE_PATH), &script, Duration::from_secs(60), Duration::from_secs(10)).unwrap();
    World { conn, dir, rec, relay, gate, service, log }
}

impl World {
    fn open(&self) -> Result<Store, MailError> {
        Ok(open_at(&self.dir))
    }
    fn sync(&self, manual: bool) -> Result<Outcome, MailError> {
        self.sync_at(manual, NOW)
    }
    fn sync_at(&self, manual: bool, now: i64) -> Result<Outcome, MailError> {
        let open = || self.open();
        let clock = move || now;
        let host = Host { relay: &self.relay, gate: &self.gate, now: &clock };
        gmail::sync(&open, &self.service, &host, &self.conn, manual, &FixedZone(8 * 3600))
    }
    fn confirm(&self) -> Result<Outcome, MailError> {
        let open = || self.open();
        let clock = || NOW;
        let host = Host { relay: &self.relay, gate: &self.gate, now: &clock };
        gmail::confirm(&open, &self.service, &host, &self.conn, &FixedZone(8 * 3600))
    }
    /// Every line the script wrote to its log, as JSON.
    fn lines(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.log).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
    /// The `gmail_sync` requests the script received.
    fn requests(&self) -> Vec<Value> {
        self.lines().into_iter().filter_map(|l| l.get("in").filter(|v| v.get("method").is_some()).cloned()).collect()
    }
    fn used(&self) -> u64 {
        open_at(&self.dir).background_view_json(NOW, 100).unwrap()["used"].as_u64().unwrap()
    }
}

fn empty_result() -> Value {
    json!({ "preview": null, "proposals": [], "notes": [], "cursor": null, "stopped": null, "resumes_at": null,
            "counts": { "threads": 0, "dropped": { "address": 0, "marking": 0, "bulk": 0, "window": 0 }, "model_calls": 0, "rejected": 0 } })
}

fn proposal(thread: &str, message: &str) -> Value {
    json!({ "thread": thread, "message": message, "what": "Send Ana the budget", "owed_by": "me", "due": "2027-01-15",
            "quote": "Can you send the budget by Friday?", "from_name": "Ana", "from_hash": D1, "internal_ms": 1_799_990_000_000i64 })
}

fn result_with(proposals: Vec<Value>, notes: Vec<Value>, cursor: i64) -> Value {
    let mut r = empty_result();
    r["proposals"] = json!(proposals);
    r["notes"] = json!(notes);
    r["cursor"] = json!(cursor);
    r
}

fn items(dir: &Path) -> Vec<companion_shell::store::ItemView> {
    open_at(dir).list_items().unwrap()
}

// ---------------------------------------------------------------- what is stored

#[test]
fn a_follow_up_becomes_a_proposed_item_with_no_action_and_a_repeat_changes_nothing() {
    let w = world("store", json!([{ "result": result_with(vec![proposal("t1", "m1")], vec![], 1_799_990_000) }]), 40);
    let first = w.sync(true).unwrap();
    assert!(matches!(first, Outcome::Done { created: 1, noted: 0, .. }), "{first:?}");
    let all = items(&w.dir);
    assert_eq!(all.len(), 1);
    let i = &all[0];
    assert_eq!(i.kind.as_str(), "follow_up");
    assert_eq!(i.state, State::Proposed, "mail only proposes");
    assert_eq!(i.action, companion_shell::store::Action::None, "code chooses the action, mail never does");
    assert_eq!(i.title, "Send Ana the budget");
    assert_eq!(i.account.as_deref(), Some(w.conn.as_str()));
    assert_eq!(i.classification, "personal");
    assert_eq!(i.why, "You owe Ana: \u{201c}Can you send the budget by Friday?\u{201d}");
    // 17:00 on 15 Jan 2027 at UTC+8 is 09:00 UTC; 1_800_000_000 is 08:00 UTC that day.
    assert_eq!(i.due_at, Some(1_800_003_600));
    // The same result again: one item, not two.
    let again = w.sync_at(true, NOW + 10).unwrap();
    assert!(matches!(again, Outcome::Done { created: 0, .. }), "{again:?}");
    assert_eq!(items(&w.dir).len(), 1);
    // The key holds the account, so two mailboxes cannot collide on a thread id.
    let key: String = rusqlite_key(&w.dir);
    assert_eq!(key, format!("followup:gmail:{}:t1:m1", w.conn));
}

fn rusqlite_key(dir: &Path) -> String {
    let c = rusqlite::Connection::open(dir.join("store.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "03".repeat(32))).unwrap();
    c.query_row("SELECT dedupe_key FROM items", [], |r| r.get(0)).unwrap()
}

#[test]
fn a_result_that_does_not_fit_creates_nothing() {
    let long = "x".repeat(121);
    let quote = "y".repeat(201);
    let mut extra = proposal("t1", "m1");
    extra["action"] = json!("open_link");
    let mut missing = proposal("t2", "m2");
    missing.as_object_mut().unwrap().remove("quote");
    let bad = |f: &dyn Fn(&mut Value)| {
        let mut p = proposal("t3", "m3");
        f(&mut p);
        p
    };
    let hostile = vec![
        extra,
        missing,
        bad(&|p| p["what"] = json!(long)),
        bad(&|p| p["what"] = json!("   ")),
        bad(&|p| p["quote"] = json!(quote)),
        bad(&|p| p["owed_by"] = json!("none")),
        bad(&|p| p["owed_by"] = json!("both")),
        bad(&|p| p["due"] = json!("2027-02-30")),
        bad(&|p| p["due"] = json!(20270115)),
        bad(&|p| p["thread"] = json!("a/b")),
        bad(&|p| p["message"] = json!("")),
        bad(&|p| p["from_hash"] = json!("not-a-hash")),
        bad(&|p| p["internal_ms"] = json!(0)),
        json!("a string"),
        json!(["propose"]),
    ];
    let n = hostile.len() as u64;
    let w = world("hostile", json!([{ "result": result_with(hostile, vec![], 1_799_990_000) }]), 40);
    match w.sync(true).unwrap() {
        Outcome::Done { created, rejected, .. } => {
            assert_eq!(created, 0);
            assert_eq!(rejected, n, "every one is counted");
        }
        other => panic!("{other:?}"),
    }
    assert!(items(&w.dir).is_empty());
}

#[test]
fn a_good_proposal_among_hostile_ones_is_kept_alone_and_control_characters_are_removed() {
    let mut good = proposal("t9", "m9");
    good["what"] = json!("Send\u{7} Ana\u{1b}[31m the budget");
    good["from_name"] = json!("An\u{0}a");
    good["due"] = json!(null);
    let mut extra = proposal("t8", "m8");
    extra["to"] = json!("someone@example.com");
    let w = world("mixed", json!([{ "result": result_with(vec![extra, good], vec![], 1_799_990_000) }]), 40);
    let out = w.sync(true).unwrap();
    assert!(matches!(out, Outcome::Done { created: 1, rejected: 1, .. }), "{out:?}");
    let i = &items(&w.dir)[0];
    assert!(!i.title.chars().any(char::is_control) && !i.why.chars().any(char::is_control));
    assert_eq!(i.due_at, None);
    assert!(i.why.starts_with("You owe Ana:"));
}

#[test]
fn what_you_are_owed_reads_the_other_way() {
    let mut p = proposal("t1", "m1");
    p["owed_by"] = json!("them");
    p["quote"] = json!("I will send the slides on Monday.");
    let w = world("owed", json!([{ "result": result_with(vec![p], vec![], 1_799_990_000) }]), 40);
    w.sync(true).unwrap();
    assert_eq!(items(&w.dir)[0].why, "Ana owes you: \u{201c}I will send the slides on Monday.\u{201d}");
}

// ---------------------------------------------------------------- a later reply

fn note(item: i64, who: &str, message: &str, ms: i64) -> Value {
    json!({ "item": item, "who": who, "message": message, "internal_ms": ms })
}

#[test]
fn a_reply_in_the_thread_adds_a_note_and_closes_nothing() {
    let w = world(
        "reply",
        json!([
            { "result": result_with(vec![proposal("t1", "m1")], vec![], 1_799_990_000) },
            { "result": result_with(vec![], vec![note(1, "you", "m2", 1_799_995_000_000), note(1, "them", "m3", 1_799_996_000_000)], 1_799_996_000) },
            { "result": result_with(vec![], vec![note(1, "them", "m3", 1_799_996_000_000)], 1_799_996_000) },
        ]),
        40,
    );
    w.sync(true).unwrap();
    let id = items(&w.dir)[0].id;
    // The user accepts it; a reply does not close it.
    open_at(&w.dir).apply(id, ItemEvent::Accept, Via::Shell, None, NOW).unwrap();
    let out = w.sync_at(true, NOW + 400).unwrap();
    assert!(matches!(out, Outcome::Done { created: 0, noted: 2, .. }), "{out:?}");
    assert_eq!(items(&w.dir)[0].state, State::Open, "a reply never closes the item");
    let notes = open_at(&w.dir).latest_notes().unwrap();
    assert_eq!(notes[&id], "They replied.", "the newest note shows");
    // The same message again adds nothing.
    let again = w.sync_at(true, NOW + 800).unwrap();
    assert!(matches!(again, Outcome::Done { noted: 0, .. }), "{again:?}");
    // The list shows the note beside the item.
    let rows = companion_shell::today::list(&open_at(&w.dir), NOW).unwrap();
    assert_eq!(rows[0]["note"], json!("They replied."));
    assert_eq!(rows[0]["state"], json!("open"));
}

#[test]
fn a_reply_on_a_closed_or_unknown_item_adds_no_note() {
    let w = world(
        "reply-closed",
        json!([
            { "result": result_with(vec![proposal("t1", "m1")], vec![], 1_799_990_000) },
            { "result": result_with(vec![], vec![note(1, "them", "m2", 1_799_995_000_000), note(99, "them", "m3", 1_799_995_000_000)], 1_799_996_000) },
        ]),
        40,
    );
    w.sync(true).unwrap();
    let id = items(&w.dir)[0].id;
    open_at(&w.dir).apply(id, ItemEvent::Dismiss, Via::Shell, None, NOW).unwrap();
    let out = w.sync_at(true, NOW + 400).unwrap();
    assert!(matches!(out, Outcome::Done { noted: 0, .. }), "{out:?}");
    assert!(open_at(&w.dir).latest_notes().unwrap().is_empty());
    // Nor does a dismissed thread come back as a new follow-up: it is known, so the process is told so.
    let req = w.requests();
    assert!(req[1]["params"]["threads"]["t1"]["item"].is_i64());
}

#[test]
fn disconnecting_deletes_the_mail_state_the_threads_and_the_notes() {
    let w = world("disconnect", json!([{ "result": result_with(vec![proposal("t1", "m1")], vec![note(1, "them", "m2", 1_799_995_000_000)], 1_799_996_000) }]), 40);
    w.sync(true).unwrap();
    w.confirm_flag();
    let mut s = open_at(&w.dir);
    s.remove_connection(&w.conn, true, NOW).unwrap();
    assert!(s.gmail_threads(&w.conn).unwrap().is_empty());
    assert_eq!(s.gmail_state(&w.conn).unwrap().cursor, None);
    assert!(!s.gmail_state(&w.conn).unwrap().confirmed, "a reconnect previews again");
    assert!(s.latest_notes().unwrap().is_empty());
    assert!(s.list_items().unwrap().is_empty());
}

impl World {
    fn confirm_flag(&self) {
        open_at(&self.dir).gmail_confirm(&self.conn).unwrap();
    }
}

// ---------------------------------------------------------------- the first batch is read before it is sent

fn preview_result() -> Value {
    let mut r = empty_result();
    r["preview"] = json!({ "candidates": [{ "digest": D1, "text": "Subject: Budget\nFrom: Ana (them)\nCan you send the budget by Friday?" }, { "digest": D2, "text": "second" }],
                           "kept": 2, "dropped": { "address": 1, "marking": 2, "bulk": 3, "window": 0 } });
    r
}

#[test]
fn the_first_check_only_previews_and_a_confirm_sends_just_the_digests_that_were_shown() {
    let w = world("preview", json!([{ "result": preview_result() }, { "result": result_with(vec![proposal("t1", "m1")], vec![], 1_799_990_000) }]), 40);
    match w.sync(true).unwrap() {
        Outcome::Preview { texts, kept, dropped } => {
            assert_eq!(texts.len(), 2);
            assert!(texts[0].contains("Can you send the budget by Friday?"));
            assert_eq!(kept, 2);
            assert_eq!(dropped, json!({ "address": 1, "marking": 2, "bulk": 3, "window": 0 }));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(w.used(), 0, "a preview makes no model call");
    assert!(items(&w.dir).is_empty());
    assert!(!open_at(&w.dir).gmail_state(&w.conn).unwrap().confirmed);
    let first = &w.requests()[0]["params"];
    assert_eq!(first["confirmed"], json!(false));
    assert_eq!(first["only_digests"], json!(null));

    let done = w.confirm().unwrap();
    assert!(matches!(done, Outcome::Done { created: 1, .. }), "{done:?}");
    let second = &w.requests()[1]["params"];
    assert_eq!(second["confirmed"], json!(true));
    assert_eq!(second["only_digests"], json!([D1, D2]), "only the text that was shown");
    assert!(open_at(&w.dir).gmail_state(&w.conn).unwrap().confirmed);
    // The preview is used up: confirming again has nothing to confirm.
    assert_eq!(w.confirm().unwrap_err(), MailError::NoPreview);
}

#[test]
fn a_cancelled_preview_cannot_be_confirmed_and_nothing_was_kept() {
    let w = world("cancel", json!([{ "result": preview_result() }]), 40);
    assert!(matches!(w.sync(true).unwrap(), Outcome::Preview { .. }));
    gmail::drop_preview(&w.conn);
    assert_eq!(w.confirm().unwrap_err(), MailError::NoPreview);
    assert!(!open_at(&w.dir).gmail_state(&w.conn).unwrap().confirmed);
    assert_eq!(w.used(), 0);
}

// ---------------------------------------------------------------- when nothing may run

#[test]
fn a_sync_that_may_not_run_never_starts_the_process() {
    let w = world("off", json!([{ "result": empty_result() }]), 40);
    // Paused: the one switch.
    open_at(&w.dir).set_paused(true, NOW).unwrap();
    assert_eq!(w.sync(true).unwrap_err(), MailError::Off);
    open_at(&w.dir).set_paused(false, NOW).unwrap();
    assert_eq!(w.service.pid(), None);
    // No such connection.
    let open = || w.open();
    let clock = || NOW;
    let host = Host { relay: &w.relay, gate: &w.gate, now: &clock };
    assert_eq!(gmail::sync(&open, &w.service, &host, "cffffffffffffffffffffffffffffffff", true, &FixedZone(0)).unwrap_err(), MailError::Off);
    // Signed in without mail.
    assert_eq!(gmail::sync(&open, &w.service, &host, OTHER, true, &FixedZone(0)).unwrap_err(), MailError::NoMailAccess);
    assert_eq!(w.service.pid(), None, "no process was started for any of them");
    assert_eq!(w.rec.count(), 0);
}

#[test]
fn a_work_account_stays_off_even_with_mail_access() {
    let dir = tmp("work");
    let conn = cid("work");
    let mut s = open_at(&dir);
    s.add_connection(&conn, "google", "pat@example.com", Label::Work, &mail_scopes(), CONNECTED).unwrap();
    drop(s);
    let w = world("work-world", json!([{ "result": empty_result() }]), 40);
    // The world has its own store; use a store holding the work account.
    let open = || Ok(open_at(&dir));
    let clock = || NOW;
    let host = Host { relay: &w.relay, gate: &w.gate, now: &clock };
    assert_eq!(gmail::sync(&open, &w.service, &host, &conn, true, &FixedZone(0)).unwrap_err(), MailError::Off);
    assert_eq!(w.service.pid(), None);
}

#[test]
fn an_event_sync_is_skipped_within_five_minutes_and_a_manual_one_always_runs() {
    let w = world("gap", json!([{ "result": empty_result() }]), 40);
    assert!(matches!(w.sync_at(false, NOW).unwrap(), Outcome::Done { .. }));
    assert_eq!(w.sync_at(false, NOW + 299).unwrap(), Outcome::Skipped);
    assert_eq!(w.requests().len(), 1, "skipped means the process was not asked");
    assert!(matches!(w.sync_at(true, NOW + 299).unwrap(), Outcome::Done { .. }));
    assert!(matches!(w.sync_at(false, NOW + 299 + 300).unwrap(), Outcome::Done { .. }));
    assert_eq!(w.requests().len(), 3);
}

#[test]
fn the_window_and_the_cursor_come_from_the_connect_day_and_the_last_run() {
    let w = world("cursor", json!([{ "result": result_with(vec![], vec![], 1_799_990_000) }, { "result": empty_result() }]), 40);
    w.sync(true).unwrap();
    let first = &w.requests()[0]["params"];
    // The start of the connect day, local time (UTC+8 here).
    let day = (CONNECTED + 8 * 3600).div_euclid(86_400) * 86_400 - 8 * 3600;
    assert_eq!(first["since"], json!(day));
    assert_eq!(first["after"], json!(day));
    w.sync_at(true, NOW + 10).unwrap();
    let second = &w.requests()[1]["params"];
    assert_eq!(second["since"], json!(day), "the window never moves");
    assert_eq!(second["after"], json!(1_799_990_000), "the listing starts at the cursor");
    // The connection's own address never reaches the process: a hash of it does.
    let text = serde_json::to_string(&w.requests()).unwrap();
    assert!(!text.contains("ana@example.com"));
    assert_eq!(first["self_hash"].as_str().map(str::len), Some(64));
}

// ---------------------------------------------------------------- the gate

fn model_run(hold_ms: u64) -> Value {
    json!({ "steps": [{ "model": true, "hold_ms": hold_ms }], "result": empty_result() })
}

#[test]
fn every_model_call_passes_the_gate_and_the_cap_stops_the_next() {
    // One call allowed today, two asked for.
    let w = world("cap", json!([{ "steps": [{ "model": true }, { "model": true }], "result": empty_result() }]), 1);
    open_at(&w.dir).gmail_confirm(&w.conn).unwrap(); // the preview was confirmed: only then may a call start
    w.sync(true).unwrap();
    let lines = w.lines();
    let ends: Vec<_> = lines.iter().filter(|l| l.get("end").is_some()).collect();
    let refused: Vec<_> = lines.iter().filter_map(|l| l.get("refused")).collect();
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0]["end"]["kept"], json!(true));
    assert_eq!(refused.len(), 1);
    assert_eq!(refused[0]["refused"], json!("capped"));
    assert!(refused[0]["resumes_at"].is_i64());
    assert_eq!(w.used(), 1, "counted once, the refusal not at all");
}

#[test]
fn a_cap_of_zero_lets_no_call_start() {
    let w = world("zero", json!([model_run(0)]), 0);
    open_at(&w.dir).gmail_confirm(&w.conn).unwrap(); // the preview was confirmed: only then may a call start
    w.sync(true).unwrap();
    assert!(w.lines().iter().any(|l| l["refused"]["refused"] == json!("capped")));
    assert!(!w.lines().iter().any(|l| l.get("end").is_some()), "the process was never told to go");
    assert_eq!(w.used(), 0);
}

#[test]
fn a_switch_thrown_during_a_call_stops_it_and_the_reply_is_thrown_away() {
    let w = world("throw", json!([model_run(5_000)]), 40);
    open_at(&w.dir).gmail_confirm(&w.conn).unwrap(); // the preview was confirmed: only then may a call start
    let dir = w.dir.clone();
    let thrower = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        open_at(&dir).set_paused(true, NOW).unwrap();
    });
    let t0 = std::time::Instant::now();
    w.sync(true).unwrap();
    thrower.join().unwrap();
    assert!(t0.elapsed() < Duration::from_secs(4), "the process was told to stop, not waited for");
    let lines = w.lines();
    assert!(lines.iter().any(|l| l["in"]["stop"] == json!(true)), "the process was sent a stop");
    let end = lines.iter().find_map(|l| l.get("end")).expect("the process said it had ended");
    assert_eq!(end["refused"], json!("stopped"), "its reply may not be used");
    assert_eq!(w.used(), 1, "the call that was thrown away still counts");
}

#[test]
fn a_stopped_extraction_says_so_and_a_store_that_cannot_be_read_refuses() {
    let mut r = empty_result();
    r["stopped"] = json!("capped");
    r["resumes_at"] = json!(NOW + 3600);
    let w = world("waiting", json!([{ "result": r }]), 40);
    match w.sync(true).unwrap() {
        Outcome::Done { waiting: Some(wait), .. } => {
            assert_eq!(wait.why, "capped");
            assert_eq!(wait.resumes_at, Some(NOW + 3600));
        }
        other => panic!("{other:?}"),
    }
    // A gate over a store that will not open refuses every call.
    let gate = Gate::new(|| Err(()), 40);
    assert!(gate.model_call(NOW, |_| ()).is_err());
}

// ---------------------------------------------------------------- the relay is the only way out

#[test]
fn the_process_can_only_do_what_the_relay_allows_and_never_sees_a_token() {
    let conn = cid("relay");
    let lines = vec![
        json!({"connection": conn, "method": "GET", "host": "gmail.googleapis.com", "path": "gmail/v1/users/me/threads", "query": [["q", "after:1"]]}),
        json!({"connection": conn, "method": "POST", "host": "gmail.googleapis.com", "path": "gmail/v1/users/me/messages/send", "body": {"raw": "x"}}),
        json!({"connection": conn, "method": "GET", "host": "oauth2.googleapis.com", "path": "token"}),
        json!({"connection": conn, "method": "GET", "host": "gmail.googleapis.com", "path": "gmail/v1/users/me/messages/m1", "query": [["format", "raw"]]}),
        json!({"connection": conn, "method": "DELETE", "host": "tasks.googleapis.com", "path": "tasks/v1/lists/L/tasks/T"}),
        json!({"connection": conn, "method": "GET", "host": "gmail.googleapis.com", "path": "gmail/v1/users/me/threads", "headers": {"authorization": "x"}}),
        json!({"hash": ["ana@example.com", "not an address", "\u{4f8b}@\u{4f8b}.jp"]}),
        // Another account's mail: not this sync's connection.
        json!({"connection": OTHER, "method": "GET", "host": "gmail.googleapis.com", "path": "gmail/v1/users/me/threads"}),
    ];
    let steps: Vec<Value> = lines.iter().map(|l| json!({ "line": l })).collect();
    let w = world("relay", json!([{ "steps": steps, "result": empty_result() }]), 40);
    w.sync(true).unwrap();
    // One request left the shell: the first, a GET, with the access token in its header and nowhere else.
    let seen = w.rec.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "the refused requests sent nothing: {seen:?}");
    assert_eq!(seen[0].0, "GET");
    assert!(seen[0].3.iter().any(|(k, v)| k == "authorization" && v.contains(ACCESS)));
    // What the process was told back.
    let replies: Vec<Value> = w.lines().into_iter().filter_map(|l| l.get("reply").cloned()).collect();
    assert_eq!(replies.len(), lines.len());
    assert_eq!(replies[0]["reply"]["ok"], json!(true));
    for r in replies[1..6].iter().chain(replies.get(7)) {
        assert_eq!(r["reply"]["ok"], json!(false), "{r}");
    }
    // Hashes only, a null for the entry that is not an address, and a hash for a non-ASCII one.
    let h = &replies[6]["reply"];
    assert!(h["hashes"][0].is_string() && h["hashes"][1].is_null() && h["hashes"][2].is_string(), "{h}");
    // Nothing the process received holds a token, a refresh marker or an address.
    let log = std::fs::read_to_string(&w.log).unwrap();
    for marker in [ACCESS, REFRESH, "ana@example.com"] {
        assert!(!log.contains(marker), "{marker} reached the process");
    }
}

// ---------------------------------------------------------------- one gate (#312 item 4)

/// Every background model call is counted by `Store::spend_sync_call`, and only `background::Gate` calls it.
/// The mail sync's `Host::model_call` is the one place that reaches the gate.
#[test]
fn the_gate_is_the_only_caller_of_the_spend_and_the_mail_host_the_only_caller_of_the_gate() {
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
    let mut files = Vec::new();
    walk(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let mentions = |needle: &str| -> Vec<String> {
        files
            .iter()
            .filter(|f| std::fs::read_to_string(f).unwrap().contains(needle))
            .map(|f| f.file_name().unwrap().to_string_lossy().into_owned())
            .collect()
    };
    let mut spend = mentions("spend_sync_call(");
    spend.sort();
    assert_eq!(spend, ["background.rs", "limits.rs"]);
    // `.model_call(` is the gate's method; chat is not background work and does not use it. The count per file is
    // pinned, not just the list of files, so a second call site in a file that already has one fails here (#318).
    let count = |needle: &str| -> Vec<(String, usize)> {
        let mut v: Vec<(String, usize)> = files
            .iter()
            .map(|f| (f.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(f).unwrap().matches(needle).count()))
            .filter(|(_, n)| *n > 0)
            .collect();
        v.sort();
        v
    };
    let pairs = |v: &[(&str, usize)]| -> Vec<(String, usize)> { v.iter().map(|(f, n)| (f.to_string(), *n)).collect() };
    assert_eq!(
        count(".model_call("),
        pairs(&[("gmail.rs", 2), ("idea_ask.rs", 1), ("meeting_notes.rs", 1), ("scheduled.rs", 1), ("service.rs", 1)]),
        "the gate is reached from the mail, ideas and notes hosts, the scheduled run path (#261, decision 0023) and the session that asks them"
    );
    // The one place each host reaches the gate is `self.gate.model_call(`, so a host cannot reach it through another path.
    assert_eq!(count("self.gate.model_call("), pairs(&[("gmail.rs", 1), ("idea_ask.rs", 1), ("meeting_notes.rs", 1)]));
    // Only these files hold a `SyncHost`, the thing a process's model slot goes through.
    assert_eq!(count("impl SyncHost for"), pairs(&[("gmail.rs", 3), ("idea_ask.rs", 1), ("meeting_notes.rs", 1)]));
}

// ---------------------------------------------------------------- round 2 of the #174 verification

#[test]
fn a_connection_that_follows_more_threads_than_the_process_takes_prunes_the_oldest_and_still_syncs() {
    use companion_shell::store::{FollowUp, KNOWN_THREADS};
    let dir = tmp("prune");
    let conn = cid("prune");
    let mut s = seeded(&dir, &conn);
    let n = KNOWN_THREADS as usize + 3;
    let ups: Vec<FollowUp> = (0..n)
        .map(|i| FollowUp {
            thread: format!("t{i}"),
            message: format!("m{i}"),
            title: format!("Follow up {i}"),
            why: "You owe Ana".into(),
            due_at: None,
            external: "{}".into(),
            internal_ms: 1_000 + i as i64,
        })
        .collect();
    s.apply_gmail(&conn, &ups, &[], Some(1), NOW).unwrap();
    let kept = s.gmail_threads(&conn).unwrap();
    assert_eq!(kept.len(), KNOWN_THREADS as usize, "the service refuses more than this in one request");
    assert!(!kept.iter().any(|(t, _, _)| t == "t0" || t == "t1" || t == "t2"), "the oldest went first");
    assert!(kept.iter().any(|(t, _, _)| *t == format!("t{}", n - 1)), "the newest stayed");
    // The items themselves are untouched: only the memory of the thread went.
    assert_eq!(s.list_items().unwrap().len(), n);
}

#[test]
fn a_confirm_that_meets_a_refresh_in_flight_fails_and_the_preview_is_still_there() {
    let w = world("busy", json!([{ "result": preview_result() }, model_run(1_500), { "result": result_with(vec![proposal("t1", "m1")], vec![], 1_799_990_000) }]), 40);
    assert!(matches!(w.sync(true).unwrap(), Outcome::Preview { .. }));
    open_at(&w.dir).gmail_confirm(&w.conn).unwrap(); // so the slow refresh really makes its call and holds the slot
    std::thread::scope(|sc| {
        let slow = sc.spawn(|| w.sync_at(true, NOW + 1));
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(w.confirm().unwrap_err(), MailError::Busy);
        slow.join().unwrap().ok();
    });
    // The preview was not burned: the same confirm now goes through.
    let done = w.confirm().unwrap();
    assert!(matches!(done, Outcome::Done { created: 1, .. }), "{done:?}");
}

#[test]
fn no_model_call_starts_before_the_preview_is_confirmed_even_if_the_process_asks() {
    let w = world("unconfirmed", json!([model_run(0)]), 40);
    w.sync(true).unwrap();
    assert_eq!(w.used(), 0, "the shell refused the call itself");
    assert!(!w.lines().iter().any(|l| l.get("end").is_some()), "the process was never told to go");
}
