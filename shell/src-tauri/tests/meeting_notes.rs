//! Meeting notes on the shell's side (#262, decision 0023, decision 0017). Prototype build only, no
//! `no-keychain`. Made-up notes, addresses and a made-up source; the background process is a script that does
//! what each test says, so no request leaves the machine and no model is called. The real process runs in
//! `meeting_notes_service.rs`, and the extraction itself in `service/test/notes.test.js`.
#![cfg(all(feature = "prototype", not(feature = "no-keychain")))]

use companion_shell::background::Gate;
use companion_shell::connectors::meeting_notes::{self, MadeUpNotes, NoteHead, NotesError, NotesHost, NotesSource, Outcome, SourceNote};
use companion_shell::rules::FixedZone;
use companion_shell::service::{StdioService, SyncHost, NODE_PATH};
use companion_shell::store::{Action, Fixed, ItemDraft, ItemEvent, Kind, Label, Origin, Owner, State, Store, Via};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const NOW: i64 = 1_800_000_000;
/// 10:00 on 3 Dec 2026 in UTC+8.
const NOTE_AT_MS: i64 = 1_796_263_200_000;
/// 17:00 on 18 Dec 2026 in UTC+8.
const DUE: i64 = 1_797_584_400;
const BODY_MARK: &str = "MARKER-BODY-4c1e";
const EMAIL_MARK: &str = "marker-attendee@example.com";
const D1: &str = "1111111111111111111111111111111111111111111111111111111111111111";

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-notes-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open_at(dir: &Path) -> Store {
    Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap()
}

fn side(dir: &Path) -> Connection {
    let c = Connection::open(dir.join("store.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "03".repeat(32))).unwrap();
    c
}

fn events(s: &Store) -> Vec<String> {
    s.export_audit().unwrap().lines().skip(1).map(|l| serde_json::from_str::<Value>(l).unwrap()["event"].as_str().unwrap().to_string()).collect()
}

/// Every text and blob in every table of the store, one string: what a person reading the file could find.
fn everything(dir: &Path) -> String {
    let c = side(dir);
    let tables: Vec<String> = c.prepare("SELECT name FROM sqlite_master WHERE type = 'table'").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    let mut out = String::new();
    for t in tables {
        let mut st = c.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
        let n = st.column_count();
        let mut rows = st.query([]).unwrap();
        while let Some(r) = rows.next().unwrap() {
            for i in 0..n {
                match r.get_ref(i).unwrap() {
                    rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => {
                        out.push_str(&String::from_utf8_lossy(b));
                        out.push('\n');
                    }
                    rusqlite::types::ValueRef::Integer(v) => out.push_str(&format!("{v}\n")),
                    _ => {}
                }
            }
        }
    }
    out
}

/// A source whose one note holds markers, to prove they never reach the store.
struct Marked;
impl NotesSource for Marked {
    fn list(&self, _: i64) -> Result<Vec<NoteHead>, &'static str> {
        Ok(vec![NoteHead { id: "n1".into(), at_ms: NOTE_AT_MS }])
    }
    fn get(&self, id: &str) -> Result<SourceNote, &'static str> {
        if id != "n1" {
            return Err("not_found");
        }
        Ok(SourceNote {
            id: "n1".into(),
            title: "Planning".into(),
            at_ms: NOTE_AT_MS,
            attendees: vec![("Priya Nair".into(), EMAIL_MARK.into())],
            text: format!("Priya will send the budget by Friday. {BODY_MARK} Ana to book the room."),
        })
    }
}

struct World {
    dir: PathBuf,
    conn: String,
    gate: Gate,
    service: StdioService,
    log: PathBuf,
}

fn proposal(note: &str, what: &str, owed_by: &str, who: Value, due: Value, quote: &str) -> Value {
    json!({ "note": note, "what": what, "owed_by": owed_by, "who": who, "due": due, "quote": quote })
}

fn result(proposals: Vec<Value>, sources: Vec<Value>, cursor_ms: i64) -> Value {
    json!({ "preview": null, "proposals": proposals, "sources": sources, "seen": [{ "note": "n1", "at": NOTE_AT_MS }], "cursor_ms": cursor_ms,
            "stopped": null, "resumes_at": null,
            "counts": { "notes": 1, "dropped": { "address": 0, "marking": 0, "window": 0 }, "model_calls": 1, "rejected": 0 } })
}

fn good() -> Value {
    result(
        vec![
            proposal("n1", "Send the budget", "them", json!("Priya"), json!("2026-12-18"), "Priya will send the budget by Friday"),
            proposal("n1", "Book the room", "me", json!(null), json!(null), "Ana to book the room"),
        ],
        vec![json!({ "note": "n1", "title": "Planning", "at": NOTE_AT_MS })],
        NOTE_AT_MS,
    )
}

/// A world with one personal notes connection, whose process is the script in `tests/fixtures/notes-service.mjs`.
fn world(name: &str, runs: Value, cap: u32) -> World {
    let dir = tmp(name);
    let mut s = open_at(&dir);
    let conn = meeting_notes::connect(&mut s, "ana@example.com", Label::Personal, NOW - 2 * 86_400).unwrap();
    drop(s);
    let log = dir.join("process.log");
    std::fs::write(&log, "").unwrap();
    let cfg = json!({ "log": log, "runs": runs });
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/notes-service.mjs")).unwrap();
    let script = dir.join("notes-service.mjs");
    std::fs::write(&script, src.replacen("/*CFG*/ {}", &cfg.to_string(), 1)).unwrap();
    let d = dir.clone();
    let gate = Gate::new(move || Ok(open_at(&d)), cap);
    let service = StdioService::with_limits(Path::new(NODE_PATH), &script, Duration::from_secs(60), Duration::from_secs(10)).unwrap();
    World { dir, conn, gate, service, log }
}

impl World {
    fn open(&self) -> Result<Store, NotesError> {
        Ok(open_at(&self.dir))
    }
    fn sync(&self, source: &dyn NotesSource, manual: bool) -> Result<Outcome, NotesError> {
        self.sync_at(source, manual, NOW)
    }
    fn sync_at(&self, source: &dyn NotesSource, manual: bool, now: i64) -> Result<Outcome, NotesError> {
        let open = || self.open();
        let clock = move || now;
        meeting_notes::sync(&open, &self.service, source, &self.gate, &clock, &self.conn, manual, &FixedZone(8 * 3600))
    }
    fn confirm(&self, source: &dyn NotesSource) -> Result<Outcome, NotesError> {
        let open = || self.open();
        let clock = || NOW;
        meeting_notes::confirm(&open, &self.service, source, &self.gate, &clock, &self.conn, &FixedZone(8 * 3600))
    }
    fn confirmed(&self) {
        open_at(&self.dir).notes_confirm(&self.conn).unwrap();
    }
    fn lines(&self) -> Vec<Value> {
        std::fs::read_to_string(&self.log).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }
    fn requests(&self) -> Vec<Value> {
        self.lines().into_iter().filter_map(|l| l.get("in").filter(|v| v.get("method").is_some()).cloned()).collect()
    }
    fn used(&self) -> u64 {
        open_at(&self.dir).background_view_json(NOW, 100).unwrap()["used"].as_u64().unwrap()
    }
}

fn items(dir: &Path) -> Vec<companion_shell::store::ItemView> {
    open_at(dir).list_items().unwrap()
}

// ---------------------------------------------------------------- Done when 1: proposed to-dos with owner, date and why

#[test]
fn a_made_up_note_gives_proposed_todos_with_owner_date_and_where_they_came_from() {
    let w = world("todos", json!([{ "result": good() }]), 40);
    w.confirmed();
    let out = w.sync(&MadeUpNotes::new(NOW), true).unwrap();
    assert!(matches!(out, Outcome::Done { created: 2, rejected: 0, .. }), "{out:?}");
    let all = items(&w.dir);
    assert_eq!(all.len(), 2);
    let theirs = all.iter().find(|i| i.title == "Send the budget").unwrap();
    assert_eq!(theirs.kind.as_str(), "follow_up", "someone else's to-do is a follow-up: waiting on them");
    assert_eq!(theirs.state, State::Proposed, "a note only proposes");
    assert_eq!(theirs.due_at, Some(DUE), "the date the note gave, at 17:00");
    assert_eq!(theirs.why, "Priya owes you, from the 3 Dec Planning note: \u{201c}Priya will send the budget by Friday\u{201d}");
    let mine = all.iter().find(|i| i.title == "Book the room").unwrap();
    assert_eq!(mine.kind.as_str(), "todo");
    assert_eq!(mine.state, State::Proposed, "even a to-do of the user's own starts as a proposal");
    assert_eq!(mine.due_at, None);
    assert_eq!(mine.why, "You to do, from the 3 Dec Planning note: \u{201c}Ana to book the room\u{201d}");
    for i in &all {
        assert_eq!(i.action, Action::None, "code chooses the action, a note never does");
        assert_eq!(i.account.as_deref(), Some(w.conn.as_str()));
        assert_eq!(i.classification, "personal");
    }
    // Accepting one is the user's own move, through the ordinary event.
    let mut s = open_at(&w.dir);
    s.apply(theirs.id, ItemEvent::Accept, Via::Shell, None, NOW).unwrap();
    assert_eq!(s.list_items().unwrap().iter().find(|i| i.id == theirs.id).unwrap().state, State::Open);
}

#[test]
fn the_same_result_again_changes_nothing_and_the_key_holds_the_connection_and_the_note() {
    let w = world("repeat", json!([{ "result": good() }]), 40);
    w.confirmed();
    w.sync(&MadeUpNotes::new(NOW), true).unwrap();
    let again = w.sync_at(&MadeUpNotes::new(NOW), true, NOW + 10).unwrap();
    assert!(matches!(again, Outcome::Done { created: 0, .. }), "{again:?}");
    assert_eq!(items(&w.dir).len(), 2);
    let keys: Vec<String> = side(&w.dir).prepare("SELECT dedupe_key FROM items ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    assert!(keys.iter().all(|k| k.starts_with(&format!("notes:{}:n1:", w.conn))), "{keys:?}");
    assert_ne!(keys[0], keys[1], "two to-dos from one note stay apart");
}

#[test]
fn a_result_that_does_not_fit_creates_nothing() {
    let long = "x".repeat(121);
    let base = || proposal("n1", "Send the budget", "them", json!("Priya"), json!("2026-12-18"), "Priya will send the budget by Friday");
    let bad = |f: &dyn Fn(&mut Value)| {
        let mut p = base();
        f(&mut p);
        p
    };
    let mut extra = base();
    extra["action"] = json!("open_link");
    let mut missing = base();
    missing.as_object_mut().unwrap().remove("quote");
    let hostile = vec![
        extra,
        missing,
        bad(&|p| p["what"] = json!(long)),
        bad(&|p| p["what"] = json!("   ")),
        bad(&|p| p["quote"] = json!("y".repeat(201))),
        bad(&|p| p["owed_by"] = json!("none")),
        bad(&|p| p["due"] = json!("2027-02-30")),
        bad(&|p| p["due"] = json!(20270115)),
        bad(&|p| p["note"] = json!("a/b")),
        bad(&|p| p["note"] = json!("other")),
        bad(&|p| p["who"] = json!(7)),
        bad(&|p| { p["owed_by"] = json!("me"); p["who"] = json!("Priya"); }),
        json!("a string"),
    ];
    let n = hostile.len() as u64;
    let w = world("hostile", json!([{ "result": result(hostile, vec![json!({ "note": "n1", "title": "Planning", "at": NOTE_AT_MS })], NOTE_AT_MS) }]), 40);
    w.confirmed();
    match w.sync(&MadeUpNotes::new(NOW), true).unwrap() {
        Outcome::Done { created, rejected, .. } => {
            assert_eq!(created, 0);
            assert_eq!(rejected, n, "every one is counted");
        }
        other => panic!("{other:?}"),
    }
    assert!(items(&w.dir).is_empty());
}

#[test]
fn control_characters_are_removed_and_a_title_is_never_cut() {
    let mut p = proposal("n1", "Send\u{7} the\u{1b}[31m budget", "them", json!("Pri\u{0}ya"), json!(null), "Priya will send the budget by Friday");
    p["quote"] = json!("Priya will\u{7} send the budget by Friday");
    let w = world("clean", json!([{ "result": result(vec![p], vec![json!({ "note": "n1", "title": "Planning", "at": NOTE_AT_MS })], NOTE_AT_MS) }]), 40);
    w.confirmed();
    w.sync(&MadeUpNotes::new(NOW), true).unwrap();
    let i = &items(&w.dir)[0];
    assert!(!i.title.chars().any(char::is_control) && !i.why.chars().any(char::is_control));
    // A source whose title is over 80 characters is not shortened to fit: its to-dos are dropped.
    let long = world("longtitle", json!([{ "result": result(vec![proposal("n1", "A", "me", json!(null), json!(null), "Ana to book the room")], vec![json!({ "note": "n1", "title": "t".repeat(81), "at": NOTE_AT_MS })], NOTE_AT_MS) }]), 40);
    long.confirmed();
    assert!(matches!(long.sync(&MadeUpNotes::new(NOW), true).unwrap(), Outcome::Done { created: 0, rejected: 1, .. }));
}

// ---------------------------------------------------------------- Done when 2: the note body is not stored

#[test]
fn the_note_body_and_attendees_are_not_in_the_store_after_a_sync() {
    // The script asks the shell to read the note, as the real process does, then reports what it found.
    let steps = json!([{ "line": { "connection": "CONN", "notes": "get", "id": "n1" } }]);
    let w = world("nobody", json!([{ "steps": steps, "result": good() }]), 40);
    // The connection id is known only now: patch it into the script's step.
    let script = std::fs::read_to_string(w.dir.join("notes-service.mjs")).unwrap().replace("CONN", &w.conn);
    std::fs::write(w.dir.join("notes-service.mjs"), script).unwrap();
    w.confirmed();
    w.sync(&Marked, true).unwrap();
    // The process really was handed the note (so this test could have failed).
    assert!(std::fs::read_to_string(&w.log).unwrap().contains(BODY_MARK), "the process was never given the note");
    let dump = everything(&w.dir);
    assert!(!dump.contains(BODY_MARK), "the note's text is in the store");
    assert!(!dump.contains(EMAIL_MARK) && !dump.contains("Priya Nair"), "an attendee's address or name is in the store");
    assert!(!dump.contains("Ana to book the room.") || dump.contains("\u{201c}Ana to book the room\u{201d}"), "only the quote may appear");
    // What is stored is the short to-do, the proof quote, the note's title and day, and an opaque pointer.
    assert!(dump.contains("Send the budget") && dump.contains("from the 3 Dec Planning note"));
    let external: String = side(&w.dir).query_row("SELECT external FROM items WHERE title = 'Send the budget'", [], |r| r.get(0)).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&external).unwrap(), json!({ "note": "n1", "owed_by": "them", "who": "Priya" }));
}

// ---------------------------------------------------------------- Done when 3: disconnect deletes everything derived

#[test]
fn disconnecting_deletes_every_item_derived_from_the_source_and_nothing_else() {
    let w = world("disconnect", json!([{ "result": good() }]), 40);
    w.confirmed();
    w.sync(&MadeUpNotes::new(NOW), true).unwrap();
    // An item the user typed, and one from another notes source, are not touched.
    let mut s = open_at(&w.dir);
    let other = meeting_notes::connect(&mut s, "ben@example.com", Label::Personal, NOW).unwrap();
    s.apply_notes(&other, &[companion_shell::store::NoteTodo { note: "x1".into(), title: "Ben's to-do".into(), why: "w".into(), due_at: None, mine: true, external: "{}".into() }], &[("x1".into(), 5)], Some(5), NOW).unwrap();
    s.upsert_item(
        &ItemDraft { kind: Kind::Todo, title: "My own item", why: "typed", rule: "typed", owner: Owner::Me, account: None, external: None, subject: None,
                     dedupe_key: "typed:mine", due_at: None, action: Action::None, classification: "synthetic", origin: Origin::Typed },
        Via::Shell,
        NOW,
    )
    .unwrap();
    assert_eq!(s.list_items().unwrap().len(), 4);
    let gone = meeting_notes::disconnect(&mut s, &w.conn, NOW + 1).unwrap();
    assert_eq!(gone, 2);
    let titles: Vec<String> = s.list_items().unwrap().into_iter().map(|i| i.title).collect();
    assert!(titles.contains(&"My own item".to_string()) && titles.contains(&"Ben's to-do".to_string()), "{titles:?}");
    assert!(!titles.contains(&"Send the budget".to_string()) && !titles.contains(&"Book the room".to_string()), "{titles:?}");
    drop(s);
    let dump = everything(&w.dir);
    assert!(!dump.contains("Send the budget") && !dump.contains("Priya owes you") && !dump.contains("from the 3 Dec Planning note"), "something derived is left");
    let n = |sql: &str| -> i64 { side(&w.dir).query_row(sql, [], |r| r.get(0)).unwrap() };
    assert_eq!(n(&format!("SELECT count(*) FROM notes_state WHERE connection = '{}'", w.conn)), 0);
    assert_eq!(n(&format!("SELECT count(*) FROM notes_seen WHERE connection = '{}'", w.conn)), 0);
    assert_eq!(n(&format!("SELECT count(*) FROM connections WHERE id = '{}'", w.conn)), 0);
    let s = open_at(&w.dir);
    let ev = events(&s);
    assert_eq!(ev.last().unwrap(), "connector_removed");
    let audit = s.export_audit().unwrap();
    let last: Value = serde_json::from_str(audit.lines().last().unwrap()).unwrap();
    assert!(last["shown"].as_str().unwrap().contains("\"provider\":\"notes\"") && last["shown"].as_str().unwrap().contains("\"items\":2"), "{last}");
    // Connecting the same source again starts clean: the same notes come back as new proposals.
    drop(s);
    let mut s = open_at(&w.dir);
    assert!(meeting_notes::connect(&mut s, "ana@example.com", Label::Personal, NOW + 2).is_ok());
}

#[test]
fn a_preview_on_screen_goes_with_the_source() {
    let preview = json!({ "preview": { "candidates": [{ "digest": D1, "text": "Meeting: Planning" }], "kept": 1, "dropped": { "address": 0, "marking": 0, "window": 0 } },
                          "proposals": [], "sources": [], "seen": [], "cursor_ms": null, "stopped": null, "resumes_at": null,
                          "counts": { "notes": 1, "dropped": { "address": 0, "marking": 0, "window": 0 }, "model_calls": 0, "rejected": 0 } });
    let w = world("previewgone", json!([{ "result": preview }]), 40);
    assert!(matches!(w.sync(&MadeUpNotes::new(NOW), true).unwrap(), Outcome::Preview { .. }));
    let mut s = open_at(&w.dir);
    meeting_notes::disconnect(&mut s, &w.conn, NOW).unwrap();
    assert_eq!(w.confirm(&MadeUpNotes::new(NOW)).unwrap_err(), NotesError::NoPreview);
}

// ---------------------------------------------------------------- Done when 4: a work-account source is refused

#[test]
fn a_work_account_source_is_refused_with_a_message_and_nothing_is_stored() {
    let dir = tmp("work");
    let mut s = open_at(&dir);
    // Labelled work.
    let e = meeting_notes::connect(&mut s, "ana@example.com", Label::Work, NOW).unwrap_err();
    assert_eq!(e.kind(), "work_account");
    assert_eq!(e.to_string(), "Meeting notes from a work account are not allowed here. Work accounts stay off.");
    // A work or school address, whatever it is labelled.
    for addr in ["lee@agency.gov.sg", "kim@school.edu.sg", "Lee@Sub.Agency.GOV.SG", "lee@agency.gov.sg."] {
        let e = meeting_notes::connect(&mut s, addr, Label::Personal, NOW).unwrap_err();
        assert_eq!(e.kind(), "blocked_domain", "{addr}");
        assert_eq!(e.to_string(), "That account is not allowed here: its address is a work or school address.");
    }
    // The user's own blocked list counts too.
    side(&dir).execute("INSERT INTO settings (key, value) VALUES ('blocked_domains', 'corp.example.org')", []).unwrap();
    assert_eq!(meeting_notes::connect(&mut s, "x@corp.example.org", Label::Personal, NOW).unwrap_err().kind(), "blocked_domain");
    // Not an address at all.
    for addr in ["", "no-at-sign", "a@b@c.com", "a b@example.com"] {
        assert_eq!(meeting_notes::connect(&mut s, addr, Label::Personal, NOW).unwrap_err().kind(), "bad_address", "{addr:?}");
    }
    assert!(s.connections().unwrap().is_empty(), "nothing was stored");
    let ev = events(&s);
    assert_eq!(ev.iter().filter(|e| *e == "connector_refused").count(), 6, "each refusal is recorded: {ev:?}");
    assert!(!ev.contains(&"connector_connected".to_string()));
    let audit = s.export_audit().unwrap();
    assert!(!audit.contains("gov.sg") && !audit.contains("agency") && !audit.contains("example.com"), "an audit record holds no address");
    // A good one connects, and a second time is refused.
    assert!(meeting_notes::connect(&mut s, "ana@example.com", Label::Personal, NOW).is_ok());
    assert_eq!(meeting_notes::connect(&mut s, "ANA@example.com", Label::Personal, NOW).unwrap_err().kind(), "already_connected");
}

#[test]
fn a_work_account_cannot_be_written_in_by_any_other_way() {
    let dir = tmp("workrow");
    let mut s = open_at(&dir);
    let id = format!("c{}", "a".repeat(32));
    s.add_connection(&id, "notes", "w@example.com", Label::Work, "notes.read", NOW).unwrap();
    assert!(!s.may_sync(&id), "a work row is never on");
    drop(s);
    let c = side(&dir).execute("UPDATE connections SET enabled = 1 WHERE id = ?1", [&id]);
    assert!(c.is_err(), "the table refuses a work row that is on");
}

// ---------------------------------------------------------------- the host: only what the process may ask

struct Probe;
impl NotesSource for Probe {
    fn list(&self, _: i64) -> Result<Vec<NoteHead>, &'static str> {
        Ok(vec![NoteHead { id: "n1".into(), at_ms: 5 }])
    }
    fn get(&self, _: &str) -> Result<SourceNote, &'static str> {
        Err("off")
    }
}

#[test]
fn the_process_may_list_and_read_one_note_and_nothing_else() {
    let dir = tmp("host");
    let mut s = open_at(&dir);
    let conn = meeting_notes::connect(&mut s, "ana@example.com", Label::Personal, NOW).unwrap();
    drop(s);
    let d = dir.clone();
    let gate = Gate::new(move || Ok(open_at(&d)), 40);
    let open = || Ok(open_at(&dir));
    let clock = || NOW;
    let host = NotesHost { source: &Probe, gate: &gate, open: &open, connection: &conn, confirmed: true, now: &clock };
    assert_eq!(host.line(&json!({ "connection": conn, "notes": "list", "after_ms": 0 }))["ok"], json!(true));
    for bad in [
        json!({ "connection": conn, "notes": "list" }),
        json!({ "connection": conn, "notes": "list", "after_ms": -1 }),
        json!({ "connection": conn, "notes": "list", "after_ms": 0, "extra": 1 }),
        json!({ "connection": conn, "notes": "get", "id": "a/b" }),
        json!({ "connection": conn, "notes": "delete", "id": "n1" }),
        json!({ "connection": conn, "method": "GET", "host": "gmail.googleapis.com", "path": "gmail/v1/users/me/threads" }),
        json!({ "hash": ["a@example.com"] }),
        json!({ "connection": format!("c{}", "b".repeat(32)), "notes": "list", "after_ms": 0 }),
        json!({ "notes": "list", "after_ms": 0 }),
        json!("a string"),
    ] {
        assert_eq!(host.line(&bad)["ok"], json!(false), "{bad}");
    }
    // A source that fails says a closed word, not its own text.
    assert_eq!(host.line(&json!({ "connection": conn, "notes": "get", "id": "n1" })), json!({ "ok": false, "error": "off" }));
}

#[test]
fn a_paused_or_removed_source_answers_nothing_and_the_sync_does_not_run() {
    let w = world("paused", json!([{ "steps": [{ "model": true }], "result": good() }]), 40);
    w.confirmed();
    open_at(&w.dir).set_paused(true, NOW).unwrap();
    assert_eq!(w.sync(&MadeUpNotes::new(NOW), true).unwrap_err(), NotesError::Off);
    assert!(w.requests().is_empty(), "the process was never started for a paused source");
    open_at(&w.dir).set_paused(false, NOW).unwrap();
    assert!(w.sync(&MadeUpNotes::new(NOW), true).is_ok());
    // A Google connection id is not a notes source.
    let mut s = open_at(&w.dir);
    let g = format!("c{}", "9".repeat(32));
    s.add_connection(&g, "google", "g@example.com", Label::Personal, "openid email", NOW).unwrap();
    drop(s);
    let open = || Ok(open_at(&w.dir));
    let clock = || NOW;
    assert_eq!(meeting_notes::sync(&open, &w.service, &MadeUpNotes::new(NOW), &w.gate, &clock, &g, true, &FixedZone(8 * 3600)).unwrap_err(), NotesError::Off);
}

// ---------------------------------------------------------------- the preview, the gate and the limits

#[test]
fn nothing_goes_to_a_model_before_the_user_confirms_and_the_confirm_sends_only_what_was_shown() {
    let preview = json!({ "preview": { "candidates": [{ "digest": D1, "text": "Meeting: Planning\nDate: 2026-12-03" }], "kept": 1, "dropped": { "address": 1, "marking": 0, "window": 0 } },
                          "proposals": [], "sources": [], "seen": [], "cursor_ms": null, "stopped": null, "resumes_at": null,
                          "counts": { "notes": 2, "dropped": { "address": 0, "marking": 0, "window": 0 }, "model_calls": 0, "rejected": 0 } });
    // The script asks for a model slot in both runs. In the first, nothing is confirmed, so the host refuses it.
    let w = world("preview", json!([{ "steps": [{ "model": true }], "result": preview }, { "steps": [{ "model": true }], "result": good() }]), 40);
    match w.sync(&MadeUpNotes::new(NOW), true).unwrap() {
        Outcome::Preview { texts, kept, dropped } => {
            assert_eq!(texts, vec!["Meeting: Planning\nDate: 2026-12-03".to_string()]);
            assert_eq!(kept, 1);
            assert_eq!(dropped["address"], json!(1));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(w.used(), 0, "no model call was counted before the confirm");
    assert!(w.lines().iter().any(|l| l.get("refused").is_some()), "the host refused the slot");
    assert!(items(&w.dir).is_empty());
    assert!(!open_at(&w.dir).notes_state(&w.conn).unwrap().confirmed);
    // Confirming sends the digests of what was shown, and is a real run.
    let out = w.confirm(&MadeUpNotes::new(NOW)).unwrap();
    assert!(matches!(out, Outcome::Done { created: 2, .. }), "{out:?}");
    let req = &w.requests()[1]["params"];
    assert_eq!(req["confirmed"], json!(true));
    assert_eq!(req["only_digests"], json!([D1]));
    assert!(open_at(&w.dir).notes_state(&w.conn).unwrap().confirmed);
    assert_eq!(w.used(), 1, "the call went through the gate and was counted");
    // A confirm with no preview on screen is refused.
    assert_eq!(w.confirm(&MadeUpNotes::new(NOW)).unwrap_err(), NotesError::NoPreview);
}

#[test]
fn every_model_call_goes_through_the_gate_and_the_cap_stops_it() {
    let capped = json!({ "stopped": "capped", "resumes_at": 1_800_050_000 });
    let mut r = good();
    r["stopped"] = capped["stopped"].clone();
    r["resumes_at"] = capped["resumes_at"].clone();
    // Cap of 1: the first slot is allowed and counted, the second is refused.
    let w = world("cap", json!([{ "steps": [{ "model": true }, { "model": true }], "result": r }]), 1);
    w.confirmed();
    let out = w.sync(&MadeUpNotes::new(NOW), true).unwrap();
    assert_eq!(w.used(), 1);
    let lines = w.lines();
    assert!(lines.iter().any(|l| l.get("end").is_some()), "the first call ran: {lines:?}");
    assert!(lines.iter().any(|l| l["refused"]["refused"] == json!("capped")), "the second was refused as capped: {lines:?}");
    match out {
        Outcome::Done { waiting: Some(w), .. } => assert_eq!(w.why, "capped"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_stop_switch_refuses_a_slot_and_the_cursor_only_moves_on_what_was_handled() {
    let w = world("stop", json!([{ "steps": [{ "model": true }], "result": good() }]), 40);
    w.confirmed();
    // The switch goes on between two syncs: the next run is Off before the process starts.
    open_at(&w.dir).set_paused(true, NOW).unwrap();
    assert_eq!(w.sync(&MadeUpNotes::new(NOW), true).unwrap_err(), NotesError::Off);
    open_at(&w.dir).set_paused(false, NOW).unwrap();
    w.sync(&MadeUpNotes::new(NOW), true).unwrap();
    let s = open_at(&w.dir);
    assert_eq!(s.notes_state(&w.conn).unwrap().cursor_ms, Some(NOTE_AT_MS));
    assert_eq!(s.notes_seen(&w.conn).unwrap(), vec![("n1".to_string(), NOTE_AT_MS)]);
}

#[test]
fn an_event_triggered_sync_within_five_minutes_is_skipped_and_a_manual_one_runs() {
    let w = world("gap", json!([{ "result": good() }, { "result": good() }]), 40);
    w.confirmed();
    w.sync(&MadeUpNotes::new(NOW), true).unwrap();
    assert_eq!(w.sync_at(&MadeUpNotes::new(NOW), false, NOW + 60).unwrap(), Outcome::Skipped);
    assert_eq!(w.requests().len(), 1);
    assert!(matches!(w.sync_at(&MadeUpNotes::new(NOW), true, NOW + 60).unwrap(), Outcome::Done { .. }));
    assert_eq!(w.requests().len(), 2);
    // The request carries exactly the fixed fields and the notes already read.
    let p = &w.requests()[1]["params"];
    let mut keys: Vec<&str> = p.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["after", "confirmed", "connection", "known", "limit", "only_digests", "since", "user_domains"]);
    assert_eq!(p["known"], json!({ "n1": NOTE_AT_MS }));
    // The cursor is older than the read window (the connect day), so the list starts at the window: never earlier.
    assert_eq!(p["after"], p["since"]);
    assert_eq!(p["since"], json!(1_799_769_600));
}

// ---------------------------------------------------------------- the store keeps its older rows

#[test]
fn a_store_made_before_this_change_keeps_its_google_connections_and_can_hold_a_notes_source() {
    let dir = tmp("migrate");
    drop(open_at(&dir));
    {
        let c = side(&dir);
        c.execute_batch(
            "DROP TABLE connections;
             CREATE TABLE connections (
               id TEXT PRIMARY KEY, provider TEXT NOT NULL CHECK (provider IN ('google')), address TEXT NOT NULL,
               label TEXT NOT NULL CHECK (label IN ('personal', 'work')), enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
               scopes TEXT NOT NULL, connected_at INTEGER NOT NULL, connectors TEXT NOT NULL DEFAULT '', last_sync INTEGER,
               CHECK (label = 'personal' OR enabled = 0), UNIQUE (provider, address));",
        )
        .unwrap();
        c.execute("INSERT INTO connections (id, provider, address, label, enabled, scopes, connected_at, last_sync) VALUES (?1, 'google', 'old@example.com', 'personal', 1, 'openid email', 7, 9)", [format!("c{}", "1".repeat(32))]).unwrap();
        assert!(c.execute("INSERT INTO connections (id, provider, address, label, enabled, scopes, connected_at) VALUES ('x', 'notes', 'a@b.c', 'personal', 1, 's', 1)", []).is_err(), "the old table refuses a notes row");
    }
    let mut s = open_at(&dir);
    let rows = s.connections().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!((rows[0].provider.as_str(), rows[0].address.as_str(), rows[0].connected_at, rows[0].last_sync), ("google", "old@example.com", 7, Some(9)));
    assert!(meeting_notes::connect(&mut s, "new@example.com", Label::Personal, NOW).is_ok());
    assert_eq!(s.connections().unwrap().len(), 2);
    // Opening again changes nothing.
    drop(s);
    assert_eq!(open_at(&dir).connections().unwrap().len(), 2);
}
