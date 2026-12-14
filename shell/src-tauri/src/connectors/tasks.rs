//! The Google Tasks sync (#177, decision 0017 sections 1, 3, 5, 6 and 7, TD 2E). Prototype build only, and not
//! compiled into a `no-keychain` build (it sits beside the relay).
//!
//! It links the user's items to the one list they picked and keeps the two in step. It runs in the shell, through
//! the relay, and makes no model call and has no path to one: this module does not name the gate, the service or
//! any model adapter, and a test checks that. Task text is the user's own and is not sent to a model during sync.
//! A task whose text the mail filters would drop (a blocked address, a classification marking) is marked
//! `unknown`, which every model ceiling refuses (TD 2A), so no later path can send it by accident.
//!
//! **How it converges.** The store keeps, per link, the values both sides agreed on last. A field is changed in
//! Google when Google's value differs from the agreed one, and changed here when the item's value does. A field
//! changed on one side only is copied to the other. A field changed on both sides to different values is a
//! conflict: neither side is touched and it is counted, for the picker in #178. Nothing is queued as a diff, so
//! a push that runs twice sends the same values twice, and a crash between a push and the note of it is repaired
//! by the next pull (Google's value now equals the item's, so the agreed value is moved up).
//!
//! **An insert is the one thing that is not idempotent.** Google takes no client id, so before `tasks.insert` the
//! store writes a `pending_changes` row, and the next sync lists the tasks updated since then and adopts the one
//! that matches (decision 0017 section 7). Exactly one match: link it. None: send again. More than one: nothing is
//! sent and the user is asked. No marker text is put in the user's task.
//!
//! **What reaches Google.** Only the user's own edits: a title or date they changed, a completion or reopening
//! they made, a to-do they typed after they linked the list. Nothing a rule, the assistant or a mail follow-up
//! made or changed. Never a delete: that is #178, and the relay refuses one without an approval.

use super::relay::{Relay, TASKS_HOST};
use super::{blocked, TASKS_SCOPE};
use crate::rules::{Date, Zone};
use crate::store::{Agreed, Change, ChangeKind, LinkedItem, Reconciled, State, Store, Via};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

/// An event-triggered sync is skipped within this long of the last (decision 0017 section 3). A manual refresh
/// always runs.
pub const MIN_GAP_SECS: i64 = 300;
const MAX_PAGES: usize = 5;
const PAGE_SIZE: usize = 100;
/// The most new to-dos one sync sends. The rest go at the next.
const MAX_INSERTS: usize = 50;
/// A task from Google with no date gets this time on the day it has one.
pub const DEFAULT_MINUTE: u32 = 9 * 60;
const UNTITLED: &str = "(Untitled task)";
const MAX_TITLE_CHARS: usize = 500;
/// Google's clock and this one may differ.
const MARGIN_SECS: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TasksError {
    /// No such connection, or it is off, paused or a work account. Nothing was sent.
    Off,
    NoTasksAccess,
    /// The user has not picked a list.
    NotLinked,
    Busy,
    /// Google or the sign-in could not be reached, or answered with something unreadable.
    Unavailable,
    /// The list the page named is not one of this account's lists.
    NoSuchList,
    /// No such waiting change, or it is not the kind the call is for.
    NoSuchChange,
    /// Google changed the task since the officer was asked, so nothing was sent. The next check asks again.
    Changed,
    Store,
}

impl TasksError {
    pub fn kind(self) -> &'static str {
        match self {
            TasksError::Off => "off",
            TasksError::NoTasksAccess => "no_tasks_access",
            TasksError::NotLinked => "not_linked",
            TasksError::Busy => "busy",
            TasksError::Unavailable => "unavailable",
            TasksError::NoSuchList => "no_such_list",
            TasksError::NoSuchChange => "no_such_change",
            TasksError::Changed => "changed",
            TasksError::Store => "store",
        }
    }
}

/// What a sync ended as. Counts only: no title, no id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    /// Items made here for tasks that were new in Google.
    pub pulled_new: usize,
    /// Items changed here because their task changed in Google.
    pub pulled_changed: usize,
    /// Tasks made in Google for to-dos typed here.
    pub pushed_new: usize,
    /// Tasks changed in Google because the item changed here.
    pub pushed_changed: usize,
    /// Fields changed on both sides to different values. Neither side was touched.
    pub conflicts: usize,
    /// Items dismissed here because the task is gone from Google.
    pub gone: usize,
    /// Inserts that could not be told apart from another task, waiting for the user.
    pub ambiguous: usize,
    /// Requests Google refused or answered with something unreadable. The difference stays and is tried again.
    pub failed: usize,
    /// The list had more than one sync reads.
    pub cut_off: bool,
    /// Changes and new to-dos from rules or the assistant, and deletes, waiting for the officer (#178).
    pub queued: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Skipped,
    Done(Counts),
}

impl Outcome {
    pub fn to_json(&self) -> Value {
        match self {
            Outcome::Skipped => json!({ "status": "skipped" }),
            Outcome::Done(c) => json!({
                "status": "done", "pulled_new": c.pulled_new, "pulled_changed": c.pulled_changed, "pushed_new": c.pushed_new,
                "pushed_changed": c.pushed_changed, "conflicts": c.conflicts, "gone": c.gone, "ambiguous": c.ambiguous,
                "failed": c.failed, "cut_off": c.cut_off, "queued": c.queued,
            }),
        }
    }
}

/// The relay, the clock and the zone, as the sync sees them. There is no model and no gate here.
pub trait TasksHost {
    /// One relay line: a Google request.
    fn line(&self, line: &Value) -> Value;
    fn now(&self) -> i64;
    fn zone(&self) -> &dyn Zone;
    /// Tells the relay which list a connection is linked to. False if it refused the id.
    fn link_list(&self, connection: &str, list: &str) -> bool;
    /// Gives the relay a one-use approval for one delete. Called only just after the officer approved that delete.
    fn approve_delete(&self, connection: &str, list: &str, task: &str);
}

pub struct Host<'a> {
    pub relay: &'a Relay,
    pub now: &'a (dyn Fn() -> i64 + Sync),
    pub zone: &'a dyn Zone,
}

impl TasksHost for Host<'_> {
    fn line(&self, line: &Value) -> Value {
        self.relay.handle(line)
    }
    fn now(&self) -> i64 {
        (self.now)()
    }
    fn zone(&self) -> &dyn Zone {
        self.zone
    }
    fn link_list(&self, connection: &str, list: &str) -> bool {
        self.relay.link_list(connection, list)
    }
    fn approve_delete(&self, connection: &str, list: &str, task: &str) {
        self.relay.approve_delete(connection, list, task)
    }
}

/// One sync at a time per connection. Memory only.
static RUNNING: Mutex<Option<HashSet<String>>> = Mutex::new(None);

struct InFlight(String);

impl InFlight {
    fn take(connection: &str) -> Result<InFlight, TasksError> {
        let mut g = RUNNING.lock().map_err(|_| TasksError::Unavailable)?;
        if !g.get_or_insert_with(HashSet::new).insert(connection.to_string()) {
            return Err(TasksError::Busy);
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

// ---------------------------------------------------------------- the model filter

/// Why a text may not go to a model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Withheld {
    Address,
    Marking,
}

fn words_of(text: &str) -> Vec<String> {
    super::calendar::fold(text).split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect()
}

/// Whether the text carries a classification marking: Restricted, Official (Closed), Sensitive, Confidential or
/// Secret, whatever separates the words (a dash of any kind, brackets, dots). Over-dropping is the safe error
/// (decision 0017 section 2). Look-alike letters from other scripts are not read (#321 holds that gap for mail too).
fn has_marking(text: &str) -> bool {
    let w = words_of(text);
    w.iter().any(|x| matches!(x.as_str(), "restricted" | "sensitive" | "confidential" | "secret"))
        || w.windows(2).any(|p| p[0] == "official" && p[1] == "closed")
}

/// The text a model may be sent, or why not. The same address and marking checks the mail filter makes
/// (decision 0017 section 2). Every path that would send task text to a model must call this first.
pub fn model_text(text: &str, user_domains: &[String]) -> Result<String, Withheld> {
    let folded = super::calendar::fold(text);
    if super::calendar::address_like(&folded).iter().any(|a| blocked(a, user_domains)) {
        return Err(Withheld::Address);
    }
    if has_marking(text) {
        return Err(Withheld::Marking);
    }
    Ok(text.to_string())
}

/// The classification an item from Google gets: `personal`, or `unknown` (above every ceiling) for text the model
/// filter would hold back.
pub fn classify(title: &str, user_domains: &[String]) -> &'static str {
    if model_text(title, user_domains).is_ok() {
        "personal"
    } else {
        "unknown"
    }
}

// ---------------------------------------------------------------- reading Google's side

fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A title as it is kept: control characters become spaces, trimmed, cut at 500 characters, and a task with none
/// reads "(Untitled task)". Both sides are compared in this form, so an untitled task is not an edit.
pub fn norm_title(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let t: String = t.trim().chars().take(MAX_TITLE_CHARS).collect();
    let t = t.trim().to_string();
    if t.is_empty() {
        UNTITLED.to_string()
    } else {
        t
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Remote {
    id: String,
    title: String,
    due: Option<String>,
    completed: bool,
    updated: String,
    deleted: bool,
}

impl Remote {
    fn parse(v: &Value) -> Option<Remote> {
        let o = v.as_object()?;
        let id = o.get("id")?.as_str().filter(|i| id_ok(i))?.to_string();
        let updated = o.get("updated")?.as_str()?.to_string();
        let due = o.get("due").and_then(Value::as_str).and_then(|d| d.get(..10)).filter(|d| Date::parse(d).is_some()).map(str::to_string);
        Some(Remote {
            id,
            title: norm_title(o.get("title").and_then(Value::as_str).unwrap_or("")),
            due,
            completed: o.get("status").and_then(Value::as_str) == Some("completed"),
            updated,
            deleted: o.get("deleted").and_then(Value::as_bool) == Some(true),
        })
    }

    fn agreed(&self) -> Agreed {
        Agreed { title: self.title.clone(), due: self.due.clone(), completed: self.completed, updated: self.updated.clone() }
    }
}

/// `YYYY-MM-DDTHH:MM:SSZ` for an epoch second.
fn rfc3339(t: i64) -> String {
    super::calendar::rfc3339_utc(t)
}

fn day_of(zone: &dyn Zone, due_at: i64) -> String {
    zone.date_of(due_at).key()
}

fn minute_of(zone: &dyn Zone, t: i64) -> u32 {
    let d = zone.date_of(t);
    ((t - zone.at(d, 0)) / 60).clamp(0, 1439) as u32
}

/// A date Google sent, on the item's own clock: the time of day the item already had, or 09:00 for one with none.
/// A date change in Google therefore keeps the local time (decision 0017 section 7).
fn due_at_for(zone: &dyn Zone, date: &str, keep: Option<i64>) -> Option<i64> {
    let d = Date::parse(date)?;
    Some(zone.at(d, keep.map(|t| minute_of(zone, t)).unwrap_or(DEFAULT_MINUTE)))
}

fn fingerprint(title: &str, due: Option<&str>) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(b"companion-task-insert-v1\0");
    h.update(title.as_bytes());
    h.update(b"\0");
    h.update(due.unwrap_or("").as_bytes());
    super::oauth::hex(&h.finalize())
}

// ---------------------------------------------------------------- requests

fn list_path(list: &str) -> String {
    format!("tasks/v1/lists/{list}/tasks")
}

fn call(host: &dyn TasksHost, connection: &str, method: &str, path: String, query: Vec<[String; 2]>, body: Option<Value>) -> Result<(u16, Value), ()> {
    let mut line = json!({ "connection": connection, "method": method, "host": TASKS_HOST, "path": path, "query": query });
    if let Some(b) = body {
        line["body"] = b;
    }
    let reply = host.line(&line);
    if reply.get("ok") != Some(&Value::Bool(true)) {
        return Err(());
    }
    let status = reply.get("status").and_then(Value::as_u64).ok_or(())? as u16;
    let body = reply.get("body").and_then(Value::as_str).and_then(|b| serde_json::from_str(b).ok()).unwrap_or(Value::Null);
    Ok((status, body))
}

/// Lists the tasks of the linked list, pages of 100, completed and hidden ones included, and deleted ones too
/// (their `deleted` flag is how a delete in Google reaches here). `since` is `updatedMin`.
fn list_tasks(host: &dyn TasksHost, connection: &str, list: &str, since: Option<&str>) -> Result<(Vec<Remote>, bool), TasksError> {
    let mut out = Vec::new();
    let mut page: Option<String> = None;
    for n in 0..MAX_PAGES {
        let mut q = vec![
            ["showCompleted".to_string(), "true".to_string()],
            ["showHidden".to_string(), "true".to_string()],
            ["showDeleted".to_string(), "true".to_string()],
            ["maxResults".to_string(), PAGE_SIZE.to_string()],
        ];
        if let Some(s) = since {
            q.push(["updatedMin".to_string(), s.to_string()]);
        }
        if let Some(p) = &page {
            q.push(["pageToken".to_string(), p.clone()]);
        }
        let (status, body) = call(host, connection, "GET", list_path(list), q, None).map_err(|_| TasksError::Unavailable)?;
        if status != 200 {
            return Err(TasksError::Unavailable);
        }
        out.extend(body.get("items").and_then(Value::as_array).into_iter().flatten().filter_map(Remote::parse));
        page = body.get("nextPageToken").and_then(Value::as_str).filter(|t| !t.is_empty()).map(str::to_string);
        if page.is_none() {
            return Ok((out, false));
        }
        if n + 1 == MAX_PAGES {
            return Ok((out, true));
        }
    }
    Ok((out, true))
}

/// The user's lists, for the page to offer: `(id, title)`.
pub fn lists(open: &dyn Fn() -> Result<Store, TasksError>, host: &dyn TasksHost, connection: &str) -> Result<Vec<(String, String)>, TasksError> {
    check_account(&open()?, connection)?;
    let (status, body) = call(host, connection, "GET", "tasks/v1/users/@me/lists".into(), vec![], None).map_err(|_| TasksError::Unavailable)?;
    if status != 200 {
        return Err(TasksError::Unavailable);
    }
    Ok(body
        .get("items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|l| Some((l.get("id")?.as_str().filter(|i| id_ok(i))?.to_string(), norm_title(l.get("title")?.as_str()?))))
        .take(100)
        .collect())
}

fn check_account(store: &Store, connection: &str) -> Result<(), TasksError> {
    let conn = store.connection(connection).map_err(|_| TasksError::Store)?.ok_or(TasksError::Off)?;
    if !store.may_sync(connection) || conn.label != crate::store::Label::Personal {
        return Err(TasksError::Off);
    }
    if !conn.scopes.split_whitespace().any(|s| s == TASKS_SCOPE) {
        return Err(TasksError::NoTasksAccess);
    }
    Ok(())
}

/// Links the account to the list the user picked. The id must be one of the account's own lists, read from
/// Google now, so a page cannot name a list the user does not have (and the relay only ever serves this one).
pub fn link(open: &dyn Fn() -> Result<Store, TasksError>, host: &dyn TasksHost, connection: &str, list: &str) -> Result<(), TasksError> {
    let all = lists(open, host, connection)?;
    let (id, title) = all.iter().find(|(id, _)| id == list).ok_or(TasksError::NoSuchList)?;
    let mut store = open()?;
    store.link_tasks_list(connection, id, title, host.now()).map_err(|_| TasksError::Store)?;
    host.link_list(connection, id);
    Ok(())
}

// ---------------------------------------------------------------- the sync

/// What each side holds for one field, and what to do about it.
enum Move<T> {
    /// Nothing differs, or only this side changed.
    Keep,
    /// Google changed it and this side did not: take Google's value.
    TakeRemote(T),
    /// Both hold the same new value: only the agreed value moves.
    Adopt(T),
    Conflict,
}

/// `local` is the item's value, `agreed` the last common one, `remote` Google's now.
fn decide<T: PartialEq + Clone>(local: &T, agreed: &T, remote: &T) -> Move<T> {
    if remote == agreed {
        Move::Keep
    } else if local == agreed {
        Move::TakeRemote(remote.clone())
    } else if local == remote {
        Move::Adopt(remote.clone())
    } else {
        Move::Conflict
    }
}

/// The item's completion as the sync reads it: done is true, open or snoozed is false. A dismissed or expired
/// item, and any move a rule or a sync made rather than the user, holds the agreed value (no opinion).
fn local_completed(l: &LinkedItem) -> bool {
    match l.state {
        State::Done if l.moved_by_user => true,
        State::Open | State::Snoozed | State::Proposed if l.moved_by_user => false,
        _ => l.agreed.completed,
    }
}

fn open_ish(s: State) -> bool {
    matches!(s, State::Proposed | State::Open | State::Snoozed)
}

fn local_due(zone: &dyn Zone, l: &LinkedItem) -> Option<String> {
    match l.due_at {
        Some(t) => Some(day_of(zone, t)),
        // No local date and nothing agreed: still none. No local date but Google has one: the item holds the
        // agreed value (the app cannot clear a date, so this is not an edit).
        None => l.agreed.due.clone(),
    }
}

/// One sync of one connection. `manual` is the user's own refresh, which ignores the five-minute gap and
/// reads the whole list.
pub fn sync(open: &dyn Fn() -> Result<Store, TasksError>, host: &dyn TasksHost, connection: &str, manual: bool) -> Result<Outcome, TasksError> {
    let _one_at_a_time = InFlight::take(connection)?;
    let now = host.now();
    let (link, user_list) = {
        let store = open()?;
        check_account(&store, connection)?;
        let link = store.tasks_link(connection).map_err(|_| TasksError::Store)?.ok_or(TasksError::NotLinked)?;
        (link, store.blocked_domains().map_err(|_| TasksError::Store)?)
    };
    if !manual && link.last_run.is_some_and(|t| now - t < MIN_GAP_SECS) {
        return Ok(Outcome::Skipped);
    }
    // The relay serves only the list the shell linked, set again from the store at each sync.
    if !host.link_list(connection, &link.list_id) {
        return Err(TasksError::Unavailable);
    }
    let zone = host.zone();
    let mut c = Counts::default();

    recover_inserts(open, host, connection, &link.list_id, &mut c)?;

    // ---- pull
    let full = manual || link.watermark.is_none();
    let since = if full { None } else { link.watermark.as_deref().map(|w| shift_back(w)).flatten() };
    let (remote, cut_off) = list_tasks(host, connection, &link.list_id, since.as_deref())?;
    c.cut_off = cut_off;
    let mut store = open()?;
    if !store.may_sync(connection) {
        return Err(TasksError::Off);
    }
    let linked: HashMap<String, LinkedItem> = store.tasks_linked(connection).map_err(|_| TasksError::Store)?.into_iter().map(|l| (l.task.clone(), l)).collect();
    let ignored: HashSet<String> = store.tasks_ignored(connection).map_err(|_| TasksError::Store)?.into_iter().collect();
    let pending: HashSet<String> = store.tasks_pending(connection).map_err(|_| TasksError::Store)?.into_iter().map(|p| p.fingerprint).collect();
    let mut newest: Option<String> = None;
    let mut seen: HashSet<String> = HashSet::new();
    for r in &remote {
        seen.insert(r.id.clone());
        if newest.as_ref().is_none_or(|n| r.updated > *n) {
            newest = Some(r.updated.clone());
        }
        match linked.get(&r.id) {
            None => {
                if r.deleted || ignored.contains(&r.id) || pending.contains(&fingerprint(&r.title, r.due.as_deref())) {
                    continue;
                }
                let due_at = r.due.as_deref().and_then(|d| due_at_for(zone, d, None));
                let class = classify(&r.title, &user_list);
                store.task_create_from_remote(connection, &link.list_id, &r.id, &r.title, due_at, class, &r.agreed(), now).map_err(|_| TasksError::Store)?;
                c.pulled_new += 1;
            }
            Some(l) if r.deleted => {
                store.task_gone_in_google(l.item, now).map_err(|_| TasksError::Store)?;
                c.gone += 1;
            }
            Some(l) => {
                let (change, conflicts, changed) = reconcile(zone, l, r, &user_list);
                c.conflicts += conflicts.len();
                // A clash waits for the officer's pick, one row per field. One that no longer clashes goes.
                for (field, mine, theirs) in &conflicts {
                    store
                        .task_change_queue(connection, &link.list_id, l.item, ChangeKind::Conflict, field, "automatic", &json!({ "mine": mine, "theirs": theirs }), now)
                        .map_err(|_| TasksError::Store)?;
                }
                let keep: Vec<&str> = conflicts.iter().map(|(f, ..)| *f).collect();
                store.task_changes_keep(l.item, ChangeKind::Conflict, &keep).map_err(|_| TasksError::Store)?;
                if let Some(change) = change {
                    store.task_reconcile(l.item, &change, now).map_err(|_| TasksError::Store)?;
                    if changed {
                        c.pulled_changed += 1;
                    }
                }
            }
        }
    }
    // A manual or first sync reads the whole list. A linked task missing from a complete, non-empty listing is
    // gone from the list (deleted, or moved to another list), the same as a delete (decision 0017 section 3).
    if full && !cut_off && !remote.is_empty() {
        for l in linked.values() {
            if !seen.contains(&l.task) {
                store.task_gone_in_google(l.item, now).map_err(|_| TasksError::Store)?;
                c.gone += 1;
            }
        }
    }

    // ---- push
    push(&mut store, host, connection, &link.list_id, &mut c)?;
    let watermark = if cut_off { None } else { newest.as_deref() };
    store.tasks_done(connection, watermark, now).map_err(|_| TasksError::Store)?;
    Ok(Outcome::Done(c))
}

/// `updatedMin` for the next incremental read: the newest `updated` seen, less a minute, as Google writes it.
fn shift_back(w: &str) -> Option<String> {
    let t = time::OffsetDateTime::parse(w, &time::format_description::well_known::Rfc3339).ok()?;
    Some(rfc3339(t.unix_timestamp() - MARGIN_SECS))
}

/// What a remote task changes here. `(None, 0, false)` when nothing does.
fn reconcile(zone: &dyn Zone, l: &LinkedItem, r: &Remote, user_list: &[String]) -> (Option<Reconciled>, Vec<(&'static str, Value, Value)>, bool) {
    let mut change = Reconciled::default();
    let (mut conflicts, mut changed) = (Vec::new(), false);
    let open = open_ish(l.state);

    let local_title = norm_title(&l.title);
    match decide(&local_title, &l.agreed.title, &r.title) {
        Move::TakeRemote(t) => {
            change.classification = Some(classify(&t, user_list));
            change.local_title = Some(t.clone());
            change.agree_title = Some(t);
            changed = open;
        }
        Move::Adopt(t) => change.agree_title = Some(t),
        Move::Conflict => conflicts.push(("title", json!(local_title), json!(r.title))),
        Move::Keep => {}
    }
    let mine_due = local_due(zone, l);
    match decide(&mine_due, &l.agreed.due, &r.due) {
        Move::TakeRemote(d) => {
            change.local_due_at = Some(d.as_deref().and_then(|d| due_at_for(zone, d, l.due_at)));
            change.agree_due = Some(d);
            changed |= open;
        }
        Move::Adopt(d) => change.agree_due = Some(d),
        Move::Conflict => conflicts.push(("due", json!(mine_due), json!(r.due))),
        Move::Keep => {}
    }
    match decide(&local_completed(l), &l.agreed.completed, &r.completed) {
        Move::TakeRemote(done) => {
            change.local_completed = Some(done);
            change.agree_completed = Some(done);
            changed = true;
        }
        Move::Adopt(done) => change.agree_completed = Some(done),
        Move::Conflict => conflicts.push(("done", json!(local_completed(l)), json!(r.completed))),
        Move::Keep => {}
    }
    if r.updated != l.agreed.updated {
        change.updated = Some(r.updated.clone());
    }
    let any = change.local_title.is_some()
        || change.local_due_at.is_some()
        || change.local_completed.is_some()
        || change.agree_title.is_some()
        || change.agree_due.is_some()
        || change.agree_completed.is_some()
        || change.updated.is_some();
    (any.then_some(change), conflicts, changed)
}

/// What to send for one linked item: only the fields that are `Some`.
#[derive(Debug, Clone, Default)]
struct Wants {
    title: Option<String>,
    due: Option<String>,
    done: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sent {
    /// A PATCH went and Google took it.
    Sent,
    /// Nothing needed sending: Google already held the value.
    Nothing,
    /// Google changed a wanted field since the last sync, so nothing was sent for it. The next sync raises it.
    Skipped,
    /// Google no longer has the task. The item was dismissed here.
    Gone,
    /// The request failed. The difference stays.
    Failed,
}

/// Reads the task, then sends the wanted fields that Google still holds at the agreed value. Google has no
/// conditional write, so the read narrows the window in which an edit made there meanwhile could be overwritten
/// (decision 0017 section 7). Every PATCH carries only the fields named here.
fn send_fields(store: &mut Store, host: &dyn TasksHost, connection: &str, list: &str, l: &LinkedItem, w: &Wants, c: &mut Counts) -> Result<Sent, TasksError> {
    let now = host.now();
    let path = format!("{}/{}", list_path(list), l.task);
    let got = match call(host, connection, "GET", path.clone(), vec![], None) {
        Ok((200, body)) => Remote::parse(&body),
        Ok((404, _)) => {
            store.task_gone_in_google(l.item, now).map_err(|_| TasksError::Store)?;
            c.gone += 1;
            return Ok(Sent::Gone);
        }
        _ => None,
    };
    let Some(r) = got else {
        c.failed += 1;
        return Ok(Sent::Failed);
    };
    if r.deleted {
        store.task_gone_in_google(l.item, now).map_err(|_| TasksError::Store)?;
        c.gone += 1;
        return Ok(Sent::Gone);
    }
    let mut body = serde_json::Map::new();
    let mut adopt = Reconciled::default();
    let mut skipped = false;
    if let Some(title) = &w.title {
        match decide(title, &l.agreed.title, &r.title) {
            // Google is where it was agreed to be, or already holds this value: send it, or just note it.
            Move::Keep => {
                body.insert("title".into(), json!(title));
            }
            Move::Adopt(t) => adopt.agree_title = Some(t),
            // Google changed it since: left for the next sync to raise.
            _ => skipped = true,
        }
    }
    if let Some(date) = &w.due {
        match decide(&Some(date.clone()), &l.agreed.due, &r.due) {
            Move::Keep => {
                body.insert("due".into(), json!(format!("{date}T00:00:00.000Z")));
            }
            Move::Adopt(d) => adopt.agree_due = Some(d),
            _ => skipped = true,
        }
    }
    if let Some(done) = w.done {
        match decide(&done, &l.agreed.completed, &r.completed) {
            Move::Keep => {
                body.insert("status".into(), json!(if done { "completed" } else { "needsAction" }));
            }
            Move::Adopt(d) => adopt.agree_completed = Some(d),
            _ => skipped = true,
        }
    }
    let mut sent = false;
    if !body.is_empty() {
        match call(host, connection, "PATCH", path, vec![], Some(Value::Object(body.clone()))) {
            Ok((200, reply)) => match Remote::parse(&reply) {
                Some(after) => {
                    // Only the fields that were sent move the agreed value; the rest stay as they were.
                    if body.contains_key("title") {
                        adopt.agree_title = Some(after.title.clone());
                    }
                    if body.contains_key("due") {
                        adopt.agree_due = Some(after.due.clone());
                    }
                    if body.contains_key("status") {
                        adopt.agree_completed = Some(after.completed);
                    }
                    adopt.updated = Some(after.updated);
                    c.pushed_changed += 1;
                    sent = true;
                }
                None => {
                    c.failed += 1;
                    return Ok(Sent::Failed);
                }
            },
            _ => {
                c.failed += 1;
                return Ok(Sent::Failed);
            }
        }
    }
    if adopt.agree_title.is_some() || adopt.agree_due.is_some() || adopt.agree_completed.is_some() {
        store.task_reconcile(l.item, &adopt, now).map_err(|_| TasksError::Store)?;
    }
    Ok(if skipped {
        Sent::Skipped
    } else if sent {
        Sent::Sent
    } else {
        Sent::Nothing
    })
}

/// A move a rule or the assistant made to a linked item that Google has not seen: done where it is open there, or
/// open where it is done there. None for the officer's own moves (those are pushed) and for the sync's.
fn automatic_completed(l: &LinkedItem) -> Option<bool> {
    if !matches!(l.moved_via.as_deref(), Some("rule" | "assistant")) {
        return None;
    }
    let done = match l.state {
        State::Done => true,
        State::Open | State::Snoozed | State::Proposed => false,
        _ => return None,
    };
    (done != l.agreed.completed).then_some(done)
}

/// Sends the officer's own changes and new to-dos. What a rule or the assistant changed or made is put in the
/// queue instead and goes only after an approval (#178). A request that fails leaves the difference in place, so
/// the next sync sends it again.
fn push(store: &mut Store, host: &dyn TasksHost, connection: &str, list: &str, c: &mut Counts) -> Result<(), TasksError> {
    let zone = host.zone();
    let now = host.now();
    for l in store.tasks_linked(connection).map_err(|_| TasksError::Store)? {
        if !store.may_sync(connection) {
            return Err(TasksError::Off);
        }
        let open = open_ish(l.state);
        let title = norm_title(&l.title);
        let ld = local_due(zone, &l);
        // A title or date that differs from the agreed value is the officer's only if it is what they last set.
        let title_diff = open && title != l.agreed.title;
        let title_mine = title_diff && l.user_title.as_deref().is_some_and(|u| norm_title(u) == title);
        let due_diff = open && ld != l.agreed.due;
        let due_mine = due_diff && ld.is_some() && l.user_due_at.map(|u| day_of(zone, u)) == ld;
        let lc = local_completed(&l);
        let done_diff = lc != l.agreed.completed;
        // What a rule or the assistant changed waits as one row per item.
        let mut waiting = serde_json::Map::new();
        if title_diff && !title_mine {
            waiting.insert("title".into(), json!(title));
        }
        if due_diff && !due_mine {
            if let Some(d) = &ld {
                waiting.insert("due".into(), json!(d));
            }
        }
        if let Some(done) = automatic_completed(&l) {
            waiting.insert("done".into(), json!(done));
        }
        if waiting.is_empty() {
            store.task_changes_keep(l.item, ChangeKind::Update, &[]).map_err(|_| TasksError::Store)?;
        } else {
            store
                .task_change_queue(connection, list, l.item, ChangeKind::Update, "", "automatic", &Value::Object(waiting), now)
                .map_err(|_| TasksError::Store)?;
        }
        let wants = Wants {
            title: title_mine.then(|| title.clone()),
            due: if due_mine { ld.clone() } else { None },
            done: done_diff.then_some(lc),
        };
        if wants.title.is_none() && wants.due.is_none() && wants.done.is_none() {
            continue;
        }
        send_fields(store, host, connection, list, &l, &wants, c)?;
    }
    // New to-dos the officer typed since they linked the list.
    for t in store.tasks_unsent(connection).map_err(|_| TasksError::Store)?.into_iter().take(MAX_INSERTS) {
        if !store.may_sync(connection) {
            return Err(TasksError::Off);
        }
        match send_insert(store, host, connection, list, t.item, &norm_title(&t.title), t.due_at.map(|d| day_of(zone, d)).as_deref())? {
            true => c.pushed_new += 1,
            false => c.failed += 1,
        }
    }
    // To-dos a rule or the assistant made wait for an approval, and so do their changes.
    let automatic = store.tasks_unsent_automatic(connection).map_err(|_| TasksError::Store)?;
    for t in automatic.iter().take(MAX_INSERTS) {
        let detail = json!({ "title": norm_title(&t.title), "due": t.due_at.map(|d| day_of(zone, d)) });
        store.task_change_queue(connection, list, t.item, ChangeKind::Create, "", "automatic", &detail, now).map_err(|_| TasksError::Store)?;
    }
    // A create whose item has since been linked, closed or purged no longer waits.
    for ch in store.task_changes(connection, true).map_err(|_| TasksError::Store)? {
        if ch.kind == ChangeKind::Create && !automatic.iter().any(|t| t.item == ch.item) {
            store.task_change_settle(ch.id).map_err(|_| TasksError::Store)?;
        }
    }
    c.queued = store.task_changes(connection, false).map_err(|_| TasksError::Store)?.len();
    Ok(())
}

/// Writes the pending row, then sends the insert, then links the id. A crash after the row is written leaves it for
/// `recover_inserts`. Returns whether Google took it.
fn send_insert(store: &mut Store, host: &dyn TasksHost, connection: &str, list: &str, item: i64, title: &str, due: Option<&str>) -> Result<bool, TasksError> {
    store.task_insert_begin(connection, list, item, &fingerprint(title, due), host.now()).map_err(|_| TasksError::Store)?;
    let mut body = serde_json::Map::new();
    body.insert("title".into(), json!(title));
    if let Some(d) = due {
        body.insert("due".into(), json!(format!("{d}T00:00:00.000Z")));
    }
    match call(host, connection, "POST", list_path(list), vec![], Some(Value::Object(body))) {
        Ok((200, reply)) => match Remote::parse(&reply) {
            Some(r) => {
                store.task_insert_done(connection, list, item, &r.id, &r.agreed()).map_err(|_| TasksError::Store)?;
                Ok(true)
            }
            // It may have been made: the row stays and the next sync looks for it.
            None => Ok(false),
        },
        _ => Ok(false),
    }
}

/// Settles every insert that may have reached Google without its id being saved. Runs before the pull, so the
/// pull never makes a second item for a task this one made.
fn recover_inserts(open: &dyn Fn() -> Result<Store, TasksError>, host: &dyn TasksHost, connection: &str, list: &str, c: &mut Counts) -> Result<(), TasksError> {
    let mut store = open()?;
    let pending = store.tasks_pending(connection).map_err(|_| TasksError::Store)?;
    let mut claimed: HashSet<String> = HashSet::new();
    let zone = host.zone();
    for p in pending {
        if p.ambiguous {
            c.ambiguous += 1;
            continue;
        }
        let Some(item_state) = store.task_item_state(p.item).map_err(|_| TasksError::Store)? else {
            store.task_insert_drop(p.item).map_err(|_| TasksError::Store)?;
            continue;
        };
        let since = rfc3339(p.started_at - MARGIN_SECS);
        // A listing that fails stops the sync with nothing changed: sending again now could make a second copy.
        let (found, cut) = list_tasks(host, connection, list, Some(&since))?;
        let linked: HashSet<String> = store.tasks_linked_ids(connection).map_err(|_| TasksError::Store)?.into_iter().collect();
        let matches: Vec<&Remote> = found
            .iter()
            .filter(|r| !r.deleted && !linked.contains(&r.id) && !claimed.contains(&r.id) && fingerprint(&r.title, r.due.as_deref()) == p.fingerprint)
            .collect();
        match matches.as_slice() {
            [one] => {
                claimed.insert(one.id.clone());
                store.task_insert_done(connection, list, p.item, &one.id, &one.agreed()).map_err(|_| TasksError::Store)?;
            }
            [] if cut => return Err(TasksError::Unavailable),
            [] if !open_ish(item_state) => store.task_insert_drop(p.item).map_err(|_| TasksError::Store)?,
            [] => {
                // Not there: it never arrived. Send it again from the item as it is now.
                let todo = store.tasks_item_text(p.item).map_err(|_| TasksError::Store)?;
                if let Some((title, due_at)) = todo {
                    let due = due_at.map(|d| day_of(zone, d));
                    match send_insert(&mut store, host, connection, list, p.item, &norm_title(&title), due.as_deref())? {
                        true => c.pushed_new += 1,
                        false => c.failed += 1,
                    }
                }
            }
            _ => {
                store.task_insert_ambiguous(p.item).map_err(|_| TasksError::Store)?;
                c.ambiguous += 1;
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- what waits for the officer (#178)

/// Who asked for a delete. Whoever it is, a delete that would reach Google waits for the officer's yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asker {
    Officer,
    Assistant,
    Rule,
}

impl Asker {
    fn as_str(self) -> &'static str {
        match self {
            Asker::Officer => "officer",
            Asker::Assistant => "assistant",
            Asker::Rule => "rule",
        }
    }
}

/// Asks for a delete of a linked item's Google task. Nothing is sent: this only queues the question. The officer's
/// yes is `approve`, which is the only way a delete leaves the shell. Returns the waiting row's id.
pub fn request_delete(open: &dyn Fn() -> Result<Store, TasksError>, item: i64, asker: Asker, now: i64) -> Result<i64, TasksError> {
    let mut store = open()?;
    let (connection, list, _task) = store.task_link_of(item).map_err(|_| TasksError::Store)?.ok_or(TasksError::NotLinked)?;
    check_account(&store, &connection)?;
    store
        .task_change_queue(&connection, &list, item, ChangeKind::Delete, "", asker.as_str(), &json!({}), now)
        .map_err(|_| TasksError::Store)
}

/// Loads a waiting change and checks the account and list it names still hold, and tells the relay the list.
fn load_change(store: &Store, host: &dyn TasksHost, id: i64) -> Result<Change, TasksError> {
    let ch = store.task_change(id).map_err(|_| TasksError::Store)?.ok_or(TasksError::NoSuchChange)?;
    check_account(store, &ch.connection)?;
    let link = store.tasks_link(&ch.connection).map_err(|_| TasksError::Store)?.ok_or(TasksError::NotLinked)?;
    if link.list_id != ch.list_id || !host.link_list(&ch.connection, &link.list_id) {
        return Err(TasksError::NotLinked);
    }
    Ok(ch)
}

fn linked_item(store: &Store, connection: &str, item: i64) -> Result<LinkedItem, TasksError> {
    store.tasks_linked(connection).map_err(|_| TasksError::Store)?.into_iter().find(|l| l.item == item).ok_or(TasksError::NotLinked)
}

/// The officer said yes to a waiting update, create or delete. The approval is audited first, then what was shown
/// is sent: the values stored with the row, not whatever the item holds now. A delete is the one thing that
/// needs the relay's one-use approval, given here and used up by the request that follows.
pub fn approve(open: &dyn Fn() -> Result<Store, TasksError>, host: &dyn TasksHost, id: i64) -> Result<(), TasksError> {
    let mut store = open()?;
    let ch = load_change(&store, host, id)?;
    if ch.kind == ChangeKind::Conflict {
        return Err(TasksError::NoSuchChange);
    }
    let now = host.now();
    store.task_change_approved(id, now).map_err(|_| TasksError::Store)?;
    match ch.kind {
        ChangeKind::Delete => {
            let task = ch.task.clone().ok_or(TasksError::NotLinked)?;
            host.approve_delete(&ch.connection, &ch.list_id, &task);
            let path = format!("{}/{}", list_path(&ch.list_id), task);
            match call(host, &ch.connection, "DELETE", path, vec![], None) {
                // Google answers 204. A task already gone is the state asked for.
                Ok((200 | 204 | 404 | 410, _)) => {}
                _ => return Err(TasksError::Unavailable),
            }
            store.task_dismiss_unlinked(ch.item, Via::Shell, "Deleted here and in Google Tasks", false, now).map_err(|_| TasksError::Store)?;
        }
        ChangeKind::Update => {
            let l = linked_item(&store, &ch.connection, ch.item)?;
            let wants = Wants {
                title: ch.detail.get("title").and_then(Value::as_str).map(str::to_string),
                due: ch.detail.get("due").and_then(Value::as_str).filter(|d| Date::parse(d).is_some()).map(str::to_string),
                done: ch.detail.get("done").and_then(Value::as_bool),
            };
            let mut c = Counts::default();
            match send_fields(&mut store, host, &ch.connection, &ch.list_id, &l, &wants, &mut c)? {
                Sent::Sent | Sent::Nothing => store.task_change_settle(id).map_err(|_| TasksError::Store)?,
                Sent::Gone => {}
                Sent::Skipped => return Err(TasksError::Changed),
                Sent::Failed => return Err(TasksError::Unavailable),
            }
        }
        ChangeKind::Create => {
            let state = store.task_item_state(ch.item).map_err(|_| TasksError::Store)?;
            let unlinked = store.task_link_of(ch.item).map_err(|_| TasksError::Store)?.is_none();
            let waiting = store.tasks_pending(&ch.connection).map_err(|_| TasksError::Store)?.iter().any(|p| p.item == ch.item);
            if !state.is_some_and(open_ish) || !unlinked || waiting {
                store.task_change_settle(id).map_err(|_| TasksError::Store)?;
                return Ok(());
            }
            let title = ch.detail.get("title").and_then(Value::as_str).map(norm_title).ok_or(TasksError::NoSuchChange)?;
            let due = ch.detail.get("due").and_then(Value::as_str).filter(|d| Date::parse(d).is_some());
            if !send_insert(&mut store, host, &ch.connection, &ch.list_id, ch.item, &title, due)? {
                return Err(TasksError::Unavailable);
            }
            store.task_change_settle(id).map_err(|_| TasksError::Store)?;
        }
        ChangeKind::Conflict => unreachable!("refused above"),
    }
    Ok(())
}

/// The officer said no. Nothing is sent and the no is audited.
pub fn reject(open: &dyn Fn() -> Result<Store, TasksError>, id: i64, now: i64) -> Result<(), TasksError> {
    let mut store = open()?;
    store.task_change(id).map_err(|_| TasksError::Store)?.ok_or(TasksError::NoSuchChange)?;
    store.task_change_reject(id, now).map_err(|_| TasksError::Store)
}

/// The officer picked one side of a clash. Google's value is taken here and nothing is sent; their own is sent
/// to Google, which is a change in a connected system and is audited as an approval.
pub fn resolve(open: &dyn Fn() -> Result<Store, TasksError>, host: &dyn TasksHost, id: i64, keep_mine: bool) -> Result<(), TasksError> {
    let mut store = open()?;
    let ch = load_change(&store, host, id)?;
    if ch.kind != ChangeKind::Conflict {
        return Err(TasksError::NoSuchChange);
    }
    let now = host.now();
    let zone = host.zone();
    let l = linked_item(&store, &ch.connection, ch.item)?;
    if !keep_mine {
        let theirs = ch.detail.get("theirs").cloned().unwrap_or(Value::Null);
        let mut change = Reconciled::default();
        match ch.field.as_str() {
            "title" => {
                let t = theirs.as_str().map(norm_title).ok_or(TasksError::NoSuchChange)?;
                let user_list = store.blocked_domains().map_err(|_| TasksError::Store)?;
                change.classification = Some(classify(&t, &user_list));
                change.local_title = Some(t.clone());
                change.agree_title = Some(t);
            }
            "due" => {
                let d = theirs.as_str().filter(|d| Date::parse(d).is_some()).map(str::to_string);
                change.local_due_at = Some(d.as_deref().and_then(|d| due_at_for(zone, d, l.due_at)));
                change.agree_due = Some(d);
            }
            "done" => {
                let done = theirs.as_bool().ok_or(TasksError::NoSuchChange)?;
                change.local_completed = Some(done);
                change.agree_completed = Some(done);
            }
            _ => return Err(TasksError::NoSuchChange),
        }
        store.task_reconcile(l.item, &change, now).map_err(|_| TasksError::Store)?;
        return store.task_change_settle(id).map_err(|_| TasksError::Store);
    }
    // Keep mine: take Google's value as the one both agree on now, so the officer's value is the only difference,
    // then send it. The row is audited as an approval of that one field.
    store.task_change_approved(id, now).map_err(|_| TasksError::Store)?;
    let path = format!("{}/{}", list_path(&ch.list_id), l.task);
    let r = match call(host, &ch.connection, "GET", path, vec![], None) {
        Ok((200, body)) => Remote::parse(&body).ok_or(TasksError::Unavailable)?,
        Ok((404, _)) => {
            store.task_gone_in_google(l.item, now).map_err(|_| TasksError::Store)?;
            return Ok(());
        }
        _ => return Err(TasksError::Unavailable),
    };
    if r.deleted {
        store.task_gone_in_google(l.item, now).map_err(|_| TasksError::Store)?;
        return Ok(());
    }
    let mine = ch.detail.get("mine").cloned().unwrap_or(Value::Null);
    let mut agree = Reconciled::default();
    let mut wants = Wants::default();
    match ch.field.as_str() {
        "title" => {
            agree.agree_title = Some(r.title.clone());
            wants.title = Some(mine.as_str().map(norm_title).ok_or(TasksError::NoSuchChange)?);
        }
        "due" => {
            agree.agree_due = Some(r.due.clone());
            // A date to send; a cleared one is not sent (the app cannot clear a date).
            wants.due = mine.as_str().filter(|d| Date::parse(d).is_some()).map(str::to_string);
        }
        "done" => {
            agree.agree_completed = Some(r.completed);
            wants.done = Some(mine.as_bool().ok_or(TasksError::NoSuchChange)?);
        }
        _ => return Err(TasksError::NoSuchChange),
    }
    store.task_reconcile(l.item, &agree, now).map_err(|_| TasksError::Store)?;
    let l = linked_item(&store, &ch.connection, ch.item)?;
    let mut c = Counts::default();
    match send_fields(&mut store, host, &ch.connection, &ch.list_id, &l, &wants, &mut c)? {
        Sent::Sent | Sent::Nothing => store.task_change_settle(id).map_err(|_| TasksError::Store),
        Sent::Gone => Ok(()),
        Sent::Skipped => Err(TasksError::Changed),
        Sent::Failed => Err(TasksError::Unavailable),
    }
}
