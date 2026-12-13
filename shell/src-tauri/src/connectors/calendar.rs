//! The calendar sync (#176, decision 0017 sections 1, 2, 3 and 5, TD 2E). Prototype build only, and not
//! compiled into a `no-keychain` build (it sits beside the relay).
//!
//! It reads the primary calendar for the next two days through the relay and keeps each meeting's id, start,
//! end, title and the keyed hashes of the other attendees. It makes no model call and has no path to one: this
//! module does not name the gate, the service or any model adapter, and a test checks that. It runs in the
//! shell, so no process boundary carries an address: the addresses are hashed here, by the relay's key, and
//! only the hashes are stored. A meeting that any organizer, creator or attendee address would be blocked for
//! (the `gov.sg` and `edu.sg` suffixes and the user's own list) is dropped whole and not stored at all.
//! Nothing here writes to Google: the relay allows a GET on the events and nothing else for this scope.

use super::relay::Relay;
use super::{blocked, CALENDAR_SCOPE};
use crate::rules::Date;
use crate::store::{CalendarEvent, Store, CALENDAR_MAX_EVENTS, CALENDAR_MAX_PEOPLE, CALENDAR_WINDOW_SECS};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

/// An event-triggered sync is skipped if the connection synced less than this long ago (decision 0017
/// section 3). A manual refresh always runs.
pub const MIN_GAP_SECS: i64 = 300;
/// Pages of events one sync reads. A fuller calendar is cut off and the sync says so.
const MAX_PAGES: usize = 3;
const PAGE_SIZE: usize = 100;
const MAX_TITLE: usize = 200;
/// The only parts of an event Google is asked to send. Its description, place, conference link and attendee
/// names are never requested, so they never leave Google's side.
const FIELDS: &str = "nextPageToken,items(id,status,summary,start(dateTime),end(dateTime),organizer(email),creator(email),attendees(email,self))";

/// Why a sync did not run or did not finish. Words only: never a title, an address or a token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarError {
    /// No such connection, or it is off, paused or a work account. Nothing was sent.
    Off,
    /// Calendar access was not granted at sign-in.
    NoCalendarAccess,
    /// A sync of this connection is already running.
    Busy,
    /// Google, the sign-in or the hash key could not be reached, or answered with something unreadable.
    Unavailable,
    Store,
}

impl CalendarError {
    pub fn kind(self) -> &'static str {
        match self {
            CalendarError::Off => "off",
            CalendarError::NoCalendarAccess => "no_calendar_access",
            CalendarError::Busy => "busy",
            CalendarError::Unavailable => "unavailable",
            CalendarError::Store => "store",
        }
    }
}

/// What a sync ended as, for the page. No title, no address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Too soon after the last sync, and not a manual one.
    Skipped,
    Done {
        kept: usize,
        /// Meetings dropped because someone on them has a blocked address.
        dropped_address: usize,
        /// All-day and cancelled events, which are not meetings.
        left_out: usize,
        /// The calendar had more than this sync reads.
        cut_off: bool,
    },
}

impl Outcome {
    pub fn to_json(&self) -> Value {
        match self {
            Outcome::Skipped => json!({ "status": "skipped" }),
            Outcome::Done { kept, dropped_address, left_out, cut_off } => json!({
                "status": "done", "kept": kept, "dropped_address": dropped_address, "left_out": left_out, "cut_off": cut_off,
            }),
        }
    }
}

/// The relay and the clock, as the sync sees them. There is no model and no gate here.
pub trait CalendarHost {
    /// One relay line: a Google request or `{hash: [...]}`.
    fn line(&self, line: &Value) -> Value;
    fn now(&self) -> i64;
}

pub struct Host<'a> {
    pub relay: &'a Relay,
    pub now: &'a (dyn Fn() -> i64 + Sync),
}

impl CalendarHost for Host<'_> {
    fn line(&self, line: &Value) -> Value {
        self.relay.handle(line)
    }

    fn now(&self) -> i64 {
        (self.now)()
    }
}

/// One sync at a time per connection. Memory only.
static RUNNING: Mutex<Option<HashSet<String>>> = Mutex::new(None);

struct InFlight(String);

impl InFlight {
    fn take(connection: &str) -> Result<InFlight, CalendarError> {
        let mut g = RUNNING.lock().map_err(|_| CalendarError::Unavailable)?;
        if !g.get_or_insert_with(HashSet::new).insert(connection.to_string()) {
            return Err(CalendarError::Busy);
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

/// `YYYY-MM-DDTHH:MM:SSZ` for an epoch second, which is the form Google's `timeMin` and `timeMax` take.
pub fn rfc3339_utc(t: i64) -> String {
    let d = Date::from_days(t.div_euclid(86_400));
    let s = t.rem_euclid(86_400);
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z", d.y, d.m, d.d, s / 3600, s % 3600 / 60, s % 60)
}

fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Text with control characters removed and trimmed. None if nothing is left. Cut at `max` characters.
fn clean(s: &str, max: usize) -> Option<String> {
    let t: String = s.chars().filter(|c| !c.is_control()).collect();
    let t = t.trim();
    (!t.is_empty()).then(|| t.chars().take(max).collect())
}

/// The most a meeting may last. Longer ones (a year-long block, a bad end time) are not meetings.
const MAX_LENGTH_SECS: i64 = 7 * 86_400;

/// A title as it is scanned and kept: control characters and invisible format characters (zero-width, soft
/// hyphen, direction marks) removed first, so `pat<newline>@moe.gov.sg` reads as one address, and the full-width
/// forms (U+FF01 to U+FF5E, the small commercial at U+FE6B) mapped to ASCII, as NFKC would. The scan and the
/// stored text both come from this, so nothing the scan cannot see is kept.
pub(super) fn fold(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0),
            '\u{FE6B}' => Some('@'),
            '\u{00AD}' | '\u{034F}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}' => None,
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// The addresses an event names: organizer, creator and every attendee.
fn addresses_of(o: &serde_json::Map<String, Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for who in ["organizer", "creator"] {
        if let Some(a) = o.get(who).and_then(|w| w.get("email")).and_then(Value::as_str) {
            out.push(a.to_string());
        }
    }
    for a in o.get("attendees").and_then(Value::as_array).into_iter().flatten() {
        if let Some(a) = a.get("email").and_then(Value::as_str) {
            out.push(a.to_string());
        }
    }
    out
}

/// What a title holds that looks like an address: each whitespace or bracket separated piece with an `@`
/// that has text on both sides. A title is typed by whoever made the invite, so it can carry anything.
pub(super) fn address_like(title: &str) -> Vec<&str> {
    title
        .split(|c: char| c.is_whitespace() || "<>()[],;:\"'".contains(c))
        .filter(|t| t.split_once('@').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty()))
        .collect()
}

/// One sync of one connection. `manual` is the user's own refresh, which ignores the five-minute gap.
pub fn sync(open: &dyn Fn() -> Result<Store, CalendarError>, host: &dyn CalendarHost, connection: &str, manual: bool) -> Result<Outcome, CalendarError> {
    let _one_at_a_time = InFlight::take(connection)?;
    let now = host.now();
    let (address, user_list, last) = {
        let store = open()?;
        // The work-off rule and the pause switch, read from the store itself (`Store::may_sync`).
        let conn = store.connection(connection).map_err(|_| CalendarError::Store)?.ok_or(CalendarError::Off)?;
        if !store.may_sync(connection) || conn.label != crate::store::Label::Personal {
            return Err(CalendarError::Off);
        }
        if !conn.scopes.split_whitespace().any(|s| s == CALENDAR_SCOPE) {
            return Err(CalendarError::NoCalendarAccess);
        }
        let last = store.calendar_last_run(connection).map_err(|_| CalendarError::Store)?;
        (conn.address, store.blocked_domains().map_err(|_| CalendarError::Store)?, last)
    };
    if !manual && last.is_some_and(|t| now - t < MIN_GAP_SECS) {
        return Ok(Outcome::Skipped);
    }

    // Read the pages. A reply that is not a 200 with a JSON body ends the sync with nothing changed, so a
    // failed read never empties the meetings already kept.
    let mut raw: Vec<Value> = Vec::new();
    let mut page_token: Option<String> = None;
    let mut cut_off = false;
    for page in 0..MAX_PAGES {
        let mut query = vec![
            ["timeMin".to_string(), rfc3339_utc(now)],
            ["timeMax".to_string(), rfc3339_utc(now + CALENDAR_WINDOW_SECS)],
            ["singleEvents".to_string(), "true".to_string()],
            ["orderBy".to_string(), "startTime".to_string()],
            ["maxResults".to_string(), PAGE_SIZE.to_string()],
            ["fields".to_string(), FIELDS.to_string()],
        ];
        if let Some(t) = &page_token {
            query.push(["pageToken".to_string(), t.clone()]);
        }
        let reply = host.line(&json!({
            "connection": connection, "method": "GET", "host": super::relay::CALENDAR_HOST,
            "path": "calendar/v3/calendars/primary/events", "query": query,
        }));
        if reply.get("ok") != Some(&Value::Bool(true)) || reply.get("status").and_then(Value::as_u64) != Some(200) {
            return Err(CalendarError::Unavailable);
        }
        let body: Value = serde_json::from_str(reply.get("body").and_then(Value::as_str).ok_or(CalendarError::Unavailable)?)
            .map_err(|_| CalendarError::Unavailable)?;
        raw.extend(body.get("items").and_then(Value::as_array).cloned().unwrap_or_default());
        page_token = body.get("nextPageToken").and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string);
        if page_token.is_none() {
            break;
        }
        if page + 1 == MAX_PAGES {
            cut_off = true;
        }
    }

    // Filter and read. The address check covers the organizer, the creator and every attendee, so a meeting
    // with anyone at a blocked domain never enters the store. The user's own address is not a person to match.
    struct Draft {
        id: String,
        start: i64,
        end: i64,
        title: String,
        people: Vec<String>,
    }
    let mut drafts: Vec<Draft> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    // An id one copy of which is blocked stays out, whichever copy came first or last: every event is scanned
    // before the cap or any other rule can stop the read, so a blocked copy after the 100th cannot hide.
    let mut dead: HashSet<String> = HashSet::new();
    for e in &raw {
        let Some(o) = e.as_object() else { continue };
        let Some(id) = o.get("id").and_then(Value::as_str).filter(|i| id_ok(i)) else { continue };
        let title = fold(o.get("summary").and_then(Value::as_str).unwrap_or(""));
        if addresses_of(o).iter().any(|a| blocked(a, &user_list)) || address_like(&title).iter().any(|a| blocked(a, &user_list)) {
            dead.insert(id.to_string());
        }
    }
    let mut counted: HashSet<String> = HashSet::new();
    let (mut dropped_address, mut left_out) = (0usize, 0usize);
    let own = address.to_lowercase();
    for e in &raw {
        let Some(o) = e.as_object() else { continue };
        let times = |k: &str| o.get(k).and_then(|v| v.get("dateTime")).and_then(Value::as_str).and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok());
        let (Some(start), Some(end)) = (times("start"), times("end")) else {
            // An all-day event carries a date, not a time. It is not a meeting.
            left_out += 1;
            continue;
        };
        if o.get("status").and_then(Value::as_str) == Some("cancelled") {
            left_out += 1;
            continue;
        }
        let Some(id) = o.get("id").and_then(Value::as_str).filter(|i| id_ok(i)) else { continue };
        // An event that ends before it starts, or lasts more than a week, is not a meeting.
        if end <= start || (end - start).whole_seconds() > MAX_LENGTH_SECS {
            left_out += 1;
            continue;
        }
        if dead.contains(id) {
            if counted.insert(id.to_string()) {
                dropped_address += 1;
            }
            continue;
        }
        // Only the next two days (decision 0017 section 1): Google is asked for that window, and what comes back
        // outside it is not kept.
        if start.unix_timestamp() >= now + CALENDAR_WINDOW_SECS || end.unix_timestamp() <= now {
            left_out += 1;
            continue;
        }
        let addresses = addresses_of(o);
        // The title is checked as the mail subject is (decision 0017 section 2): a blocked address in it drops the
        // meeting (above), and any other address in it is not kept in clear.
        let summary = fold(o.get("summary").and_then(Value::as_str).unwrap_or(""));
        if !seen.insert(id.to_string()) {
            continue;
        }
        let mut people: Vec<String> = Vec::new();
        for a in addresses {
            let a = a.trim().to_lowercase();
            if a != own && !people.contains(&a) && people.len() < CALENDAR_MAX_PEOPLE {
                people.push(a);
            }
        }
        let mut shown = summary.clone();
        for a in address_like(&summary) {
            shown = shown.replace(a, "[address]");
        }
        let title = clean(&shown, MAX_TITLE).unwrap_or_else(|| "(No title)".to_string());
        drafts.push(Draft { id: id.to_string(), start: start.unix_timestamp(), end: end.unix_timestamp(), title, people });
        if drafts.len() == CALENDAR_MAX_EVENTS {
            cut_off = true;
            break;
        }
    }

    // Hash every address once, in batches the relay accepts. An address that cannot be hashed matches nothing.
    let mut all: Vec<String> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for d in &drafts {
        for p in &d.people {
            if !index.contains_key(p) {
                index.insert(p.clone(), all.len());
                all.push(p.clone());
            }
        }
    }
    let mut hashes: Vec<Option<String>> = Vec::with_capacity(all.len());
    for chunk in all.chunks(100) {
        let reply = host.line(&json!({ "hash": chunk }));
        let got: Option<Vec<Option<String>>> = (reply.get("ok") == Some(&Value::Bool(true)))
            .then(|| reply.get("hashes").and_then(Value::as_array))
            .flatten()
            .map(|h| h.iter().map(|x| x.as_str().map(str::to_string)).collect());
        match got {
            Some(g) if g.len() == chunk.len() => hashes.extend(g),
            _ => return Err(CalendarError::Unavailable),
        }
    }
    let events: Vec<CalendarEvent> = drafts
        .into_iter()
        .map(|d| {
            let people = d.people.iter().filter_map(|p| hashes[index[p]].clone()).collect();
            CalendarEvent { id: d.id, start: d.start, end: d.end, title: d.title, people }
        })
        .collect();
    // The switch may have been thrown, or the account turned off, while the pages were being read.
    let mut store = open()?;
    if !store.may_sync(connection) {
        return Err(CalendarError::Off);
    }
    let kept = store.apply_calendar(connection, &events, now).map_err(|_| CalendarError::Store)?;
    Ok(Outcome::Done { kept, dropped_address, left_out, cut_off })
}
