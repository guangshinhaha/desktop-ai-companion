//! Calendar sync on the shell's side (#176, decision 0017 sections 1, 2, 3 and 5, TD 2E). Prototype build only,
//! no `no-keychain`. Made-up connections, tokens, addresses and meetings; the "provider" is a recording fake, so
//! no request leaves the machine. The sync makes no model call and has no path to one.
#![cfg(all(feature = "prototype", not(feature = "no-keychain")))]

use companion_shell::connectors::calendar::{self, rfc3339_utc, CalendarError, Host, Outcome, MIN_GAP_SECS};
use companion_shell::connectors::relay::{HashKey, Incoming, Outgoing, Relay, TokenError, TokenSource, Transport, TransportError};
use companion_shell::connectors::CALENDAR_SCOPE;
use companion_shell::store::{Fixed, FollowUp, ItemEvent, Label, Store, Via};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const NOW: i64 = 1_800_000_000;
const ACCESS: &str = "MARKER-ACCESS-7f3a";
const OWN: &str = "ana@example.com";

fn cid(name: &str) -> String {
    let fnv = |seed: u64| name.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("c{:016x}{:016x}", fnv(0xcbf2_9ce4_8422_2325), fnv(0x8422_2325_cbf2_9ce4))
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-calendar-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open_at(dir: &Path) -> Store {
    Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap()
}

/// A second plain connection to the same file, for what the store API cannot do.
fn side(dir: &Path) -> rusqlite::Connection {
    let c = rusqlite::Connection::open(dir.join("store.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "03".repeat(32))).unwrap();
    c
}

fn hash(a: &str) -> String {
    HashKey::from_bytes([7u8; 32]).hash(a).unwrap()
}

/// Everything the fake provider saw, and what it will answer next.
#[derive(Clone)]
struct Fake {
    seen: Arc<Mutex<Vec<(String, String, String, Vec<(String, String)>)>>>,
    status: Arc<Mutex<u16>>,
    pages: Arc<Mutex<Vec<Value>>>,
}
impl Transport for Fake {
    fn send(&self, out: &Outgoing) -> Result<Incoming, TransportError> {
        self.seen.lock().unwrap().push((out.method.as_str().into(), out.host.into(), out.path.clone(), out.query.clone()));
        let status = *self.status.lock().unwrap();
        let mut pages = self.pages.lock().unwrap();
        let body = if pages.is_empty() { json!({ "items": [] }) } else { pages.remove(0) };
        Ok(Incoming { status, body: body.to_string().into_bytes() })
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
    fake: Fake,
    relay: Relay,
}

fn world(name: &str) -> World {
    let dir = tmp(name);
    let conn = cid(name);
    open_at(&dir).add_connection(&conn, "google", OWN, Label::Personal, &format!("openid email {CALENDAR_SCOPE}"), NOW - 86_400).unwrap();
    let fake = Fake { seen: Default::default(), status: Arc::new(Mutex::new(200)), pages: Default::default() };
    let d = dir.clone();
    let relay = Relay::new(Box::new(fake.clone()), Box::new(Fixedtoken), Box::new(move |id: &str| open_at(&d).may_sync(id)))
        .with_hash_key(HashKey::from_bytes([7u8; 32]));
    World { conn, dir, fake, relay }
}

impl World {
    fn answer(&self, items: Vec<Value>) {
        *self.fake.pages.lock().unwrap() = vec![json!({ "items": items })];
    }
    fn sync_at(&self, manual: bool, now: i64) -> Result<Outcome, CalendarError> {
        let open = || Ok(open_at(&self.dir));
        let clock = move || now;
        calendar::sync(&open, &Host { relay: &self.relay, now: &clock }, &self.conn, manual)
    }
    fn sync(&self, manual: bool) -> Result<Outcome, CalendarError> {
        self.sync_at(manual, NOW)
    }
    fn meetings(&self) -> Vec<companion_shell::store::Meeting> {
        open_at(&self.dir).calendar_meetings(NOW, NOW + companion_shell::store::CALENDAR_WINDOW_SECS).unwrap()
    }
    fn requests(&self) -> usize {
        self.fake.seen.lock().unwrap().len()
    }
}

/// A made-up Google event, as the `fields` mask returns it.
fn event(id: &str, summary: &str, start: i64, end: i64, people: &[&str]) -> Value {
    json!({
        "id": id, "status": "confirmed", "summary": summary,
        "start": { "dateTime": rfc3339_utc(start) }, "end": { "dateTime": rfc3339_utc(end) },
        "organizer": { "email": people.first().copied().unwrap_or(OWN) }, "creator": { "email": OWN },
        "attendees": people.iter().map(|p| json!({ "email": p })).chain([json!({ "email": OWN, "self": true })]).collect::<Vec<_>>(),
    })
}

/// An open follow-up from `sender`, in `conn`, as the mail sync leaves it once the user accepts it.
fn open_item(dir: &Path, conn: &str, thread: &str, title: &str, sender: &str) -> i64 {
    let mut s = open_at(dir);
    let up = FollowUp {
        thread: thread.into(), message: format!("m{thread}"), title: title.into(), why: "Made-up".into(), due_at: None,
        external: json!({ "owed_by": "me", "from": "Dev", "from_hash": hash(sender), "thread": thread, "message": format!("m{thread}") }).to_string(),
        internal_ms: 1,
    };
    s.apply_gmail(conn, &[up], &[], Some(1), NOW).unwrap();
    let id = s.list_items().unwrap().into_iter().find(|i| i.title == title).unwrap().id;
    s.apply(id, ItemEvent::Accept, Via::Shell, None, NOW).unwrap();
    id
}

// ---------------------------------------------------------------- read-only, two days, no model

#[test]
fn the_sync_sends_one_get_for_the_next_two_days_and_nothing_else() {
    let w = world("one-get");
    w.answer(vec![event("e1", "Budget review", NOW + 3600, NOW + 7200, &["dev@example.com"])]);
    let out = w.sync(true).unwrap();
    assert!(matches!(out, Outcome::Done { kept: 1, .. }));
    let seen = w.fake.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    let (method, host, path, query) = &seen[0];
    assert_eq!((method.as_str(), host.as_str(), path.as_str()), ("GET", "www.googleapis.com", "calendar/v3/calendars/primary/events"));
    let q = |k: &str| query.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
    assert_eq!(q("timeMin").unwrap(), rfc3339_utc(NOW));
    assert_eq!(q("timeMax").unwrap(), rfc3339_utc(NOW + 2 * 86_400));
    assert_eq!(q("singleEvents").as_deref(), Some("true"));
    // Google is asked for ids, times, a title and addresses: no description, place or link.
    let fields = q("fields").unwrap();
    for never in ["description", "location", "hangoutLink", "conferenceData", "displayName"] {
        assert!(!fields.contains(never), "{never}");
    }
}

#[test]
fn a_write_to_the_calendar_is_refused_by_the_relay_whoever_asks() {
    let w = world("no-write");
    for method in ["POST", "PATCH", "PUT", "DELETE"] {
        let reply = w.relay.handle(&json!({
            "connection": w.conn, "method": method, "host": "www.googleapis.com",
            "path": "calendar/v3/calendars/primary/events", "body": { "summary": "x" },
        }));
        assert_eq!(reply["ok"], json!(false), "{method}");
    }
    assert_eq!(w.requests(), 0, "no request left the shell");
}

#[test]
fn the_sync_has_no_path_to_a_model() {
    // #312 item 4: every background model call goes through `Gate::model_call`. The calendar makes none. Its code
    // (comments left out) may name only what a read-only calendar needs: a list, not a ban list, so a new way
    // to a model (`crate::mail_runtime()`, a service handle) fails here whatever it is called.
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/connectors/calendar.rs")).unwrap();
    let code: String = src.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    // Every path into the crate or a sibling module starts with one of these.
    let allowed = ["rules", "store", "relay", "blocked", "CALENDAR_SCOPE"];
    for prefix in ["crate::", "super::", "companion_shell::"] {
        for (at, _) in code.match_indices(prefix) {
            let rest = &code[at + prefix.len()..];
            // `super::{a, b}` names several at once.
            let names: Vec<String> = match rest.strip_prefix('{') {
                Some(list) => list.split('}').next().unwrap().split(',').map(|n| n.trim().to_string()).collect(),
                None => vec![rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect()],
            };
            for ident in names {
                assert!(allowed.contains(&ident.as_str()), "calendar.rs reaches `{prefix}{ident}`");
            }
        }
    }
    // The `use` lines name only those, plus the std, serde and time crates the sync needs.
    for line in code.lines().filter(|l| l.trim_start().starts_with("use ")) {
        let root = line.trim_start()[4..].split("::").next().unwrap().trim();
        assert!(["super", "crate", "serde_json", "std", "time"].contains(&root), "use {root}");
    }
    let lower = code.to_lowercase();
    for banned in ["gate", "model", "service", "adapter", "background", "mail_runtime", "gmail", "stdio", "process", "command::new"] {
        assert!(!lower.contains(banned), "calendar.rs mentions {banned}");
    }
}

// ---------------------------------------------------------------- what is kept

#[test]
fn only_hashes_titles_and_times_are_kept_and_no_address_reaches_the_store_or_the_reply() {
    let w = world("keeps");
    w.answer(vec![event("e1", "Budget review", NOW + 3600, NOW + 7200, &["dev@example.com", "kim@example.org"])]);
    let out = w.sync(true).unwrap();
    let m = w.meetings();
    assert_eq!(m.len(), 1);
    assert_eq!((m[0].start, m[0].end, m[0].title.as_str()), (NOW + 3600, NOW + 7200, "Budget review"));
    // Every cell of both tables, as text, and the reply the page gets: no address, no token.
    let c = side(&w.dir);
    let mut dump = out.to_json().to_string();
    for sql in ["SELECT connection || event || title || people FROM calendar_events", "SELECT connection || last_run FROM calendar_state"] {
        let mut st = c.prepare(sql).unwrap();
        for row in st.query_map([], |r| r.get::<_, String>(0)).unwrap() {
            dump.push_str(&row.unwrap());
        }
    }
    assert!(dump.contains(&hash("dev@example.com")), "the attendee is kept as a keyed hash");
    assert!(!dump.contains(&hash(OWN)), "the user's own address is not kept");
    for secret in ["dev@example.com", "kim@example.org", OWN, ACCESS, "@", "example.org"] {
        assert!(!dump.contains(secret), "{secret} in {dump}");
    }
}

#[test]
fn the_user_own_address_is_not_a_person_to_match() {
    let w = world("self");
    w.answer(vec![event("e1", "Standup", NOW + 3600, NOW + 5400, &["dev@example.com"])]);
    w.sync(true).unwrap();
    // An item from the user's own address would match every meeting; the sync never stores that hash.
    let id = open_item(&w.dir, &w.conn, "t-self", "from myself", OWN);
    let m = &w.meetings()[0];
    assert!(m.related.iter().all(|r| r.item != id));
}

#[test]
fn a_meeting_with_a_blocked_address_is_dropped_whole() {
    let w = world("blocked");
    w.answer(vec![
        event("ok", "Lunch", NOW + 3600, NOW + 7200, &["dev@example.com"]),
        event("gov", "Policy", NOW + 3600, NOW + 7200, &["dev@example.com", "pat@moe.gov.sg"]),
        event("edu", "Class", NOW + 3600, NOW + 7200, &["lee@school.edu.sg"]),
        event("caps", "Shouting", NOW + 3600, NOW + 7200, &["Y@GOV.SG."]),
        event("look", "Lookalike", NOW + 3600, NOW + 7200, &["x@gov.sg.example.com"]),
    ]);
    let out = w.sync(true).unwrap();
    assert!(matches!(out, Outcome::Done { kept: 2, dropped_address: 3, .. }), "{out:?}");
    let mut titles: Vec<String> = w.meetings().into_iter().map(|m| m.title).collect();
    titles.sort();
    assert_eq!(titles, vec!["Lookalike", "Lunch"], "a domain that only contains gov.sg is not under it");
}

#[test]
fn the_users_own_blocked_domain_list_drops_meetings_too() {
    let w = world("user-list");
    side(&w.dir).execute("INSERT INTO settings (key, value) VALUES ('blocked_domains', 'agency.example')", []).unwrap();
    w.answer(vec![event("a", "Agency sync", NOW + 3600, NOW + 7200, &["boss@team.agency.example"]), event("b", "Friends", NOW + 3600, NOW + 7200, &["pal@example.net"])]);
    w.sync(true).unwrap();
    assert_eq!(w.meetings().into_iter().map(|m| m.title).collect::<Vec<_>>(), vec!["Friends"]);
}

#[test]
fn all_day_cancelled_and_ended_events_are_not_kept() {
    let w = world("left-out");
    let mut all_day = event("day", "Holiday", 0, 0, &[]);
    all_day["start"] = json!({ "date": "2027-01-15" });
    all_day["end"] = json!({ "date": "2027-01-16" });
    let mut cancelled = event("gone", "Cancelled", NOW + 3600, NOW + 7200, &[]);
    cancelled["status"] = json!("cancelled");
    w.answer(vec![all_day, cancelled, event("past", "Over", NOW - 7200, NOW - 3600, &[]), event("now", "Running", NOW - 600, NOW + 600, &[])]);
    let out = w.sync(true).unwrap();
    assert!(matches!(out, Outcome::Done { kept: 1, left_out: 3, .. }), "{out:?}");
    assert_eq!(w.meetings().into_iter().map(|m| m.title).collect::<Vec<_>>(), vec!["Running"]);
}

#[test]
fn each_sync_replaces_the_set_and_a_meeting_is_gone_once_it_ends() {
    let w = world("replace");
    w.answer(vec![event("a", "First", NOW + 600, NOW + 1200, &[]), event("b", "Second", NOW + 7200, NOW + 9000, &[])]);
    w.sync(true).unwrap();
    assert_eq!(w.meetings().len(), 2);
    // Google no longer lists "First" (it was deleted there): the next read drops it here.
    w.answer(vec![event("b", "Second", NOW + 7200, NOW + 9000, &[])]);
    w.sync_at(true, NOW + 60).unwrap();
    assert_eq!(w.meetings().into_iter().map(|m| m.title).collect::<Vec<_>>(), vec!["Second"]);
    // After "Second" ends it is not shown, whether or not a sync has run.
    let later = open_at(&w.dir).calendar_meetings(NOW + 9001, NOW + 9001 + 86_400).unwrap();
    assert!(later.is_empty());
}

#[test]
fn a_failed_read_keeps_what_was_there() {
    let w = world("fail");
    w.answer(vec![event("a", "Kept", NOW + 600, NOW + 1200, &[])]);
    w.sync(true).unwrap();
    *w.fake.status.lock().unwrap() = 500;
    assert_eq!(w.sync(true).unwrap_err(), CalendarError::Unavailable);
    *w.fake.status.lock().unwrap() = 401;
    assert_eq!(w.sync(true).unwrap_err(), CalendarError::Unavailable);
    assert_eq!(w.meetings().len(), 1);
}

// ---------------------------------------------------------------- a related open item beside a meeting

#[test]
fn an_open_item_from_someone_at_the_meeting_shows_beside_it() {
    let w = world("related");
    w.answer(vec![
        event("m1", "Budget review", NOW + 3600, NOW + 7200, &["dev@example.com", "kim@example.org"]),
        event("m2", "Solo focus", NOW + 8000, NOW + 9000, &[]),
    ]);
    w.sync(true).unwrap();
    let dev = open_item(&w.dir, &w.conn, "t1", "Send Dev the budget", "dev@example.com");
    let _stranger = open_item(&w.dir, &w.conn, "t2", "Reply to a stranger", "zed@example.com");
    let m = w.meetings();
    assert_eq!(m[0].title, "Budget review");
    assert_eq!(m[0].related.iter().map(|r| (r.item, r.title.as_str())).collect::<Vec<_>>(), vec![(dev, "Send Dev the budget")]);
    assert!(m[1].related.is_empty());
}

#[test]
fn a_proposed_done_or_other_accounts_item_does_not_show() {
    let w = world("related-not");
    w.answer(vec![event("m1", "Budget review", NOW + 3600, NOW + 7200, &["dev@example.com"])]);
    w.sync(true).unwrap();
    // Proposed: the mail sync made it and the user has not accepted it.
    let mut s = open_at(&w.dir);
    let up = FollowUp {
        thread: "tp".into(), message: "mp".into(), title: "Still a proposal".into(), why: "Made-up".into(), due_at: None,
        external: json!({ "from_hash": hash("dev@example.com") }).to_string(), internal_ms: 1,
    };
    s.apply_gmail(&w.conn, &[up], &[], Some(1), NOW).unwrap();
    // Done.
    let done = open_item(&w.dir, &w.conn, "td", "Already done", "dev@example.com");
    s.apply(done, ItemEvent::Done, Via::Shell, None, NOW).unwrap();
    // Another account's item from the same person.
    let other = cid("related-not-other");
    s.add_connection(&other, "google", "ben@example.com", Label::Personal, "openid email", NOW - 86_400).unwrap();
    open_item(&w.dir, &other, "to", "On the other account", "dev@example.com");
    assert!(w.meetings()[0].related.is_empty());
}

// ---------------------------------------------------------------- triggers, work-off and the stop rules

#[test]
fn an_event_trigger_is_skipped_within_five_minutes_and_a_manual_refresh_always_runs() {
    let w = world("gap");
    w.answer(vec![]);
    w.sync(true).unwrap();
    assert_eq!(w.requests(), 1);
    assert_eq!(w.sync_at(false, NOW + MIN_GAP_SECS - 1).unwrap(), Outcome::Skipped);
    assert_eq!(w.requests(), 1, "a skipped trigger sends nothing");
    w.sync_at(true, NOW + 10).unwrap();
    assert_eq!(w.requests(), 2);
    w.sync_at(false, NOW + 10 + MIN_GAP_SECS).unwrap();
    assert_eq!(w.requests(), 3);
}

#[test]
fn work_paused_unscoped_and_unknown_connections_do_not_sync() {
    let w = world("off");
    // Paused.
    open_at(&w.dir).set_paused(true, NOW).unwrap();
    assert_eq!(w.sync(true).unwrap_err(), CalendarError::Off);
    open_at(&w.dir).set_paused(false, NOW).unwrap();
    // A work account is stored off.
    let work = cid("off-work");
    open_at(&w.dir).add_connection(&work, "google", "wes@example.com", Label::Work, &format!("openid email {CALENDAR_SCOPE}"), NOW).unwrap();
    let open = || Ok(open_at(&w.dir));
    let clock = || NOW;
    let host = Host { relay: &w.relay, now: &clock };
    assert_eq!(calendar::sync(&open, &host, &work, true).unwrap_err(), CalendarError::Off);
    // No calendar access at sign-in.
    let mailonly = cid("off-mail");
    open_at(&w.dir).add_connection(&mailonly, "google", "meg@example.com", Label::Personal, "openid email", NOW).unwrap();
    assert_eq!(calendar::sync(&open, &host, &mailonly, true).unwrap_err(), CalendarError::NoCalendarAccess);
    assert_eq!(calendar::sync(&open, &host, "c-nothing", true).unwrap_err(), CalendarError::Off);
    assert_eq!(w.requests(), 0);
}

#[test]
fn disconnecting_deletes_the_meetings() {
    let w = world("disconnect");
    w.answer(vec![event("a", "Gone soon", NOW + 600, NOW + 1200, &["dev@example.com"])]);
    w.sync(true).unwrap();
    assert_eq!(w.meetings().len(), 1);
    open_at(&w.dir).remove_connection(&w.conn, true, NOW).unwrap();
    assert!(w.meetings().is_empty());
    assert_eq!(open_at(&w.dir).calendar_last_run(&w.conn).unwrap(), None);
}

#[test]
fn a_calendar_longer_than_one_sync_reads_is_cut_off_and_says_so() {
    let w = world("cut");
    let many: Vec<Value> = (0..120).map(|i| event(&format!("e{i}"), &format!("M{i}"), NOW + 600 + i, NOW + 1200 + i, &[])).collect();
    w.answer(many);
    let out = w.sync(true).unwrap();
    assert!(matches!(out, Outcome::Done { kept: 100, cut_off: true, .. }), "{out:?}");
}

#[test]
fn the_title_is_cleaned_and_a_missing_one_is_named() {
    let w = world("title");
    let mut bare = event("b", "x", NOW + 600, NOW + 1200, &[]);
    bare.as_object_mut().unwrap().remove("summary");
    w.answer(vec![event("a", "  Line\u{0}one\ntwo  ", NOW + 600, NOW + 1200, &[]), bare]);
    w.sync(true).unwrap();
    let titles: Vec<String> = w.meetings().into_iter().map(|m| m.title).collect();
    assert_eq!(titles, vec!["Lineonetwo", "(No title)"]);
}

// ---------------------------------------------------------------- found by the adversarial review

#[test]
fn a_blocked_address_in_the_title_drops_the_meeting_and_another_address_is_not_kept_in_clear() {
    let w = world("title-address");
    w.answer(vec![
        event("a", "Call pat@moe.gov.sg about the budget", NOW + 600, NOW + 1200, &["dev@example.com"]),
        event("b", "Lunch with <kim@example.org>, then (lee@example.net).", NOW + 600, NOW + 1200, &[]),
        event("c", "Email me@ at noon", NOW + 600, NOW + 1200, &[]),
    ]);
    let out = w.sync(true).unwrap();
    assert!(matches!(out, Outcome::Done { kept: 2, dropped_address: 1, .. }), "{out:?}");
    let mut titles: Vec<String> = w.meetings().into_iter().map(|m| m.title).collect();
    titles.sort();
    assert_eq!(titles, vec!["Email me@ at noon", "Lunch with <[address]>, then ([address])."]);
}

#[test]
fn a_blocked_copy_of_an_event_id_keeps_the_event_out_whichever_copy_came_first() {
    for (name, first_is_clean) in [("dup-clean-first", true), ("dup-blocked-first", false)] {
        let w = world(name);
        let clean = event("d1", "Clean copy", NOW + 600, NOW + 1200, &["dev@example.com"]);
        let blocked = event("d1", "Blocked copy", NOW + 600, NOW + 1200, &["pat@moe.gov.sg"]);
        w.answer(if first_is_clean { vec![clean, blocked] } else { vec![blocked, clean] });
        w.sync(true).unwrap();
        assert!(w.meetings().is_empty(), "{name}");
    }
}

#[test]
fn an_event_that_ends_before_it_starts_or_lasts_more_than_a_week_is_not_a_meeting() {
    let w = world("times");
    w.answer(vec![
        event("rev", "Backwards", NOW + 1200, NOW + 600, &[]),
        event("zero", "Zero", NOW + 600, NOW + 600, &[]),
        event("forever", "Never ends", NOW + 600, NOW + 3 * 365 * 86_400, &[]),
        event("long", "Conference", NOW + 600, NOW + 600 + 3 * 86_400, &[]),
    ]);
    let out = w.sync(true).unwrap();
    assert!(matches!(out, Outcome::Done { kept: 1, left_out: 3, .. }), "{out:?}");
    assert_eq!(w.meetings()[0].title, "Conference");
}

#[test]
fn a_sync_that_finds_the_account_paused_after_reading_saves_nothing() {
    let w = world("pause-late");
    w.answer(vec![event("a", "Old", NOW + 600, NOW + 1200, &[])]);
    w.sync(true).unwrap();
    // The relay allows a request only while the account may sync, so pause lands between the last page and the
    // save: the save is checked again.
    struct Pausing<'a>(&'a World);
    impl calendar::CalendarHost for Pausing<'_> {
        fn line(&self, line: &Value) -> Value {
            let reply = self.0.relay.handle(line);
            if line.get("hash").is_some() {
                open_at(&self.0.dir).set_paused(true, NOW).unwrap();
            }
            reply
        }
        fn now(&self) -> i64 {
            NOW
        }
    }
    w.answer(vec![event("b", "New", NOW + 600, NOW + 1200, &["dev@example.com"])]);
    let open = || Ok(open_at(&w.dir));
    assert_eq!(calendar::sync(&open, &Pausing(&w), &w.conn, true).unwrap_err(), CalendarError::Off);
    assert_eq!(w.meetings().into_iter().map(|m| m.title).collect::<Vec<_>>(), vec!["Old"]);
}

#[test]
fn an_address_split_by_a_control_or_invisible_character_is_still_found_in_the_title() {
    // Folding comes first (control and format characters removed, full-width forms mapped), then the scan.
    let blocked_forms = [
        "Call pat\n@moe.gov.sg re budget", "Call pat\t@moe.gov.sg re budget", "Call pat\r@moe.gov.sg re budget",
        "Call pat\u{200B}@moe.gov.sg re budget", "Call pat@\u{200D}moe.gov.sg re budget", "Call pat\u{00AD}@moe.gov.sg re budget",
        "Call pat\u{FF20}moe.gov.sg re budget", "Call pat\u{FE6B}moe.gov.sg re budget", "Call \u{FF50}at@moe.gov.sg re budget",
        "Call pat@moe\u{2060}.gov.sg re budget", "Call pat@moe.gov.sg\u{FEFF}",
    ];
    for (i, t) in blocked_forms.iter().enumerate() {
        let w = world(&format!("fold-blocked-{i}"));
        w.answer(vec![event("a", t, NOW + 600, NOW + 1200, &[])]);
        let out = w.sync(true).unwrap();
        assert!(matches!(out, Outcome::Done { kept: 0, dropped_address: 1, .. }), "{t:?} {out:?}");
        assert!(w.meetings().is_empty());
    }
    let clear_forms = ["Lunch kim\n@example.org", "Lunch kim\t@example.org", "Lunch kim\r@example.org", "Lunch kim\u{200B}@example.org", "Lunch kim\u{FF20}example.org"];
    for (i, t) in clear_forms.iter().enumerate() {
        let w = world(&format!("fold-clear-{i}"));
        w.answer(vec![event("a", t, NOW + 600, NOW + 1200, &[])]);
        w.sync(true).unwrap();
        assert_eq!(w.meetings()[0].title, "Lunch [address]", "{t:?}");
    }
}

#[test]
fn a_blocked_copy_of_an_event_id_after_the_cap_still_keeps_the_event_out() {
    let w = world("dup-after-cap");
    let mut many: Vec<Value> = (0..100).map(|i| event(&format!("e{i}"), &format!("M{i}"), NOW + 600 + i, NOW + 1200 + i, &["dev@example.com"])).collect();
    many.push(event("e0", "Blocked copy", NOW + 600, NOW + 1200, &["pat@moe.gov.sg"]));
    w.answer(many);
    let out = w.sync(true).unwrap();
    assert!(matches!(out, Outcome::Done { kept: 99, dropped_address: 1, .. }), "{out:?}");
    assert!(w.meetings().iter().all(|m| m.title != "M0"));
}

#[test]
fn events_outside_the_next_two_days_are_not_kept_by_the_sync_or_the_store() {
    let w = world("window");
    w.answer(vec![
        event("far", "Next week", NOW + 3 * 86_400, NOW + 3 * 86_400 + 3600, &[]),
        event("edge", "Just past", NOW + 2 * 86_400, NOW + 2 * 86_400 + 3600, &[]),
        event("in", "Tomorrow", NOW + 86_400, NOW + 86_400 + 3600, &[]),
    ]);
    let out = w.sync(true).unwrap();
    assert!(matches!(out, Outcome::Done { kept: 1, left_out: 2, .. }), "{out:?}");
    assert_eq!(w.meetings()[0].title, "Tomorrow");
    // The store refuses them too, whoever calls it.
    let mut s = open_at(&w.dir);
    let ev = |id: &str, start: i64| companion_shell::store::CalendarEvent { id: id.into(), start, end: start + 3600, title: id.into(), people: vec![] };
    let kept = s.apply_calendar(&w.conn, &[ev("far", NOW + 5 * 86_400), ev("in", NOW + 600)], NOW).unwrap();
    assert_eq!(kept, 1);
    assert_eq!(s.calendar_meetings(NOW, NOW + 10 * 86_400).unwrap().len(), 1);
}
