//! Mail follow-ups: the shell's side of the sync (#174, decision 0017 sections 2, 3 and 5, TD 2E and 2I).
//! Prototype build only, and not compiled into a `no-keychain` build (it sits beside the relay).
//!
//! The background process reads mail, filters it, asks the model and says what it found. This side lets it
//! do three things and nothing else: send Google requests through the relay (which holds the token), ask
//! the gate for each model call, and hand back a result. The result is checked again here before anything
//! reaches the store: every field's shape and length, and the ids. What lands there is always a `proposed`
//! item with no action, a note on an item already followed, or nothing. A mail body never reaches the store.

use super::relay::Relay;
use super::GMAIL_SCOPE;
use crate::background::{Gate, Refused as GateRefusal};
use crate::rules::{Date, LocalZone, Zone};
use crate::service::{ModelRefusal, StdioService, SyncHost};
use crate::store::{FollowUp, Store, ThreadNote};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// An event-triggered sync is skipped if the connection synced less than this long ago (decision 0017
/// section 3). A manual refresh always runs.
pub const MIN_GAP_SECS: i64 = 300;
/// Threads one sync examines. The process clamps it again.
pub const THREADS_PER_RUN: u32 = 25;
/// The longest `what` and `quote` the shell keeps (TD 2E step 5).
const MAX_WHAT: usize = 120;
const MAX_QUOTE: usize = 200;
const MAX_NAME: usize = 80;
/// The time of day a follow-up's due date falls at, local time.
const DUE_MINUTE: u32 = 17 * 60;

/// Why a sync did not run or did not finish. Words only: never a message, an address or a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailError {
    /// No such connection, or it is off, paused, a work account or has no mail access. Nothing was sent.
    Off,
    /// Mail access was not granted at sign-in.
    NoMailAccess,
    /// A sync of this connection is already running.
    Busy,
    /// Confirming a preview that is not on screen.
    NoPreview,
    /// The hash key or the process could not be reached.
    Unavailable,
    /// The process answered with something that was not a result.
    BadReply,
    Store,
}

impl MailError {
    pub fn kind(self) -> &'static str {
        match self {
            MailError::Off => "off",
            MailError::NoMailAccess => "no_mail_access",
            MailError::Busy => "busy",
            MailError::NoPreview => "no_preview",
            MailError::Unavailable => "unavailable",
            MailError::BadReply => "bad_reply",
            MailError::Store => "store",
        }
    }
}

/// What a sync ended as, for the page. No address, no subject.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// The first batch, for the user to read before anything goes to a model. `texts` is exactly what would be
    /// sent, drawn from the process's memory and kept nowhere.
    Preview { texts: Vec<String>, kept: u64, dropped: Value },
    /// Too soon after the last sync, and not a manual one.
    Skipped,
    Done { created: usize, noted: usize, rejected: u64, dropped: Value, waiting: Option<Waiting> },
}

/// Why extraction stopped early.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// `stopped` (the switch), `capped` (today's calls are used) or `relay:<word>` (Google, or the sign-in).
    pub why: String,
    pub resumes_at: Option<i64>,
}

impl Outcome {
    pub fn to_json(&self) -> Value {
        match self {
            Outcome::Preview { texts, kept, dropped } => json!({ "status": "preview", "texts": texts, "kept": kept, "dropped": dropped }),
            Outcome::Skipped => json!({ "status": "skipped" }),
            Outcome::Done { created, noted, rejected, dropped, waiting } => json!({
                "status": "done", "created": created, "noted": noted, "rejected": rejected, "dropped": dropped,
                "waiting": waiting.as_ref().map(|w| json!({ "why": w.why, "resumes_at": w.resumes_at })),
            }),
        }
    }
}

/// The relay and the gate, as the process sees them.
pub struct Host<'a> {
    pub relay: &'a Relay,
    pub gate: &'a Gate,
    pub now: &'a (dyn Fn() -> i64 + Sync),
}

/// A host that also keeps the clock, which is all `sync` needs besides what the process may ask for.
pub trait MailHost: SyncHost {
    fn now(&self) -> i64;
}

impl MailHost for Host<'_> {
    fn now(&self) -> i64 {
        (self.now)()
    }
}

impl SyncHost for Host<'_> {
    fn line(&self, line: &Value) -> Value {
        self.relay.handle(line)
    }

    fn model_call(&self, during: &mut dyn FnMut(&dyn Fn() -> bool)) -> Result<(), ModelRefusal> {
        // `Gate::model_call` is the one place a background model call is made (#175, #312 item 4).
        self.gate.model_call((self.now)(), |stopped| during(stopped)).map_err(|r| match r {
            GateRefusal::Stopped => ModelRefusal { kind: "stopped", resumes_at: None },
            GateRefusal::Capped { resumes_at } => ModelRefusal { kind: "capped", resumes_at: Some(resumes_at) },
            GateRefusal::Store => ModelRefusal { kind: "store", resumes_at: None },
        })
    }
}

/// The host as the process sees it for one sync: a request that names another connection is refused, so a
/// process started for one account cannot read another's mail (a work account is off, but a second personal
/// account is not). Hash lines carry no connection and pass.
struct Bound<'a> {
    inner: &'a dyn MailHost,
    connection: &'a str,
    /// The user has confirmed the preview. Until then no model call starts, whatever the process asks (a second
    /// layer: the process already makes none before it).
    confirmed: bool,
}

impl SyncHost for Bound<'_> {
    fn line(&self, line: &Value) -> Value {
        match line.get("connection") {
            Some(Value::String(c)) if c != self.connection => json!({ "ok": false, "error": "refused", "part": "connection" }),
            // The mail process reads mail and nothing else. An account that also granted the calendar must not
            // let it read events: they carry no filter on this path and the process calls a model (#176).
            _ if line.get("connection").is_some() && line.get("host").and_then(Value::as_str) != Some(super::relay::GMAIL_HOST) => {
                json!({ "ok": false, "error": "refused", "part": "host" })
            }
            _ => {
                let reply = self.inner.line(line);
                // The process reads a line of at most 1,000,000 bytes and dies on a longer one, which would
                // stop every later sync on the same thread. A reply too big for that is refused as too large.
                if reply.to_string().len() > MAX_ANSWER_BYTES {
                    json!({ "ok": false, "error": "too_large" })
                } else {
                    reply
                }
            }
        }
    }

    fn model_call(&self, during: &mut dyn FnMut(&dyn Fn() -> bool)) -> Result<(), ModelRefusal> {
        if !self.confirmed {
            return Err(ModelRefusal { kind: "stopped", resumes_at: None });
        }
        self.inner.model_call(during)
    }
}

/// The most a reply may weigh once written as one line; the process refuses a line over 1,000,000 bytes.
const MAX_ANSWER_BYTES: usize = 900_000;

/// One sync at a time per connection, and the digests of the preview the user is looking at. Memory only.
static RUNNING: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static PREVIEWS: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);

struct InFlight(String);

impl InFlight {
    fn take(connection: &str) -> Result<InFlight, MailError> {
        let mut g = RUNNING.lock().map_err(|_| MailError::Unavailable)?;
        if !g.get_or_insert_with(HashSet::new).insert(connection.to_string()) {
            return Err(MailError::Busy);
        }
        Ok(InFlight(connection.to_string()))
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        if let Ok(mut g) = RUNNING.lock() {
            if let Some(set) = g.as_mut() {
                set.remove(&self.0);
            }
        }
    }
}

fn remember_preview(connection: &str, digests: Vec<String>) {
    if let Ok(mut g) = PREVIEWS.lock() {
        g.get_or_insert_with(HashMap::new).insert(connection.to_string(), digests);
    }
}

fn take_preview(connection: &str) -> Option<Vec<String>> {
    PREVIEWS.lock().ok()?.as_mut()?.remove(connection)
}

/// Forgets a preview on screen (the user closed it, or the connection went).
pub fn drop_preview(connection: &str) {
    take_preview(connection);
}

/// The start of the day the connection was made, local time: the read window (decision 0017 section 2).
pub fn window_start(connected_at: i64, zone: &dyn Zone) -> i64 {
    zone.at(zone.date_of(connected_at), 0)
}

/// The user's yes to the preview, then the first real sync, which sends only the text that was shown.
pub fn confirm(open: &dyn Fn() -> Result<Store, MailError>, service: &StdioService, host: &Host<'_>, connection: &str, zone: &dyn Zone) -> Result<Outcome, MailError> {
    confirm_with(open, service, host, connection, zone)
}

/// [`confirm`] over any host, for a test that records what passes.
pub fn confirm_with(open: &dyn Fn() -> Result<Store, MailError>, service: &StdioService, host: &dyn MailHost, connection: &str, zone: &dyn Zone) -> Result<Outcome, MailError> {
    // The slot comes first: a refresh in flight must fail the confirm with the preview still there to confirm.
    let held = InFlight::take(connection)?;
    let digests = take_preview(connection).ok_or(MailError::NoPreview)?;
    let mut store = open()?;
    store.gmail_confirm(connection).map_err(|_| MailError::Store)?;
    drop(store);
    run_held(held, open, service, host, connection, true, Some(digests), zone)
}

/// One sync of one connection. `manual` is the user's own refresh, which ignores the five-minute gap.
pub fn sync(open: &dyn Fn() -> Result<Store, MailError>, service: &StdioService, host: &Host<'_>, connection: &str, manual: bool, zone: &dyn Zone) -> Result<Outcome, MailError> {
    sync_with(open, service, host, connection, manual, zone)
}

/// [`sync`] over any host, for a test that records what passes.
pub fn sync_with(open: &dyn Fn() -> Result<Store, MailError>, service: &StdioService, host: &dyn MailHost, connection: &str, manual: bool, zone: &dyn Zone) -> Result<Outcome, MailError> {
    run(open, service, host, connection, manual, None, zone)
}

fn run(
    open: &dyn Fn() -> Result<Store, MailError>,
    service: &StdioService,
    host: &dyn MailHost,
    connection: &str,
    manual: bool,
    only_digests: Option<Vec<String>>,
    zone: &dyn Zone,
) -> Result<Outcome, MailError> {
    let held = InFlight::take(connection)?;
    run_held(held, open, service, host, connection, manual, only_digests, zone)
}

#[allow(clippy::too_many_arguments)]
fn run_held(
    _one_at_a_time: InFlight,
    open: &dyn Fn() -> Result<Store, MailError>,
    service: &StdioService,
    host: &dyn MailHost,
    connection: &str,
    manual: bool,
    only_digests: Option<Vec<String>>,
    zone: &dyn Zone,
) -> Result<Outcome, MailError> {
    let now = host.now();
    let (conn, state, threads, blocked) = {
        let store = open()?;
        // The work-off rule and the pause switch, read from the store itself (`Store::may_sync`).
        let conn = store.connection(connection).map_err(|_| MailError::Store)?.ok_or(MailError::Off)?;
        if !store.may_sync(connection) || conn.label != crate::store::Label::Personal {
            return Err(MailError::Off);
        }
        if !conn.scopes.split_whitespace().any(|s| s == GMAIL_SCOPE) {
            return Err(MailError::NoMailAccess);
        }
        let state = store.gmail_state(connection).map_err(|_| MailError::Store)?;
        let threads = store.gmail_threads(connection).map_err(|_| MailError::Store)?;
        let blocked = store.blocked_domains().map_err(|_| MailError::Store)?;
        (conn, state, threads, blocked)
    };
    if !manual && state.last_run.is_some_and(|t| now - t < MIN_GAP_SECS) {
        return Ok(Outcome::Skipped);
    }
    let since = window_start(conn.connected_at, zone);
    let after = state.cursor.unwrap_or(since).max(since);
    // The process gets a hash of the account's own address, never the address, so it can tell "you replied".
    let hashed = host.line(&json!({ "hash": [conn.address] }));
    if hashed.get("ok") != Some(&Value::Bool(true)) {
        return Err(MailError::Unavailable);
    }
    let self_hash = hashed.get("hashes").and_then(|h| h.get(0)).and_then(Value::as_str).map(str::to_string);
    let known: serde_json::Map<String, Value> = threads
        .into_iter()
        .map(|(thread, item, last_ms)| (thread, json!({ "item": item, "last_internal_ms": last_ms })))
        .collect();
    let params = json!({
        "connection": connection, "self_hash": self_hash, "since": since, "after": after, "user_domains": blocked,
        "confirmed": state.confirmed, "only_digests": only_digests, "threads": known, "limit": THREADS_PER_RUN,
    });
    let bound = Bound { inner: host, connection, confirmed: state.confirmed };
    let result = service.session("gmail_sync", &params, &bound).map_err(|_| MailError::Unavailable)?;
    let read = Read::from(&result, zone).ok_or(MailError::BadReply)?;
    if let Some(p) = read.preview {
        remember_preview(connection, p.digests);
        return Ok(Outcome::Preview { texts: p.texts, kept: p.kept, dropped: read.dropped });
    }
    let mut store = open()?;
    let applied = store.apply_gmail(connection, &read.follow_ups, &read.notes, read.cursor, now).map_err(|_| MailError::Store)?;
    let waiting = read.stopped.map(|why| Waiting { why, resumes_at: read.resumes_at });
    Ok(Outcome::Done { created: applied.created, noted: applied.noted, rejected: read.rejected, dropped: read.dropped, waiting })
}

// ---------------------------------------------------------------- reading the process's result

struct PreviewRead {
    texts: Vec<String>,
    digests: Vec<String>,
    kept: u64,
}

/// A result, checked. Anything that does not fit is left out, never repaired.
struct Read {
    preview: Option<PreviewRead>,
    follow_ups: Vec<FollowUp>,
    notes: Vec<ThreadNote>,
    cursor: Option<i64>,
    stopped: Option<String>,
    resumes_at: Option<i64>,
    rejected: u64,
    dropped: Value,
}

fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Text with control characters removed, trimmed, and not longer than `max` characters. None if nothing is left
/// or it is too long: a title is never cut to fit.
fn clean(s: &str, max: usize) -> Option<String> {
    let t: String = s.chars().filter(|c| !c.is_control()).collect();
    let t = t.trim().to_string();
    (!t.is_empty() && t.chars().count() <= max).then_some(t)
}

fn count(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

impl Read {
    fn from(v: &Value, zone: &dyn Zone) -> Option<Read> {
        let o = v.as_object()?;
        let counts = o.get("counts").cloned().unwrap_or(Value::Null);
        let dropped_in = o.get("preview").and_then(|p| p.get("dropped")).or_else(|| counts.get("dropped")).cloned().unwrap_or(Value::Null);
        let dropped = json!({
            "address": count(&dropped_in, "address"), "marking": count(&dropped_in, "marking"),
            "bulk": count(&dropped_in, "bulk"), "window": count(&dropped_in, "window"),
        });
        let rejected = count(&counts, "rejected");
        let stopped = o.get("stopped").and_then(Value::as_str).map(|s| s.chars().filter(|c| c.is_ascii_graphic()).take(40).collect::<String>());
        let resumes_at = o.get("resumes_at").and_then(Value::as_i64);
        let cursor = o.get("cursor").and_then(Value::as_i64).filter(|c| *c > 0);
        if let Some(p) = o.get("preview").filter(|p| !p.is_null()) {
            let cands = p.get("candidates")?.as_array()?;
            let mut texts = Vec::new();
            let mut digests = Vec::new();
            for c in cands.iter().take(5) {
                let digest = c.get("digest")?.as_str().filter(|d| hex64(d))?;
                texts.push(c.get("text")?.as_str()?.to_string());
                digests.push(digest.to_string());
            }
            return Some(Read { preview: Some(PreviewRead { texts, digests, kept: count(p, "kept") }), follow_ups: vec![], notes: vec![], cursor: None, stopped, resumes_at, rejected, dropped });
        }
        let mut follow_ups = Vec::new();
        let mut rejected = rejected;
        for p in o.get("proposals")?.as_array()? {
            match follow_up(p, zone) {
                Some(f) => follow_ups.push(f),
                None => rejected += 1,
            }
        }
        let mut notes = Vec::new();
        for n in o.get("notes")?.as_array()? {
            if let Some(n) = note(n) {
                notes.push(n);
            }
        }
        Some(Read { preview: None, follow_ups, notes, cursor, stopped, resumes_at, rejected, dropped })
    }
}

/// The wording of the line under a follow-up: who owes whom, and the words from the mail that say so.
fn why_line(owed_by: &str, name: Option<&str>, quote: &str) -> String {
    match (owed_by, name) {
        ("me", Some(n)) => format!("You owe {n}: \u{201c}{quote}\u{201d}"),
        ("me", None) => format!("You owe a reply: \u{201c}{quote}\u{201d}"),
        (_, Some(n)) => format!("{n} owes you: \u{201c}{quote}\u{201d}"),
        (_, None) => format!("Owed to you: \u{201c}{quote}\u{201d}"),
    }
}

/// Exactly the seven fixed fields, each of the right shape. Any other key, or any field out of shape, and the
/// proposal is dropped (TD 2E step 6, TD 2I).
fn follow_up(p: &Value, zone: &dyn Zone) -> Option<FollowUp> {
    let o = p.as_object()?;
    const KEYS: [&str; 9] = ["thread", "message", "what", "owed_by", "due", "quote", "from_name", "from_hash", "internal_ms"];
    if o.len() != KEYS.len() || !KEYS.iter().all(|k| o.contains_key(*k)) {
        return None;
    }
    let text = |k: &str| o.get(k).and_then(Value::as_str);
    let thread = text("thread").filter(|t| id_ok(t))?;
    let message = text("message").filter(|t| id_ok(t))?;
    let what = clean(text("what")?, MAX_WHAT)?;
    let quote = clean(text("quote")?, MAX_QUOTE)?;
    let owed_by = text("owed_by").filter(|w| matches!(*w, "me" | "them"))?;
    let due_at = match o.get("due")? {
        Value::Null => None,
        Value::String(d) => Some(zone.at(Date::parse(d)?, DUE_MINUTE)),
        _ => return None,
    };
    let name = match o.get("from_name")? {
        Value::Null => None,
        Value::String(n) => clean(n, MAX_NAME),
        _ => return None,
    };
    let from_hash = match o.get("from_hash")? {
        Value::Null => None,
        Value::String(h) if hex64(h) => Some(h.clone()),
        _ => return None,
    };
    let internal_ms = o.get("internal_ms")?.as_i64().filter(|t| *t > 0)?;
    let external = json!({ "owed_by": owed_by, "from": name, "from_hash": from_hash, "thread": thread, "message": message }).to_string();
    Some(FollowUp { thread: thread.into(), message: message.into(), title: what, why: why_line(owed_by, name.as_deref(), &quote), due_at, external, internal_ms })
}

fn note(n: &Value) -> Option<ThreadNote> {
    let o = n.as_object()?;
    if o.len() != 4 {
        return None;
    }
    let item = o.get("item")?.as_i64().filter(|i| *i > 0)?;
    let message = o.get("message")?.as_str().filter(|m| id_ok(m))?;
    let text = match o.get("who")?.as_str()? {
        "you" => "You replied. Is this done?",
        "them" => "They replied.",
        _ => return None,
    };
    let internal_ms = o.get("internal_ms")?.as_i64().filter(|t| *t > 0)?;
    Some(ThreadNote { item, message: message.into(), text: text.into(), internal_ms })
}

/// The local zone, for the app.
pub fn local() -> LocalZone {
    LocalZone
}

#[cfg(test)]
mod bound_tests {
    use super::*;

    struct Big(usize);
    impl SyncHost for Big {
        fn line(&self, _: &Value) -> Value {
            json!({ "ok": true, "status": 200, "body": "x".repeat(self.0) })
        }
        fn model_call(&self, _: &mut dyn FnMut(&dyn Fn() -> bool)) -> Result<(), ModelRefusal> {
            Err(ModelRefusal { kind: "stopped", resumes_at: None })
        }
    }
    impl MailHost for Big {
        fn now(&self) -> i64 {
            0
        }
    }

    #[test]
    fn a_reply_too_big_for_one_line_becomes_too_large_and_a_small_one_passes() {
        let line = json!({ "connection": "c1", "method": "GET", "host": "gmail.googleapis.com" });
        let big = Big(MAX_ANSWER_BYTES + 1);
        let b = Bound { inner: &big, connection: "c1", confirmed: true };
        assert_eq!(b.line(&line), json!({ "ok": false, "error": "too_large" }));
        let small = Big(100);
        let b = Bound { inner: &small, connection: "c1", confirmed: true };
        assert_eq!(b.line(&line)["ok"], json!(true));
    }

    #[test]
    fn the_mail_process_cannot_read_the_calendar_or_tasks_through_its_own_connection() {
        let any = Big(10);
        let b = Bound { inner: &any, connection: "c1", confirmed: true };
        for host in ["www.googleapis.com", "tasks.googleapis.com", "oauth2.googleapis.com", "example.com"] {
            let line = json!({ "connection": "c1", "method": "GET", "host": host, "path": "calendar/v3/calendars/primary/events" });
            assert_eq!(b.line(&line), json!({ "ok": false, "error": "refused", "part": "host" }), "{host}");
        }
        // A request with no host is the relay's to refuse as a bad shape; it is not passed as a mail request.
        assert_eq!(b.line(&json!({ "connection": "c1", "method": "GET" }))["ok"], json!(false));
        // Hash lines carry no connection and pass.
        assert_eq!(b.line(&json!({ "hash": ["ana@example.com"] }))["ok"], json!(true));
    }
}
