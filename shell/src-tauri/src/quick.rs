//! The quick-capture panel's state (#255, decision 0018). The prototype's menu-bar icon and Cmd+Shift+Space open
//! a small panel with one input. The panel's web view is destroyed when it loses focus, so what the officer has
//! typed is kept here, in memory only: nothing in this file reaches disk, the chat engine or the network.
//! Compiled in both builds like `card.rs`, so the officer build can test it; only the prototype's commands use it.

use serde_json::{json, Map, Value};
use std::sync::Mutex;
use tauri::{Emitter, Runtime};

/// Longest typed line accepted. The page's input has the same `maxlength`, so Rust never refuses what it lets in.
pub const MAX_LINE: usize = 2000;

/// Where the draft's date came from. A date read from the line is read again as the line changes; a picked one
/// stays only while the line has no date of its own. The date is kept as a time, never worked out again on
/// reopening: "tomorrow 5pm" typed on Monday must not become Wednesday when the panel reopens on Tuesday.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftDue {
    /// What `parseTodo` read as the line was typed.
    FromLine(Option<i64>),
    /// Chosen in the panel. Nothing means "no date".
    Picked(Option<i64>),
}

/// What the panel keeps between its closing and its reopening.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickDraft {
    pub line: String,
    pub due: DraftDue,
}

impl QuickDraft {
    /// Checks a draft from the page at the boundary. An empty line clears the draft, so it returns `None`.
    /// Anything off is refused with a reason, and unknown fields are refused.
    pub fn from_json(v: &Value) -> Result<Option<QuickDraft>, String> {
        let o = v.as_object().ok_or("the draft must be an object")?;
        if let Some(k) = o.keys().find(|k| !["line", "from", "due"].contains(&k.as_str())) {
            return Err(format!("unknown field {k}"));
        }
        let line = o.get("line").and_then(Value::as_str).ok_or("the line must be text")?;
        if line.chars().count() > MAX_LINE {
            return Err("the line is too long".into());
        }
        let due = match o.get("due") {
            None | Some(Value::Null) => None,
            Some(d) => Some(d.as_i64().ok_or("due must be a whole number")?),
        };
        let due = match o.get("from").and_then(Value::as_str) {
            Some("line") => DraftDue::FromLine(due),
            Some("picked") => DraftDue::Picked(due),
            _ => return Err("from must be \"line\" or \"picked\"".into()),
        };
        if line.trim().is_empty() {
            return Ok(None);
        }
        Ok(Some(QuickDraft { line: line.to_string(), due }))
    }

    pub fn to_json(&self) -> Value {
        let (from, due) = match self.due {
            DraftDue::FromLine(d) => ("line", d),
            DraftDue::Picked(d) => ("picked", d),
        };
        json!({ "line": self.line, "from": from, "due": due })
    }
}

/// The one slot, in memory only. Setting `None` clears it.
#[derive(Default)]
pub struct DraftSlot(Mutex<Option<QuickDraft>>);

impl DraftSlot {
    pub fn set(&self, draft: Option<QuickDraft>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = draft;
    }

    pub fn get(&self) -> Option<QuickDraft> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Clears the slot only if it still holds `draft`. A line typed while an add was running is kept.
    pub fn clear_if(&self, draft: &QuickDraft) {
        let mut slot = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if slot.as_ref() == Some(draft) {
            *slot = None;
        }
    }
}

/// Lines the panel handed to the main window's chat that it has not taken yet. A second line cannot overwrite the
/// first: they are kept in order and joined with a space. Memory only.
#[derive(Default)]
pub struct LineSlot(Mutex<Vec<String>>);

impl LineSlot {
    pub fn push(&self, line: &str) {
        let line = line.trim();
        if !line.is_empty() {
            self.0.lock().unwrap_or_else(|e| e.into_inner()).push(line.to_string());
        }
    }

    /// Everything not yet taken, joined with a space, and the slot is empty again.
    pub fn take(&self) -> Option<String> {
        let mut lines = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if lines.is_empty() {
            return None;
        }
        Some(std::mem::take(&mut *lines).join(" "))
    }
}

use crate::window::MAIN;

/// Whether the main window should be told its list changed: a new to-do was written (not a duplicate, not an
/// error) by a window other than the main one. Main refreshes itself after its own add, and a refresh clears the
/// rows it keeps in place with their Undo, so main must not announce its own.
pub fn should_tell_main(from: &str, added: &Result<Value, String>) -> bool {
    from != MAIN && matches!(added, Ok(v) if v.get("added").is_some())
}

/// Tells the main window that the list changed. One event, no payload.
pub fn tell_main<R: Runtime>(app: &impl Emitter<R>) {
    let _ = app.emit_to(MAIN, "items-changed", ());
}

/// What the panel shows of a waiting approval card: the words the approval window shows, and no more. `inputs` and
/// `constants` stay in Rust. `summary` is the card's own text and can carry a value the run enters, as the approval
/// window's does.
/// Every field is copied by name with its type checked, so an unknown field is dropped.
pub fn approval_summary(card: &Value) -> Value {
    let mut out = Map::new();
    for k in ["officer", "run", "task", "app", "step", "summary", "will_do"] {
        if let Some(s) = card.get(k).and_then(Value::as_str) {
            out.insert(k.into(), json!(s));
        }
    }
    for k in ["unknown", "undoable_claim"] {
        out.insert(k.into(), json!(card.get(k).and_then(Value::as_bool).unwrap_or(false)));
    }
    Value::Object(out)
}
