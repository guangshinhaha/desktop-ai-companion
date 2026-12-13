//! Meeting notes: the shell's side of the sync (#262, decision 0023, decision 0017 sections 1, 2, 3 and 6, TD 2E
//! and 2I). Prototype build only. It holds no token and no key, so it is also in the `no-keychain` build (made-up
//! data only, decision 0016); the officer build has none of it.
//!
//! A meeting-notes source is one more place that raises `proposed` items, like mail. The background process
//! reads notes, filters them, asks the model and says what it found. This side lets it do three things and
//! nothing else: list notes and read one (from a `NotesSource`), ask the gate for each model call, and hand back
//! a result. The result is checked again here before anything reaches the store: every field's shape and length.
//! What lands there is always a `proposed` item with no action, or nothing. A note's body never reaches the
//! store: only the model's short `what`, the quote that proves it, and the note's title and date.
//!
//! The only source built is made-up notes. A real one (Granola's API key route) is a later adapter behind
//! `NotesSource` (decision 0023); real use waits for the officer-version checks and #195.

use super::{blocked, new_connection_id};
use crate::background::{Gate, Refused as GateRefusal};
use crate::rules::{Date, Zone};
use crate::service::{ModelRefusal, StdioService, SyncHost};
use crate::store::{Label, NoteTodo, Store};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Mutex;

/// The start of the day the connection was made, local time: the read window (decision 0017 section 2).
fn window_start(connected_at: i64, zone: &dyn Zone) -> i64 {
    zone.at(zone.date_of(connected_at), 0)
}

/// An event-triggered sync is skipped if the connection synced less than this long ago (decision 0017
/// section 3). A manual refresh always runs.
pub const MIN_GAP_SECS: i64 = 300;
/// Notes one sync examines. The process clamps it again.
pub const NOTES_PER_RUN: u32 = 25;
const MAX_WHAT: usize = 120;
const MAX_QUOTE: usize = 200;
const MAX_NAME: usize = 80;
const MAX_TITLE: usize = 80;
/// The time of day a due date falls at, local time, as for mail (#174).
const DUE_MINUTE: u32 = 17 * 60;
/// The most a reply may weigh once written as one line; the process refuses a line over 1,000,000 bytes.
const MAX_ANSWER_BYTES: usize = 900_000;
const MAX_HEADS: usize = 500;
/// The scope word of a notes connection (read-only).
pub const NOTES_SCOPE: &str = "notes.read";

// ---------------------------------------------------------------- connecting

/// Why a source was not connected. Words only: never an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectError {
    /// Labelled work. Work accounts stay off (CLAUDE.md, TD 2E).
    WorkAccount,
    /// The address is under `gov.sg`, `edu.sg` or the user's blocked list.
    Blocked,
    BadAddress,
    AlreadyConnected,
    Store,
}

impl ConnectError {
    pub fn kind(self) -> &'static str {
        match self {
            ConnectError::WorkAccount => "work_account",
            ConnectError::Blocked => "blocked_domain",
            ConnectError::BadAddress => "bad_address",
            ConnectError::AlreadyConnected => "already_connected",
            ConnectError::Store => "store",
        }
    }
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ConnectError::WorkAccount => "Meeting notes from a work account are not allowed here. Work accounts stay off.",
            ConnectError::Blocked => "That account is not allowed here: its address is a work or school address.",
            ConnectError::BadAddress => "Type your own email address.",
            ConnectError::AlreadyConnected => "Already connected.",
            ConnectError::Store => "The source could not be saved.",
        })
    }
}

/// Connects a notes source for `address`, the user's own. A work label, or an address the work-mail filter
/// would block, is refused with a record and nothing stored (decision 0017 section 2). Returns the connection id.
pub fn connect(store: &mut Store, address: &str, label: Label, now: i64) -> Result<String, ConnectError> {
    if label == Label::Work {
        store.record_refusal("notes", "work_account", now).map_err(|_| ConnectError::Store)?;
        return Err(ConnectError::WorkAccount);
    }
    let address = address.trim().to_lowercase();
    if address.len() > 254 || address.matches('@').count() != 1 || address.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(ConnectError::BadAddress);
    }
    let user_list = store.blocked_domains().map_err(|_| ConnectError::Store)?;
    if blocked(&address, &user_list) {
        store.record_refusal("notes", "blocked_domain", now).map_err(|_| ConnectError::Store)?;
        return Err(ConnectError::Blocked);
    }
    if store.connection_exists("notes", &address).map_err(|_| ConnectError::Store)? {
        return Err(ConnectError::AlreadyConnected);
    }
    let id = new_connection_id().map_err(|_| ConnectError::Store)?;
    store.add_connection(&id, "notes", &address, Label::Personal, NOTES_SCOPE, now).map_err(|_| ConnectError::Store)?;
    Ok(id)
}

/// Disconnects a notes source and deletes every item derived from it. Returns how many items it blanked.
pub fn disconnect(store: &mut Store, id: &str, now: i64) -> Result<usize, ConnectError> {
    let c = store.connection(id).map_err(|_| ConnectError::Store)?.ok_or(ConnectError::Store)?;
    if c.provider != "notes" {
        return Err(ConnectError::Store);
    }
    drop_preview(id);
    store.remove_connection(id, false, now).map_err(|_| ConnectError::Store)
}

// ---------------------------------------------------------------- the source

/// What a list says about a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteHead {
    pub id: String,
    pub at_ms: i64,
}

/// One note, as a source hands it over. It lives in memory for one sync and is never stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceNote {
    pub id: String,
    pub title: String,
    pub at_ms: i64,
    /// Name and address of each attendee. The address filter reads them; nothing keeps them.
    pub attendees: Vec<(String, String)>,
    pub text: String,
}

/// Where notes come from. The word returned on a failure is a closed one (`off`, `failed`, `not_found`).
pub trait NotesSource: Send + Sync {
    fn list(&self, after_ms: i64) -> Result<Vec<NoteHead>, &'static str>;
    fn get(&self, id: &str) -> Result<SourceNote, &'static str>;
}

/// The one source built: made-up notes, dated a few hours before `now`. Two of them are meant to be dropped by
/// the filters, so the preview shows what the filters do.
pub struct MadeUpNotes {
    now_ms: i64,
}

impl MadeUpNotes {
    pub fn new(now_secs: i64) -> MadeUpNotes {
        MadeUpNotes { now_ms: now_secs * 1000 }
    }

    fn all(&self) -> Vec<SourceNote> {
        let h = |hours: i64| self.now_ms - hours * 3_600_000;
        let who = |n: &str, e: &str| (n.to_string(), e.to_string());
        vec![
            SourceNote {
                id: "made-1".into(),
                title: "Planning".into(),
                at_ms: h(4),
                attendees: vec![who("Priya Nair", "priya@example.com"), who("Ana Tan", "ana@example.com")],
                text: "Priya will send the revised budget by 18 Dec 2026. Ana to book the room for the retro. We agreed the draft needs one more read.".into(),
            },
            SourceNote {
                id: "made-2".into(),
                title: "Weekly sync".into(),
                at_ms: h(3),
                attendees: vec![who("Ben Lee", "ben@example.net"), who("Ana Tan", "ana@example.com")],
                text: "Ben will confirm the venue next week. Ana to send the agenda before the offsite.".into(),
            },
            SourceNote {
                id: "made-3".into(),
                title: "Agency check-in".into(),
                at_ms: h(2),
                attendees: vec![who("Lee", "lee@agency.gov.sg"), who("Ana Tan", "ana@example.com")],
                text: "Lee will share the figures on Monday.".into(),
            },
            SourceNote {
                id: "made-4".into(),
                title: "Offsite".into(),
                at_ms: h(1),
                attendees: vec![who("Cy Ong", "cy@example.org")],
                text: "These plans are Restricted. Cy will book the coach.".into(),
            },
        ]
    }
}

impl NotesSource for MadeUpNotes {
    fn list(&self, after_ms: i64) -> Result<Vec<NoteHead>, &'static str> {
        Ok(self.all().into_iter().filter(|n| n.at_ms >= after_ms).map(|n| NoteHead { id: n.id, at_ms: n.at_ms }).collect())
    }

    fn get(&self, id: &str) -> Result<SourceNote, &'static str> {
        self.all().into_iter().find(|n| n.id == id).ok_or("not_found")
    }
}

// ---------------------------------------------------------------- errors and outcomes

/// Why a sync did not run or did not finish. Words only: never a note, an address or a title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotesError {
    /// No such connection, or it is off, paused, a work account, or not a notes source. Nothing was read.
    Off,
    Busy,
    NoPreview,
    Unavailable,
    BadReply,
    Store,
}

impl NotesError {
    pub fn kind(self) -> &'static str {
        match self {
            NotesError::Off => "off",
            NotesError::Busy => "busy",
            NotesError::NoPreview => "no_preview",
            NotesError::Unavailable => "unavailable",
            NotesError::BadReply => "bad_reply",
            NotesError::Store => "store",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// `stopped` (the switch), `capped` (today's calls are used) or `source:<word>`.
    pub why: String,
    pub resumes_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// The first batch, for the user to read before anything goes to a model. `texts` is exactly what would be
    /// sent, drawn from the process's memory and kept nowhere.
    Preview { texts: Vec<String>, kept: u64, dropped: Value },
    Skipped,
    Done { created: usize, rejected: u64, dropped: Value, waiting: Option<Waiting> },
}

impl Outcome {
    pub fn to_json(&self) -> Value {
        match self {
            Outcome::Preview { texts, kept, dropped } => json!({ "status": "preview", "texts": texts, "kept": kept, "dropped": dropped }),
            Outcome::Skipped => json!({ "status": "skipped" }),
            Outcome::Done { created, rejected, dropped, waiting } => json!({
                "status": "done", "created": created, "rejected": rejected, "dropped": dropped,
                "waiting": waiting.as_ref().map(|w| json!({ "why": w.why, "resumes_at": w.resumes_at })),
            }),
        }
    }
}

// ---------------------------------------------------------------- the host

/// The source and the gate, as the process sees them for one sync. The process may list notes, read one note,
/// and ask for a model slot: any other line, or a line that names another connection, is refused.
pub struct NotesHost<'a> {
    pub source: &'a dyn NotesSource,
    pub gate: &'a Gate,
    pub open: &'a dyn Fn() -> Result<Store, NotesError>,
    pub connection: &'a str,
    /// The user has confirmed the preview. Until then no model call starts, whatever the process asks (a second
    /// layer: the process already makes none before it).
    pub confirmed: bool,
    pub now: &'a (dyn Fn() -> i64 + Sync),
}

fn refused(part: &str) -> Value {
    json!({ "ok": false, "error": "refused", "part": part })
}

impl SyncHost for NotesHost<'_> {
    fn line(&self, line: &Value) -> Value {
        let Some(o) = line.as_object() else { return refused("shape") };
        if o.get("connection").and_then(Value::as_str) != Some(self.connection) {
            return refused("connection");
        }
        // The work-off rule and the pause switch, read from the store itself, on every request.
        if !self.open().map(|s| s.may_sync(self.connection)).unwrap_or(false) {
            return json!({ "ok": false, "error": "off" });
        }
        let reply = match (o.get("notes").and_then(Value::as_str), o.len()) {
            (Some("list"), 3) => {
                let Some(after) = o.get("after_ms").and_then(Value::as_i64).filter(|a| *a >= 0) else { return refused("shape") };
                match self.source.list(after) {
                    Ok(heads) => json!({ "ok": true, "notes": heads.iter().take(MAX_HEADS).map(|h| json!({ "id": h.id, "at": h.at_ms })).collect::<Vec<_>>() }),
                    Err(w) => json!({ "ok": false, "error": w }),
                }
            }
            (Some("get"), 3) => {
                let Some(id) = o.get("id").and_then(Value::as_str).filter(|i| id_ok(i)) else { return refused("shape") };
                match self.source.get(id) {
                    Ok(n) => json!({ "ok": true, "note": {
                        "id": n.id, "title": n.title, "at": n.at_ms, "text": n.text,
                        "attendees": n.attendees.iter().map(|(name, email)| json!({ "name": name, "email": email })).collect::<Vec<_>>(),
                    } }),
                    Err(w) => json!({ "ok": false, "error": w }),
                }
            }
            _ => return refused("method"),
        };
        // A reply too big for one line is refused as too large, so it cannot stop every later sync.
        if reply.to_string().len() > MAX_ANSWER_BYTES {
            json!({ "ok": false, "error": "too_large" })
        } else {
            reply
        }
    }

    fn model_call(&self, during: &mut dyn FnMut(&dyn Fn() -> bool)) -> Result<(), ModelRefusal> {
        if !self.confirmed {
            return Err(ModelRefusal { kind: "stopped", resumes_at: None });
        }
        // `Gate::model_call` is the one place a background model call is made (#175, #312 item 4).
        self.gate.model_call((self.now)(), |stopped| during(stopped)).map_err(|r| match r {
            GateRefusal::Stopped => ModelRefusal { kind: "stopped", resumes_at: None },
            GateRefusal::Capped { resumes_at } => ModelRefusal { kind: "capped", resumes_at: Some(resumes_at) },
            GateRefusal::Store => ModelRefusal { kind: "store", resumes_at: None },
        })
    }
}

impl NotesHost<'_> {
    fn open(&self) -> Result<Store, NotesError> {
        (self.open)()
    }
}

// ---------------------------------------------------------------- one sync at a time, and the preview

static RUNNING: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static PREVIEWS: Mutex<Option<HashMap<String, Vec<String>>>> = Mutex::new(None);

struct InFlight(String);

impl InFlight {
    fn take(connection: &str) -> Result<InFlight, NotesError> {
        let mut g = RUNNING.lock().map_err(|_| NotesError::Unavailable)?;
        if !g.get_or_insert_with(HashSet::new).insert(connection.to_string()) {
            return Err(NotesError::Busy);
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

// ---------------------------------------------------------------- the run

/// The user's yes to the preview, then the first real sync, which sends only the text that was shown.
pub fn confirm(open: &dyn Fn() -> Result<Store, NotesError>, service: &StdioService, source: &dyn NotesSource, gate: &Gate, now: &(dyn Fn() -> i64 + Sync), connection: &str, zone: &dyn Zone) -> Result<Outcome, NotesError> {
    // The slot comes first: a refresh in flight must fail the confirm with the preview still there to confirm.
    let held = InFlight::take(connection)?;
    let digests = take_preview(connection).ok_or(NotesError::NoPreview)?;
    let mut store = open()?;
    store.notes_confirm(connection).map_err(|_| NotesError::Store)?;
    drop(store);
    run_held(held, open, service, source, gate, now, connection, true, Some(digests), zone)
}

/// One sync of one connection. `manual` is the user's own refresh, which ignores the five-minute gap.
pub fn sync(open: &dyn Fn() -> Result<Store, NotesError>, service: &StdioService, source: &dyn NotesSource, gate: &Gate, now: &(dyn Fn() -> i64 + Sync), connection: &str, manual: bool, zone: &dyn Zone) -> Result<Outcome, NotesError> {
    let held = InFlight::take(connection)?;
    run_held(held, open, service, source, gate, now, connection, manual, None, zone)
}

#[allow(clippy::too_many_arguments)]
fn run_held(
    _one_at_a_time: InFlight,
    open: &dyn Fn() -> Result<Store, NotesError>,
    service: &StdioService,
    source: &dyn NotesSource,
    gate: &Gate,
    clock: &(dyn Fn() -> i64 + Sync),
    connection: &str,
    manual: bool,
    only_digests: Option<Vec<String>>,
    zone: &dyn Zone,
) -> Result<Outcome, NotesError> {
    let now = clock();
    let (conn, state, seen, blocked_domains) = {
        let store = open()?;
        let conn = store.connection(connection).map_err(|_| NotesError::Store)?.ok_or(NotesError::Off)?;
        if conn.provider != "notes" || !store.may_sync(connection) || conn.label != Label::Personal {
            return Err(NotesError::Off);
        }
        let state = store.notes_state(connection).map_err(|_| NotesError::Store)?;
        let seen = store.notes_seen(connection).map_err(|_| NotesError::Store)?;
        let blocked_domains = store.blocked_domains().map_err(|_| NotesError::Store)?;
        (conn, state, seen, blocked_domains)
    };
    if !manual && state.last_run.is_some_and(|t| now - t < MIN_GAP_SECS) {
        return Ok(Outcome::Skipped);
    }
    let since = window_start(conn.connected_at, zone);
    let after_ms = state.cursor_ms.unwrap_or(since * 1000).max(since * 1000);
    let known: serde_json::Map<String, Value> = seen.into_iter().map(|(note, at)| (note, json!(at))).collect();
    let params = json!({
        "connection": connection, "since": since, "after": after_ms / 1000, "user_domains": blocked_domains,
        "confirmed": state.confirmed, "only_digests": only_digests, "known": known, "limit": NOTES_PER_RUN,
    });
    let host = NotesHost { source, gate, open, connection, confirmed: state.confirmed, now: clock };
    let result = service.session("notes_sync", &params, &host).map_err(|_| NotesError::Unavailable)?;
    let read = Read::from(&result, zone).ok_or(NotesError::BadReply)?;
    if let Some(p) = read.preview {
        remember_preview(connection, p.digests);
        return Ok(Outcome::Preview { texts: p.texts, kept: p.kept, dropped: read.dropped });
    }
    let mut store = open()?;
    let applied = store.apply_notes(connection, &read.todos, &read.seen, read.cursor_ms, now).map_err(|_| NotesError::Store)?;
    let waiting = read.stopped.map(|why| Waiting { why, resumes_at: read.resumes_at });
    Ok(Outcome::Done { created: applied.created, rejected: read.rejected, dropped: read.dropped, waiting })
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
    todos: Vec<NoteTodo>,
    seen: Vec<(String, i64)>,
    cursor_ms: Option<i64>,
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

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "3 Dec", the note's day in local time.
fn day_label(at_ms: i64, zone: &dyn Zone) -> String {
    let d = zone.date_of(at_ms / 1000);
    format!("{} {}", d.d, MONTHS[(d.m.clamp(1, 12) - 1) as usize])
}

impl Read {
    fn from(v: &Value, zone: &dyn Zone) -> Option<Read> {
        let o = v.as_object()?;
        let counts = o.get("counts").cloned().unwrap_or(Value::Null);
        let dropped_in = o.get("preview").and_then(|p| p.get("dropped")).or_else(|| counts.get("dropped")).cloned().unwrap_or(Value::Null);
        let dropped = json!({ "address": count(&dropped_in, "address"), "marking": count(&dropped_in, "marking"), "window": count(&dropped_in, "window") });
        let rejected = count(&counts, "rejected");
        let stopped = o.get("stopped").and_then(Value::as_str).map(|s| s.chars().filter(|c| c.is_ascii_graphic()).take(40).collect::<String>());
        let resumes_at = o.get("resumes_at").and_then(Value::as_i64);
        let cursor_ms = o.get("cursor_ms").and_then(Value::as_i64).filter(|c| *c > 0);
        if let Some(p) = o.get("preview").filter(|p| !p.is_null()) {
            let mut texts = Vec::new();
            let mut digests = Vec::new();
            for c in p.get("candidates")?.as_array()?.iter().take(5) {
                digests.push(c.get("digest")?.as_str().filter(|d| hex64(d))?.to_string());
                texts.push(c.get("text")?.as_str()?.to_string());
            }
            return Some(Read { preview: Some(PreviewRead { texts, digests, kept: count(p, "kept") }), todos: vec![], seen: vec![], cursor_ms: None, stopped, resumes_at, rejected, dropped });
        }
        let mut sources: HashMap<String, (String, i64)> = HashMap::new();
        for s in o.get("sources")?.as_array()? {
            let so = s.as_object()?;
            if so.len() != 3 {
                return None;
            }
            let note = so.get("note")?.as_str().filter(|n| id_ok(n))?;
            let title = clean(so.get("title")?.as_str()?, MAX_TITLE);
            let at = so.get("at")?.as_i64().filter(|t| *t > 0)?;
            if let Some(t) = title {
                sources.insert(note.to_string(), (t, at));
            }
        }
        let mut rejected = rejected;
        let mut todos = Vec::new();
        for p in o.get("proposals")?.as_array()? {
            match todo(p, &sources, zone) {
                Some(t) => todos.push(t),
                None => rejected += 1,
            }
        }
        let mut seen = Vec::new();
        for s in o.get("seen")?.as_array()?.iter().take(100) {
            let so = s.as_object()?;
            let note = so.get("note")?.as_str().filter(|n| id_ok(n))?;
            let at = so.get("at")?.as_i64().filter(|t| *t > 0)?;
            seen.push((note.to_string(), at));
        }
        Some(Read { preview: None, todos, seen, cursor_ms, stopped, resumes_at, rejected, dropped })
    }
}

/// Exactly the six fixed fields, each of the right shape, from a note the result names as a source. Any other
/// key, or any field out of shape, and the proposal is dropped (TD 2E step 6, TD 2I).
fn todo(p: &Value, sources: &HashMap<String, (String, i64)>, zone: &dyn Zone) -> Option<NoteTodo> {
    let o = p.as_object()?;
    const KEYS: [&str; 6] = ["note", "what", "owed_by", "who", "due", "quote"];
    if o.len() != KEYS.len() || !KEYS.iter().all(|k| o.contains_key(*k)) {
        return None;
    }
    let text = |k: &str| o.get(k).and_then(Value::as_str);
    let note = text("note").filter(|t| id_ok(t))?;
    let (title, at_ms) = sources.get(note)?;
    let what = clean(text("what")?, MAX_WHAT)?;
    let quote = clean(text("quote")?, MAX_QUOTE)?;
    let mine = match text("owed_by")? {
        "me" => true,
        "them" => false,
        _ => return None,
    };
    let who = match o.get("who")? {
        Value::Null => None,
        Value::String(n) => Some(clean(n, MAX_NAME)?),
        _ => return None,
    };
    if mine && who.is_some() {
        return None;
    }
    let due_at = match o.get("due")? {
        Value::Null => None,
        Value::String(d) => Some(zone.at(Date::parse(d)?, DUE_MINUTE)),
        _ => return None,
    };
    let source = format!("from the {} {} note", day_label(*at_ms, zone), title);
    let why = match (mine, who.as_deref()) {
        (true, _) => format!("You to do, {source}: \u{201c}{quote}\u{201d}"),
        (false, Some(n)) => format!("{n} owes you, {source}: \u{201c}{quote}\u{201d}"),
        (false, None) => format!("Owed to you, {source}: \u{201c}{quote}\u{201d}"),
    };
    let external = json!({ "note": note, "owed_by": if mine { "me" } else { "them" }, "who": who }).to_string();
    Some(NoteTodo { note: note.into(), title: what, why, due_at, mine, external })
}
