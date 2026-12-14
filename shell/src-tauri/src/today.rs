//! What the canvas asks of the item list (#163, TD 2B and 2D): read it, add a typed to-do, and act
//! on one row. Every change is the officer's (`Via::Shell`). Item text is personal data: it goes to
//! the canvas only, and no error here carries it.

use crate::store::{same_title, Action, ItemDraft, ItemEvent, ItemView, Kind, Origin, Owner, State, Store, Via, Work};
use serde_json::{json, Value};

/// A snooze whose time has passed.
fn woke(item: &ItemView, now: i64) -> bool {
    item.state == State::Snoozed && item.snooze_until.is_some_and(|t| t <= now)
}

fn closed_why(item: &ItemView) -> Option<String> {
    // The store requires a reason when a rule or the assistant closes an item, so none means the officer did.
    let by_officer = match item.state {
        State::Done => "You marked this done",
        State::Dismissed => "You dismissed this",
        State::Expired => "This expired",
        _ => return None,
    };
    Some(item.close_reason.clone().unwrap_or_else(|| by_officer.into()))
}

/// Why an assistant task failed, in plain words (#171). Only a failed task has one.
fn work_note(store: &Store, item: &ItemView) -> Option<&'static str> {
    if item.work != Some(Work::Failed) {
        return None;
    }
    let note = store.work_note(item.id).ok().flatten()?;
    Some(crate::assistant::failed_plain(&note))
}

/// Every item that still has its text. Reading writes nothing: a snooze whose time has passed is
/// shown as open and stays stored as snoozed until the officer acts on it.
pub fn list(store: &Store, now: i64) -> Result<Vec<Value>, String> {
    let items = store.list_items().map_err(|e| e.to_string())?;
    // A later reply in a mail thread adds a note and closes nothing (#174). Only the prototype has them.
    #[cfg(feature = "prototype")]
    let notes = store.latest_notes().map_err(|e| e.to_string())?;
    // The to-dos that have a Google task, so the page offers "delete in Google too" on those and no others (#178).
    #[cfg(feature = "prototype")]
    let google = store.tasks_linked_items().map_err(|e| e.to_string())?;
    Ok(items
        .iter()
        .map(|i| {
            #[cfg(feature = "prototype")]
            let note = notes.get(&i.id).cloned();
            #[cfg(not(feature = "prototype"))]
            let note: Option<String> = None;
            #[cfg(feature = "prototype")]
            let linked = google.contains(&i.id);
            #[cfg(not(feature = "prototype"))]
            let linked = false;
            let woken = woke(i, now);
            let state = if woken { State::Open } else { i.state };
            json!({
                "id": i.id, "kind": i.kind.as_str(), "title": i.title, "why": i.why,
                "owner": i.owner.as_str(), "work": i.work.map(|w| w.as_str()), "state": state.as_str(),
                "due_at": i.due_at, "snooze_until": i.snooze_until, "close_reason": i.close_reason,
                "closed_why": closed_why(i), "woke": woken, "work_note": work_note(store, i), "note": note, "google": linked,
                // The article address of an update (#181), shown as text and opened by id, never by this string.
                "link": match &i.action { Action::OpenLink(l) => Some(l.as_str()), _ => None },
                // What an idea offers: a word from the closed set and the to-do it acts on.
                "action": match &i.action { Action::SetSchedule(_) => "set_schedule", _ => "none" },
                "action_ref": match &i.action { Action::SetSchedule(r) => json!(r), _ => Value::Null },
            })
        })
        .collect())
}

/// Adds a to-do the officer typed and confirmed. `{"duplicate":true}`, and nothing written, when a
/// to-do with the same title is not yet closed and `allow_duplicate` is off.
pub fn add_todo(
    store: &mut Store,
    title: &str,
    due_at: Option<i64>,
    classification: &str,
    allow_duplicate: bool,
    key: &str,
    now: i64,
) -> Result<Value, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("a to-do needs a title".into());
    }
    // Nothing chosen is `unknown`, which TD 2A treats as above every ceiling.
    let classification = if classification.is_empty() { "unknown" } else { classification };
    if classification != "unknown" && !crate::chat::LEVELS.contains(&classification) {
        return Err("unknown classification".into());
    }
    if !allow_duplicate {
        let wanted = same_title(title);
        let items = store.list_items().map_err(|e| e.to_string())?;
        if items.iter().any(|i| {
            i.kind == Kind::Todo
                && matches!(i.state, State::Proposed | State::Open | State::Snoozed)
                && same_title(&i.title) == wanted
        }) {
            return Ok(json!({ "duplicate": true }));
        }
    }
    let draft = ItemDraft {
        kind: Kind::Todo,
        title,
        why: "You added this",
        rule: "typed",
        owner: Owner::Me,
        account: None,
        external: None,
        subject: None,
        dedupe_key: key,
        due_at,
        action: Action::None,
        classification,
        origin: Origin::Typed,
    };
    let id = store.upsert_item(&draft, Via::Shell, now).map_err(|e| e.to_string())?;
    Ok(json!({ "added": id }))
}

/// The officer edits a to-do's title or time (#177). `Ok({"edited": id})`.
pub fn edit_todo(store: &mut Store, id: i64, title: Option<&str>, due_at: Option<i64>, now: i64) -> Result<Value, String> {
    store.edit_todo(id, title, due_at, Via::Shell, now).map_err(|e| e.to_string())?;
    Ok(json!({ "edited": id }))
}

/// One step on one row: `done`, `dismiss`, `accept`, `snooze` (with `until`) or `undo`.
/// Returns the new state.
pub fn act(store: &mut Store, id: i64, action: &str, until: Option<i64>, now: i64) -> Result<Value, String> {
    act_muting(store, id, action, until, now).map(|(value, _)| value)
}

/// [`act`], also saying whether this action muted the item's series (for the usage count).
pub fn act_muting(
    store: &mut Store,
    id: i64,
    action: &str,
    until: Option<i64>,
    now: i64,
) -> Result<(Value, bool), String> {
    let item = store
        .list_items()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|i| i.id == id)
        .ok_or("no such item")?;
    let event = match action {
        "done" => ItemEvent::Done,
        "dismiss" => ItemEvent::Dismiss,
        "accept" => ItemEvent::Accept,
        "snooze" => {
            let until = until.filter(|t| *t > now).ok_or("a snooze needs a time ahead")?;
            // The state table has no proposed to snoozed move, and an update (#181) is read, not answered:
            // snoozing a proposed one accepts it first. A proposed item of any other kind still refuses.
            if item.state == State::Proposed && item.kind == Kind::Update {
                store.apply(id, ItemEvent::Accept, Via::Shell, None, now).map_err(|e| e.to_string())?;
            }
            // The list showed it as open, so wake it first. A crash between the two leaves it open.
            if woke(&item, now) {
                store.apply(id, ItemEvent::Wake, Via::Shell, None, now).map_err(|e| e.to_string())?;
            }
            ItemEvent::Snooze { until }
        }
        // Undoing a snooze is waking it; the store's undo covers done and dismissed.
        "undo" if item.state == State::Snoozed => ItemEvent::Wake,
        "undo" => ItemEvent::Undo,
        _ => return Err("not an action".into()),
    };
    let (state, muted) = store.apply_muting(id, event, Via::Shell, None, now).map_err(|e| e.to_string())?;
    Ok((json!({ "state": state.as_str() }), muted))
}
