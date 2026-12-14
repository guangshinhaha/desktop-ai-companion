//! Google Tasks two-way sync on the shell's side (#177, decision 0017 sections 1, 3, 5, 6 and 7, TD 2E).
//! Prototype build only, no `no-keychain`. Made-up accounts, lists and tasks; the "provider" is a stateful fake of
//! the Tasks API, so no request leaves the machine. The sync makes no model call and has no path to one.
#![cfg(all(feature = "prototype", not(feature = "no-keychain")))]

use companion_shell::connectors::calendar::rfc3339_utc;
use companion_shell::connectors::relay::{Incoming, Outgoing, Relay, TokenError, TokenSource, Transport, TransportError};
use companion_shell::connectors::tasks::{self, Counts, Host, Outcome, TasksError};
use companion_shell::connectors::TASKS_SCOPE;
use companion_shell::rules::{FixedZone, Zone};
use companion_shell::store::{Fixed, ItemEvent, Label, State, Store, Via};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const NOW: i64 = 1_800_000_000; // 2027-01-15 08:00 UTC
const ACCESS: &str = "MARKER-ACCESS-7f3a";
const OWN: &str = "ana@example.com";
const SGT: i64 = 8 * 3600;
const LIST: &str = "L1";

fn cid(name: &str) -> String {
    let fnv = |seed: u64| name.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    format!("c{:016x}{:016x}", fnv(0xcbf2_9ce4_8422_2325), fnv(0x8422_2325_cbf2_9ce4))
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-tasks-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open_at(dir: &Path) -> Store {
    Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap()
}

/// The fake Tasks API: one account, two lists, tasks with a clock that moves on every write.
#[derive(Default)]
struct State_ {
    tasks: Vec<Value>,
    clock: i64,
    next_id: u32,
    /// Every request: method, path (no host), query, body.
    seen: Vec<(String, String, Vec<(String, String)>, Option<Value>)>,
    /// The next POST is accepted but its reply is lost (a crash after Google's insert).
    lose_next_post_reply: bool,
    /// The next POST never arrives.
    drop_next_post: bool,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<State_>>);

impl Fake {
    fn stamp(s: &mut State_) -> String {
        s.clock += 1;
        rfc3339_utc(NOW + s.clock)
    }
    /// A task made in Google's own UI.
    fn add(&self, title: &str, due: Option<&str>, completed: bool) -> String {
        let mut s = self.0.lock().unwrap();
        s.next_id += 1;
        let id = format!("T{}", s.next_id);
        let updated = Fake::stamp(&mut s);
        let mut t = json!({ "id": id, "title": title, "status": if completed { "completed" } else { "needsAction" }, "updated": updated });
        if let Some(d) = due {
            t["due"] = json!(format!("{d}T00:00:00.000Z"));
        }
        s.tasks.push(t);
        id
    }
    /// An edit in Google's own UI: set one field.
    fn edit(&self, id: &str, field: &str, value: Value) {
        let mut s = self.0.lock().unwrap();
        let updated = Fake::stamp(&mut s);
        let t = s.tasks.iter_mut().find(|t| t["id"] == id).unwrap();
        if field == "due" {
            t["due"] = json!(format!("{}T00:00:00.000Z", value.as_str().unwrap()));
        } else {
            t[field] = value;
        }
        t["updated"] = json!(updated);
    }
    fn delete(&self, id: &str) {
        let mut s = self.0.lock().unwrap();
        let updated = Fake::stamp(&mut s);
        let t = s.tasks.iter_mut().find(|t| t["id"] == id).unwrap();
        t["deleted"] = json!(true);
        t["updated"] = json!(updated);
    }
    fn get(&self, id: &str) -> Value {
        self.0.lock().unwrap().tasks.iter().find(|t| t["id"] == id).cloned().unwrap()
    }
    fn live(&self) -> Vec<Value> {
        self.0.lock().unwrap().tasks.iter().filter(|t| t["deleted"] != json!(true)).cloned().collect()
    }
    fn requests(&self) -> usize {
        self.0.lock().unwrap().seen.len()
    }
    fn methods(&self) -> Vec<String> {
        self.0.lock().unwrap().seen.iter().map(|(m, ..)| m.clone()).collect()
    }
    fn clear_seen(&self) {
        self.0.lock().unwrap().seen.clear();
    }
}

impl Transport for Fake {
    fn send(&self, out: &Outgoing) -> Result<Incoming, TransportError> {
        let mut s = self.0.lock().unwrap();
        let body: Option<Value> = out.body.as_ref().map(|b| serde_json::from_str(b).unwrap());
        s.seen.push((out.method.as_str().into(), out.path.clone(), out.query.clone(), body.clone()));
        let reply = |status: u16, v: Value| Ok(Incoming { status, body: v.to_string().into_bytes() });
        let segs: Vec<&str> = out.path.split('/').collect();
        match (out.method.as_str(), segs.as_slice()) {
            ("GET", ["tasks", "v1", "users", "@me", "lists"]) => {
                reply(200, json!({ "items": [{ "id": "L1", "title": "Made-up list" }, { "id": "L2", "title": "Other made-up list" }] }))
            }
            ("GET", ["tasks", "v1", "lists", _, "tasks"]) => {
                let min = out.query.iter().find(|(k, _)| k == "updatedMin").map(|(_, v)| v[..19].to_string());
                let items: Vec<Value> = s
                    .tasks
                    .iter()
                    .filter(|t| min.as_ref().is_none_or(|m| t["updated"].as_str().unwrap()[..19] >= m[..]))
                    .cloned()
                    .collect();
                reply(200, json!({ "items": items }))
            }
            ("GET", ["tasks", "v1", "lists", _, "tasks", id]) => match s.tasks.iter().find(|t| t["id"] == *id) {
                Some(t) => reply(200, t.clone()),
                None => reply(404, json!({})),
            },
            ("POST", ["tasks", "v1", "lists", _, "tasks"]) => {
                if s.drop_next_post {
                    s.drop_next_post = false;
                    return Err(TransportError::Failed);
                }
                s.next_id += 1;
                let id = format!("T{}", s.next_id);
                let updated = Fake::stamp(&mut s);
                let mut t = body.unwrap();
                t["id"] = json!(id);
                t["status"] = json!("needsAction");
                t["updated"] = json!(updated);
                s.tasks.push(t.clone());
                if s.lose_next_post_reply {
                    s.lose_next_post_reply = false;
                    return Err(TransportError::Failed);
                }
                reply(200, t)
            }
            ("PATCH", ["tasks", "v1", "lists", _, "tasks", id]) => {
                let updated = Fake::stamp(&mut s);
                let Some(t) = s.tasks.iter_mut().find(|t| t["id"] == *id) else { return reply(404, json!({})) };
                for (k, v) in body.unwrap().as_object().unwrap() {
                    t[k] = v.clone();
                }
                t["updated"] = json!(updated);
                reply(200, t.clone())
            }
            _ => reply(400, json!({})),
        }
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
    zone: FixedZone,
}

fn world_with(name: &str, scopes: &str, label: Label) -> World {
    let dir = tmp(name);
    let conn = cid(name);
    open_at(&dir).add_connection(&conn, "google", OWN, label, scopes, NOW - 86_400).unwrap();
    let fake = Fake::default();
    let d = dir.clone();
    let relay = Relay::new(Box::new(fake.clone()), Box::new(Fixedtoken), Box::new(move |id: &str| open_at(&d).may_sync(id)));
    World { conn, dir, fake, relay, zone: FixedZone(SGT) }
}

fn world(name: &str) -> World {
    world_with(name, &format!("openid email {TASKS_SCOPE}"), Label::Personal)
}

/// A world whose list is already linked.
fn linked(name: &str) -> World {
    let w = world(name);
    w.link(LIST).unwrap();
    w
}

impl World {
    fn open(&self) -> Result<Store, TasksError> {
        Ok(open_at(&self.dir))
    }
    fn host<R>(&self, now: i64, f: impl FnOnce(&Host<'_>) -> R) -> R {
        let clock = move || now;
        f(&Host { relay: &self.relay, now: &clock, zone: &self.zone })
    }
    fn link(&self, list: &str) -> Result<(), TasksError> {
        self.host(NOW, |h| tasks::link(&|| self.open(), h, &self.conn, list))
    }
    fn sync_at(&self, manual: bool, now: i64) -> Result<Outcome, TasksError> {
        self.host(now, |h| tasks::sync(&|| self.open(), h, &self.conn, manual))
    }
    fn sync(&self) -> Counts {
        match self.sync_at(true, NOW + 10).unwrap() {
            Outcome::Done(c) => c,
            Outcome::Skipped => panic!("skipped"),
        }
    }
    fn items(&self) -> Vec<companion_shell::store::ItemView> {
        open_at(&self.dir).list_items().unwrap()
    }
    fn item(&self, title: &str) -> companion_shell::store::ItemView {
        self.items().into_iter().find(|i| i.title == title).unwrap_or_else(|| panic!("no item {title}"))
    }
    /// The user types a to-do in the app, at `NOW + 5` (after the list was linked at NOW).
    fn type_todo(&self, title: &str, due_at: Option<i64>) -> i64 {
        let key = format!("todo:typed:{title}");
        let v = companion_shell::today::add_todo(&mut open_at(&self.dir), title, due_at, "personal", true, &key, NOW + 5).unwrap();
        v["added"].as_i64().unwrap()
    }
    fn local(&self, date: &str, hour: u32, minute: u32) -> i64 {
        self.zone.at(companion_shell::rules::Date::parse(date).unwrap(), hour * 60 + minute)
    }
}

// ---------------------------------------------------------------- Done when: add, edit, complete, either place

#[test]
fn a_task_added_in_google_appears_here_with_the_time_it_has_none() {
    let w = linked("add-google");
    w.fake.add("Book the venue", Some("2027-01-20"), false);
    w.fake.add("Buy stamps", None, false);
    let c = w.sync();
    assert_eq!(c.pulled_new, 2);
    let a = w.item("Book the venue");
    assert_eq!(a.state, State::Open);
    assert_eq!(a.due_at, Some(w.local("2027-01-20", 9, 0)), "a date alone is 09:00 on the user's clock");
    assert_eq!(w.item("Buy stamps").due_at, None);
    assert_eq!(a.classification, "personal");
    // Nothing was sent to Google for an item that came from it.
    assert!(!w.fake.methods().iter().any(|m| m != "GET"), "{:?}", w.fake.methods());
}

#[test]
fn a_to_do_added_here_is_made_in_google_once() {
    let w = linked("add-app");
    let id = w.type_todo("Call the plumber", Some(w.local("2027-01-18", 15, 30)));
    let c = w.sync();
    assert_eq!(c.pushed_new, 1);
    let live = w.fake.live();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0]["title"], "Call the plumber");
    assert_eq!(live[0]["due"], "2027-01-18T00:00:00.000Z", "Google gets the date and not the time");
    // The link is saved, so a second and a third sync send nothing.
    w.fake.clear_seen();
    for _ in 0..2 {
        let c = w.sync();
        assert_eq!((c.pushed_new, c.pushed_changed, c.pulled_new, c.pulled_changed), (0, 0, 0, 0));
    }
    assert_eq!(w.fake.live().len(), 1, "one copy");
    assert!(!w.fake.methods().iter().any(|m| m == "POST" || m == "PATCH"));
    assert_eq!(w.items().iter().filter(|i| i.id == id).count(), 1);
    assert_eq!(w.items().len(), 1, "the pull did not make a second item for the task this one made");
}

#[test]
fn an_edit_in_the_app_reaches_google_and_only_the_changed_fields_are_sent() {
    let w = linked("edit-app");
    let id = w.type_todo("Call the plumber", Some(w.local("2027-01-18", 15, 30)));
    w.sync();
    let tid = w.fake.live()[0]["id"].as_str().unwrap().to_string();
    open_at(&w.dir).edit_todo(id, Some("Call the electrician"), None, Via::Shell, NOW + 20).unwrap();
    w.fake.clear_seen();
    let c = w.sync();
    assert_eq!(c.pushed_changed, 1);
    assert_eq!(w.fake.get(&tid)["title"], "Call the electrician");
    let patches: Vec<Value> = w.fake.0.lock().unwrap().seen.iter().filter(|s| s.0 == "PATCH").filter_map(|s| s.3.clone()).collect();
    assert_eq!(patches, vec![json!({ "title": "Call the electrician" })], "the date was not sent again");
    // A date change in the app sends the date.
    open_at(&w.dir).edit_todo(id, None, Some(w.local("2027-01-25", 15, 30)), Via::Shell, NOW + 30).unwrap();
    w.sync();
    assert_eq!(w.fake.get(&tid)["due"], "2027-01-25T00:00:00.000Z");
    // Changing only the time of day changes nothing in Google: it keeps no time.
    w.fake.clear_seen();
    open_at(&w.dir).edit_todo(id, None, Some(w.local("2027-01-25", 17, 0)), Via::Shell, NOW + 40).unwrap();
    let c = w.sync();
    assert_eq!(c.pushed_changed, 0);
    assert!(!w.fake.methods().iter().any(|m| m == "PATCH"));
}

#[test]
fn an_edit_in_google_reaches_the_app_and_a_date_change_keeps_the_local_time() {
    let w = linked("edit-google");
    let t = w.fake.add("Book the venue", Some("2027-01-20"), false);
    w.sync();
    // The user sets their own time here: 15:30.
    let id = w.item("Book the venue").id;
    open_at(&w.dir).edit_todo(id, None, Some(w.local("2027-01-20", 15, 30)), Via::Shell, NOW + 12).unwrap();
    w.sync();
    assert_eq!(w.fake.get(&t)["due"], "2027-01-20T00:00:00.000Z");
    // Google moves the date and renames the task.
    w.fake.edit(&t, "due", json!("2027-01-27"));
    w.fake.edit(&t, "title", json!("Book the big venue"));
    let c = w.sync();
    assert_eq!(c.pulled_changed, 1);
    let i = w.item("Book the big venue");
    assert_eq!(i.due_at, Some(w.local("2027-01-27", 15, 30)), "the date moved and the time stayed");
    // Google clears the date: the item has none either.
    w.fake.0.lock().unwrap().tasks.iter_mut().find(|x| x["id"] == t.as_str()).unwrap().as_object_mut().unwrap().remove("due");
    w.fake.edit(&t, "notes", json!("x")); // bumps `updated`
    w.sync();
    assert_eq!(w.item("Book the big venue").due_at, None);
}

#[test]
fn completing_in_either_place_syncs_and_a_reopening_does_too() {
    let w = linked("complete");
    let a = w.fake.add("From Google", None, false);
    let id = w.type_todo("From the app", None);
    w.sync();
    let b = w.fake.live().iter().find(|t| t["title"] == "From the app").unwrap()["id"].as_str().unwrap().to_string();
    // Done in Google.
    w.fake.edit(&a, "status", json!("completed"));
    // Done in the app.
    open_at(&w.dir).apply(id, ItemEvent::Done, Via::Shell, None, NOW + 30).unwrap();
    let c = w.sync();
    assert_eq!((c.pulled_changed, c.pushed_changed), (1, 1));
    assert_eq!(w.item("From Google").state, State::Done);
    assert_eq!(w.fake.get(&b)["status"], "completed");
    // Reopened in Google, undone in the app.
    w.fake.edit(&a, "status", json!("needsAction"));
    open_at(&w.dir).apply(id, ItemEvent::Undo, Via::Shell, None, NOW + 60).unwrap();
    w.sync();
    assert_eq!(w.item("From Google").state, State::Open);
    assert_eq!(w.fake.get(&b)["status"], "needsAction");
    assert_eq!(w.item("From the app").state, State::Open);
}

#[test]
fn a_change_on_both_sides_to_different_values_is_a_conflict_and_nothing_is_overwritten() {
    let w = linked("conflict");
    let t = w.fake.add("Plan the trip", None, false);
    w.sync();
    let id = w.item("Plan the trip").id;
    open_at(&w.dir).edit_todo(id, Some("Plan the trip to Penang"), None, Via::Shell, NOW + 20).unwrap();
    w.fake.edit(&t, "title", json!("Plan the trip to Ipoh"));
    for _ in 0..2 {
        let c = w.sync();
        assert_eq!(c.conflicts, 1);
        assert_eq!(w.fake.get(&t)["title"], "Plan the trip to Ipoh", "Google's value stays");
        assert_eq!(w.items()[0].title, "Plan the trip to Penang", "so does the app's");
    }
    // Both sides make the same change: no conflict, they agree.
    w.fake.edit(&t, "title", json!("Plan the trip to Penang"));
    let c = w.sync();
    assert_eq!(c.conflicts, 0);
}

#[test]
fn a_task_deleted_in_google_dismisses_the_item_and_the_sync_never_sends_a_delete() {
    let w = linked("deleted");
    let a = w.fake.add("Gone soon", None, false);
    let b = w.fake.add("Gone quietly", None, false);
    w.sync();
    w.fake.delete(&a);
    let c = w.sync();
    assert_eq!(c.gone, 1);
    assert_eq!(w.item("Gone soon").state, State::Dismissed);
    // A task missing from the full listing counts as deleted (decision 0017 section 3).
    w.fake.0.lock().unwrap().tasks.retain(|t| t["id"] != b.as_str());
    w.fake.add("Another", None, false);
    let c = w.sync();
    assert_eq!(c.gone, 1);
    assert_eq!(w.item("Gone quietly").state, State::Dismissed);
    assert!(!w.fake.methods().iter().any(|m| m == "DELETE"));
}

// ---------------------------------------------------------------- Done when: a crash mid-push leaves one copy

#[test]
fn a_crash_after_google_took_the_insert_leaves_one_copy() {
    let w = linked("crash-after");
    w.type_todo("Order the cake", Some(w.local("2027-01-30", 10, 0)));
    w.fake.0.lock().unwrap().lose_next_post_reply = true;
    let c = w.sync();
    assert_eq!(c.failed, 1, "the shell never saw the reply");
    assert_eq!(w.fake.live().len(), 1, "Google has the task");
    assert_eq!(open_at(&w.dir).tasks_pending(&w.conn).unwrap().len(), 1, "and the row to recover from is there");
    // The next sync finds the task by title and date and links it. It does not send again.
    for _ in 0..3 {
        w.sync();
        assert_eq!(w.fake.live().len(), 1, "one copy in Google");
        assert_eq!(w.items().len(), 1, "one item here");
        assert!(open_at(&w.dir).tasks_pending(&w.conn).unwrap().is_empty());
    }
    assert_eq!(w.fake.methods().iter().filter(|m| *m == "POST").count(), 1);
}

#[test]
fn a_crash_before_google_took_the_insert_sends_it_again_once() {
    let w = linked("crash-before");
    w.type_todo("Order the cake", None);
    w.fake.0.lock().unwrap().drop_next_post = true;
    assert_eq!(w.sync().failed, 1);
    assert!(w.fake.live().is_empty());
    let c = w.sync();
    assert_eq!(c.pushed_new, 1);
    assert_eq!(w.fake.live().len(), 1);
    assert_eq!(w.sync().pushed_new, 0);
    assert_eq!(w.fake.live().len(), 1);
}

#[test]
fn an_insert_that_cannot_be_told_apart_waits_for_the_user_and_is_not_sent_again() {
    let w = linked("ambiguous");
    w.type_todo("Order the cake", None);
    w.fake.0.lock().unwrap().lose_next_post_reply = true;
    w.sync();
    // Someone made a task with the same words in Google too, in the same minute.
    w.fake.add("Order the cake", None, false);
    let c = w.sync();
    assert_eq!(c.ambiguous, 1);
    assert_eq!(w.fake.live().len(), 2, "nothing was sent");
    assert_eq!(w.items().len(), 1, "and no second item was made for either task");
    let c = w.sync();
    assert_eq!(c.ambiguous, 1);
    assert_eq!(w.fake.live().len(), 2);
    assert_eq!(open_at(&w.dir).tasks_view_json(&w.conn).unwrap()["waiting"], 1);
}

#[test]
fn a_push_that_runs_twice_converges() {
    let w = linked("replay");
    let id = w.type_todo("Replay me", None);
    w.sync();
    open_at(&w.dir).edit_todo(id, Some("Replayed"), None, Via::Shell, NOW + 20).unwrap();
    // The PATCH lands but the note of it is lost: put the agreed value back, as a crash before the write would.
    w.sync();
    let tid = w.fake.live()[0]["id"].as_str().unwrap().to_string();
    {
        let side = rusqlite::Connection::open(w.dir.join("store.db")).unwrap();
        side.pragma_update(None, "key", format!("x'{}'", "03".repeat(32))).unwrap();
        side.execute("UPDATE task_links SET g_title = 'Replay me'", []).unwrap();
    }
    let c = w.sync();
    assert_eq!(c.conflicts, 0, "Google already holds the item's value: the sync just agrees");
    assert_eq!(w.fake.get(&tid)["title"], "Replayed");
    assert_eq!(w.fake.live().len(), 1);
}

// ---------------------------------------------------------------- Done when: only the account and list you pick

#[test]
fn only_the_picked_list_is_ever_read_or_written() {
    let w = world("one-list");
    // A list the account does not have cannot be linked.
    assert_eq!(w.link("NOPE").unwrap_err(), TasksError::NoSuchList);
    assert!(open_at(&w.dir).tasks_link(&w.conn).unwrap().is_none());
    // Nothing syncs before a list is picked.
    assert_eq!(w.sync_at(true, NOW).unwrap_err(), TasksError::NotLinked);
    w.link(LIST).unwrap();
    assert_eq!(w.link("L2").unwrap_err(), TasksError::Store, "one list per account: unlink first");
    w.fake.add("In the list", None, false);
    w.sync();
    // The relay serves the linked list and no other, whatever is asked of it.
    w.fake.clear_seen();
    for method in ["GET", "POST"] {
        let r = w.relay.handle(&json!({ "connection": w.conn, "method": method, "host": "tasks.googleapis.com", "path": "tasks/v1/lists/L2/tasks", "body": { "title": "x" } }));
        assert_eq!(r["ok"], json!(false), "{method}");
    }
    assert_eq!(w.fake.requests(), 0);
    for (_, path, ..) in w.fake.0.lock().unwrap().seen.iter() {
        assert!(!path.contains("L2"), "{path}");
    }
}

#[test]
fn a_work_account_a_paused_switch_and_a_missing_scope_each_stop_the_sync() {
    let work = world_with("work", &format!("openid email {TASKS_SCOPE}"), Label::Work);
    assert_eq!(work.sync_at(true, NOW).unwrap_err(), TasksError::Off);
    assert_eq!(work.link(LIST).unwrap_err(), TasksError::Off);
    assert_eq!(work.fake.requests(), 0);

    let bare = world_with("no-scope", "openid email", Label::Personal);
    assert_eq!(bare.link(LIST).unwrap_err(), TasksError::NoTasksAccess);
    assert_eq!(bare.fake.requests(), 0);

    let w = linked("paused");
    open_at(&w.dir).set_paused(true, NOW).unwrap();
    w.fake.clear_seen();
    assert_eq!(w.sync_at(true, NOW + 1).unwrap_err(), TasksError::Off);
    assert_eq!(w.fake.requests(), 0);
}

#[test]
fn an_event_triggered_sync_is_skipped_within_five_minutes_and_a_manual_one_is_not() {
    let w = linked("gap");
    w.sync_at(true, NOW + 10).unwrap();
    w.fake.clear_seen();
    assert_eq!(w.sync_at(false, NOW + 100).unwrap(), Outcome::Skipped);
    assert_eq!(w.fake.requests(), 0);
    assert!(matches!(w.sync_at(true, NOW + 100).unwrap(), Outcome::Done(_)));
    assert!(matches!(w.sync_at(false, NOW + 10 + tasks::MIN_GAP_SECS + 200).unwrap(), Outcome::Done(_)));
}

#[test]
fn only_the_users_own_edits_and_to_dos_reach_google() {
    use companion_shell::store::{Action, ItemDraft, Origin, Owner, Kind};
    let w = linked("own-only");
    // Typed before the list was linked: not sent.
    {
        let mut s = open_at(&w.dir);
        let d = |title: &'static str, key: &'static str, rule: &'static str, origin: Origin| ItemDraft {
            kind: Kind::Todo, title, why: "Made-up", rule, owner: Owner::Me, account: None, external: None, subject: None, dedupe_key: key,
            due_at: None, action: Action::None, classification: "personal", origin,
        };
        s.upsert_item(&d("Typed long ago", "k1", "typed", Origin::Typed), Via::Shell, NOW - 1000).unwrap();
        // After the link, but not typed by the user.
        s.upsert_item(&d("Made by a rule", "k2", "typed", Origin::Typed), Via::Rule, NOW + 5).unwrap();
        s.upsert_item(&d("Proposed by the assistant", "k3", "typed", Origin::Proposed), Via::Assistant, NOW + 5).unwrap();
        let id = s.list_items().unwrap().into_iter().find(|i| i.title == "Proposed by the assistant").unwrap().id;
        s.apply(id, ItemEvent::Accept, Via::Shell, None, NOW + 6).unwrap();
    }
    w.type_todo("Typed now", None);
    let c = w.sync();
    assert_eq!(c.pushed_new, 1);
    let titles: Vec<String> = w.fake.live().iter().map(|t| t["title"].as_str().unwrap().to_string()).collect();
    assert_eq!(titles, ["Typed now"]);
    // A rule closing a linked item is not the user completing it.
    let id = w.item("Typed now").id;
    open_at(&w.dir).apply(id, ItemEvent::Dismiss, Via::Rule, Some("test"), NOW + 50).unwrap();
    w.fake.clear_seen();
    w.sync();
    assert!(!w.fake.methods().iter().any(|m| m == "PATCH" || m == "POST"));
}

#[test]
fn a_second_account_sends_nothing_unless_the_user_moves_new_to_dos_to_it() {
    let w = linked("sender-a");
    let dir = w.dir.clone();
    let other = cid("sender-b");
    open_at(&dir).add_connection(&other, "google", "bo@example.com", Label::Personal, &format!("openid email {TASKS_SCOPE}"), NOW - 5).unwrap();
    open_at(&dir).link_tasks_list(&other, "L1", "Made-up list", NOW).unwrap();
    assert!(open_at(&dir).tasks_link(&w.conn).unwrap().unwrap().sends_new);
    assert!(!open_at(&dir).tasks_link(&other).unwrap().unwrap().sends_new);
    assert!(open_at(&dir).tasks_unsent(&other).unwrap().is_empty());
    w.type_todo("Where does this go", None);
    assert_eq!(open_at(&dir).tasks_unsent(&w.conn).unwrap().len(), 1);
    open_at(&dir).set_tasks_sender(&other).unwrap();
    assert_eq!(open_at(&dir).tasks_unsent(&w.conn).unwrap().len(), 0);
    assert_eq!(open_at(&dir).tasks_unsent(&other).unwrap().len(), 1);
}

// ---------------------------------------------------------------- Done when: filtered before any model call

#[test]
fn task_text_is_filtered_before_any_model_can_see_it() {
    let w = linked("filter");
    w.fake.add("Lunch with the family", None, false);
    w.fake.add("Send the draft to lee@moe.gov.sg", None, false);
    w.fake.add("Secret santa", None, false);
    w.fake.add("Review (Official – Closed) paper", None, false);
    w.sync();
    assert_eq!(w.item("Lunch with the family").classification, "personal");
    for held in ["Send the draft to lee@moe.gov.sg", "Secret santa", "Review (Official – Closed) paper"] {
        assert_eq!(w.item(held).classification, "unknown", "{held}: above every ceiling, so no route takes it");
    }
    // A rename in Google that adds a marking moves the item to `unknown`, and a clean one moves it back.
    let t = w.fake.live()[0]["id"].as_str().unwrap().to_string();
    w.fake.edit(&t, "title", json!("Lunch (Restricted)"));
    w.sync();
    assert_eq!(w.item("Lunch (Restricted)").classification, "unknown");
    w.fake.edit(&t, "title", json!("Lunch again"));
    w.sync();
    assert_eq!(w.item("Lunch again").classification, "personal");
    // The filter itself, for any caller that would send text to a model.
    assert!(tasks::model_text("buy milk", &[]).is_ok());
    assert_eq!(tasks::model_text("mail pat@moe.gov.sg", &[]), Err(tasks::Withheld::Address));
    assert_eq!(tasks::model_text("mail pat@example.org", &["example.org".to_string()]), Err(tasks::Withheld::Address));
    assert_eq!(tasks::model_text("OFFICIAL [CLOSED]", &[]), Err(tasks::Withheld::Marking));
    assert_eq!(tasks::model_text("official-closed", &[]), Err(tasks::Withheld::Marking));
    assert_eq!(tasks::model_text("Confidential", &[]), Err(tasks::Withheld::Marking));
    // The assistant starts only its own tasks: an item from Google is refused, so its text never reaches the model.
    let id = w.item("Lunch again").id;
    let press = companion_shell::store::UserStart::from_start_button();
    assert!(companion_shell::assistant::begin(&mut open_at(&w.dir), id, press, NOW + 99).is_err());
}

#[test]
fn the_sync_has_no_path_to_a_model() {
    // #312 item 4: every background model call goes through `Gate::model_call`. Google Tasks makes none, and its
    // code may reach only what a Tasks sync needs: an allowlist, so a new way to a model fails here.
    for file in ["src/connectors/tasks.rs", "src/store/tasks.rs"] {
        let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(file)).unwrap();
        let code: String = src.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
        let allowed = ["rules", "store", "relay", "blocked", "TASKS_SCOPE", "calendar", "oauth", "items"];
        for prefix in ["crate::", "super::", "companion_shell::"] {
            for (at, _) in code.match_indices(prefix) {
                let rest = &code[at + prefix.len()..];
                let names: Vec<String> = match rest.strip_prefix('{') {
                    Some(list) => list.split('}').next().unwrap().split(',').map(|n| n.trim().to_string()).collect(),
                    None => vec![rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect()],
                };
                for ident in names {
                    let top = ident.split("::").next().unwrap().to_string();
                    assert!(
                        allowed.contains(&top.as_str()) || ["Agreed", "LinkedItem", "Reconciled", "State", "Store", "Action", "ItemDraft", "ItemEvent", "Kind", "Origin", "Owner", "Result", "StoreError", "Via", "apply_in", "upsert_in"].contains(&top.as_str()),
                        "{file} reaches `{prefix}{ident}`"
                    );
                }
            }
        }
        let lower = code.to_lowercase();
        for banned in ["gate", "model_call", "service", "adapter", "background", "mail_runtime", "gmail", "stdio", "command::new", "chat", "std::net", "ureq"] {
            assert!(!lower.contains(banned), "{file} mentions {banned}");
        }
    }
}

// ---------------------------------------------------------------- delete and disconnect rules

#[test]
fn a_delete_is_refused_by_the_relay_without_an_approval() {
    let w = linked("no-delete");
    let t = w.fake.add("Keep me", None, false);
    w.sync();
    w.fake.clear_seen();
    let r = w.relay.handle(&json!({ "connection": w.conn, "method": "DELETE", "host": "tasks.googleapis.com", "path": format!("tasks/v1/lists/L1/tasks/{t}") }));
    assert_eq!(r["ok"], json!(false));
    assert_eq!(w.fake.requests(), 0);
    assert_eq!(w.fake.live().len(), 1);
}

#[test]
fn disconnecting_removes_what_came_from_google_and_keeps_the_users_own_to_dos_unlinked() {
    let w = linked("disconnect");
    w.fake.add("From Google", None, false);
    w.type_todo("From the app", None);
    w.sync();
    assert_eq!(w.items().len(), 2);
    let mut s = open_at(&w.dir);
    s.remove_connection(&w.conn, true, NOW + 100).unwrap();
    let items = s.list_items().unwrap();
    assert_eq!(items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["From the app"]);
    assert!(s.tasks_link(&w.conn).unwrap().is_none());
    assert!(s.tasks_linked_ids(&w.conn).unwrap().is_empty());
    assert_eq!(w.fake.live().len(), 2, "Google is untouched");
}

#[test]
fn unlinking_the_list_removes_what_came_from_it_and_the_purge_unlinks_without_touching_google() {
    let w = linked("unlink");
    w.fake.add("From Google", None, false);
    let id = w.type_todo("From the app", None);
    w.sync();
    // The retention purge of a done item drops its link and sends nothing.
    open_at(&w.dir).apply(id, ItemEvent::Done, Via::Shell, None, NOW + 20).unwrap();
    w.sync();
    w.fake.clear_seen();
    open_at(&w.dir).purge_items(NOW + 200 * 86_400, 90).unwrap();
    assert_eq!(open_at(&w.dir).tasks_linked_ids(&w.conn).unwrap().len(), 1, "only the item still held keeps its link");
    assert!(!w.fake.methods().iter().any(|m| m == "DELETE"));
    let removed = open_at(&w.dir).unlink_tasks_list(&w.conn, NOW + 300).unwrap();
    assert_eq!(removed, 1);
    assert!(open_at(&w.dir).tasks_link(&w.conn).unwrap().is_none());
    assert_eq!(w.fake.live().len(), 2);
}

// ---------------------------------------------------------------- the edit itself

#[test]
fn only_the_officer_edits_an_open_to_do_they_own() {
    let w = linked("edit-rules");
    let id = w.type_todo("Mine", None);
    let mut s = open_at(&w.dir);
    assert!(s.edit_todo(id, Some("  "), None, Via::Shell, NOW).is_err(), "no empty title");
    assert!(s.edit_todo(id, None, None, Via::Shell, NOW).is_err(), "nothing to change");
    assert!(s.edit_todo(id, Some("x"), None, Via::Assistant, NOW).is_err());
    assert!(s.edit_todo(id, Some("x"), None, Via::Rule, NOW).is_err());
    assert!(s.edit_todo(id, Some("x"), None, Via::Sync, NOW).is_err());
    s.edit_todo(id, Some("  Renamed  "), None, Via::Shell, NOW + 1).unwrap();
    assert_eq!(s.list_items().unwrap()[0].title, "Renamed");
    s.apply(id, ItemEvent::Done, Via::Shell, None, NOW + 2).unwrap();
    assert!(s.edit_todo(id, Some("again"), None, Via::Shell, NOW + 3).is_err(), "a closed item is not edited");
}
