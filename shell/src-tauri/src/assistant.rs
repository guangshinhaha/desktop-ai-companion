//! Tasks for the assistant (#171, TD 2A and 2I). The officer gives it a task and it waits. It starts only when
//! the officer presses Start: [`Store::start_work`] needs a [`UserStart`], and only the Start command in
//! `lib.rs` makes one. The draft goes through the chat adapter alone, with the item's own classification and
//! no tools, and is kept in the app. Nothing here sends or changes anything outside the app (M1 has no path
//! that could). Item text is personal data: no error or note here carries it.

use crate::chat::{self, SendError, Service};
use crate::store::{Action, ItemDraft, Origin, Owner, State, Store, UserStart, Via, WorkEnd};
use serde_json::{json, Value};

/// What the assistant is asked, around the officer's words. The reply is a draft the officer reads here.
fn request(title: &str) -> String {
    format!("Draft this for me, in plain words. Do not send it anywhere. The task: {title}")
}

/// Adds a task for the assistant. It is open and `not_started`: it waits for Start. Typed by the officer
/// (`Via::Shell`), so nothing here is a proposal and nothing runs.
pub fn add_task(store: &mut Store, title: &str, classification: &str, key: &str, now: i64) -> Result<Value, String> {
    let title = title.trim();
    if title.is_empty() {
        return Err("a task needs a title".into());
    }
    // Nothing chosen is `unknown`, which the adapter treats as above every ceiling, so the task would fail.
    let classification = if classification.is_empty() { "unknown" } else { classification };
    if classification != "unknown" && !chat::LEVELS.contains(&classification) {
        return Err("unknown classification".into());
    }
    let draft = ItemDraft {
        kind: crate::store::Kind::Todo,
        title,
        why: "You gave this to the assistant",
        rule: "assistant_task",
        owner: Owner::Assistant,
        account: None,
        external: None,
        subject: None,
        dedupe_key: key,
        due_at: None,
        action: Action::None,
        classification,
        origin: Origin::Typed,
    };
    let id = store.upsert_item(&draft, Via::Shell, now).map_err(|e| e.to_string())?;
    Ok(json!({ "added": id }))
}

/// The officer pressed Start: the task is `working` now. Returns what the run needs. Refused for a task
/// that is not open and not started, so a second press, a finished task and a closed task do nothing.
pub fn begin(store: &mut Store, id: i64, press: UserStart, now: i64) -> Result<(String, String), String> {
    let item = store
        .list_items()
        .map_err(|e| e.to_string())?
        .into_iter()
        .find(|i| i.id == id && i.owner == Owner::Assistant && i.state == State::Open)
        .ok_or("no such open task")?;
    store.start_work(id, press, now).map_err(|e| e.to_string())?;
    Ok((item.title, item.classification))
}

fn note(e: &SendError) -> &'static str {
    e.kind()
}

/// Runs a started task through the chat adapter and ends it: `ready` with its draft, or `failed`. The only call
/// it makes is `service.chat` (a test holds it to that). Whatever happens, even a panic in the service, the task
/// leaves `working`: a crash shows failed, not working.
pub fn run(store: &mut Store, service: &dyn Service, id: i64, title: &str, classification: &str, now: i64) {
    let body = json!({ "classification": classification, "messages": [{ "role": "user", "content": request(title) }] });
    let mut draft = String::new();
    let called = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| service.chat(&body, &mut |t| draft.push_str(t))));
    // The reply may carry a suggested to-do (chat does); a task ignores it. Only the draft is kept.
    let (end, output, why) = match called {
        Ok(Ok(_)) if !draft.trim().is_empty() => (WorkEnd::Ready, Some(draft.as_str()), None),
        Ok(Ok(_)) => (WorkEnd::Failed, None, Some("empty_reply")),
        Ok(Err(e)) => (WorkEnd::Failed, None, Some(note(&e))),
        Err(_) => (WorkEnd::Failed, None, Some("interrupted")),
    };
    finish(store, id, end, output, why, now);
}

/// Ends the task, trying once more if the write fails (a busy store). If both fail, the launch sweep sets the
/// task failed next time, so it never stays `working` for good.
pub fn finish(store: &mut Store, id: i64, end: WorkEnd, output: Option<&str>, why: Option<&str>, now: i64) {
    let _ = retry_once(std::time::Duration::from_millis(500), || store.finish_work(id, end, output, why, now));
}

/// Runs `write`; if it fails, waits and runs it once more. Returns the last result.
pub fn retry_once<T, E>(wait: std::time::Duration, mut write: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    match write() {
        Ok(v) => Ok(v),
        Err(_) => {
            std::thread::sleep(wait);
            write()
        }
    }
}

/// The key for a task the officer types. A clock before 1970 gives no unique key, and a repeated key would
/// overwrite an earlier task, so it is an error, never 0.
pub fn typed_key(clock: Result<std::time::Duration, std::time::SystemTimeError>) -> Result<String, String> {
    let nanos = clock.map_err(|_| "the clock is not set".to_string())?.as_nanos();
    Ok(format!("assistant:typed:{nanos}"))
}

/// The plain sentence for why a task failed.
pub fn failed_plain(note: &str) -> &'static str {
    match note {
        "interrupted" => "The app closed while this was running, so it stopped. Nothing was sent anywhere.",
        "above_ceiling" => "This task is classified higher than the model is cleared for, so it was not sent.",
        "empty_reply" => "The assistant gave no draft.",
        "unreachable" | "not_configured" => "Could not reach the assistant. Nothing was sent anywhere.",
        _ => "The assistant could not finish this. Nothing was sent anywhere.",
    }
}
