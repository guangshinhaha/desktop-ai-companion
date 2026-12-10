//! The to-do card waiting for an answer (#243). The canvas closes on blur, so the page's own state is
//! gone when it reopens. The page hands the card here; this holds it in memory only. It has no store, no
//! file and no chat history behind it, so quitting the app drops it, and it is never sent to a model.

use serde_json::{json, Value};
use std::sync::Mutex;

const MAX_TEXT: usize = 500;
const FIELDS: [&str; 7] = ["kind", "line", "title", "due", "dated", "typed", "classification"];
const KINDS: [&str; 4] = ["todo_title", "todo_when", "todo_confirm", "todo_duplicate"];

/// What the card is asking for. Only a to-do question can be kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Title,
    When,
    Confirm,
    Duplicate,
}

impl Kind {
    fn name(self) -> &'static str {
        KINDS[self as usize]
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingTodo {
    pub kind: Kind,
    /// The line the officer typed to start the to-do.
    pub line: String,
    pub title: String,
    pub due: Option<i64>,
    /// True once the officer has given a date or chosen none.
    pub dated: bool,
    /// The line as typed while it can still go to chat; none for "remind me".
    pub typed: Option<String>,
    /// The level the officer had picked, so the restored card is added at the same one.
    pub classification: String,
}

fn text(v: &Value, field: &str) -> Result<String, String> {
    let s = v.get(field).and_then(Value::as_str).ok_or_else(|| format!("{field} must be text"))?;
    if s.chars().count() > MAX_TEXT {
        return Err(format!("{field} is too long"));
    }
    Ok(s.to_string())
}

impl PendingTodo {
    /// Strict: every field present with its type, no others, text capped.
    pub fn from_json(v: &Value) -> Result<Self, String> {
        let obj = v.as_object().ok_or("a pending to-do is an object")?;
        if let Some(extra) = obj.keys().find(|k| !FIELDS.contains(&k.as_str())) {
            return Err(format!("unknown field {extra}"));
        }
        let kind = match v.get("kind").and_then(Value::as_str) {
            Some("todo_title") => Kind::Title,
            Some("todo_when") => Kind::When,
            Some("todo_confirm") => Kind::Confirm,
            Some("todo_duplicate") => Kind::Duplicate,
            _ => return Err("not a to-do question".into()),
        };
        let due = match v.get("due") {
            Some(Value::Null) => None,
            Some(d) => Some(d.as_i64().ok_or("due must be a number or null")?),
            None => return Err("due is missing".into()),
        };
        let typed = match v.get("typed") {
            Some(Value::Null) => None,
            Some(_) => Some(text(v, "typed")?),
            None => return Err("typed is missing".into()),
        };
        Ok(PendingTodo {
            kind,
            line: text(v, "line")?,
            title: text(v, "title")?,
            due,
            dated: v.get("dated").and_then(Value::as_bool).ok_or("dated must be true or false")?,
            typed,
            classification: text(v, "classification")?,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({ "kind": self.kind.name(), "line": self.line, "title": self.title, "due": self.due, "dated": self.dated, "typed": self.typed, "classification": self.classification })
    }
}

/// The one card on hold. Memory only.
#[derive(Default)]
pub struct PendingSlot(Mutex<Option<PendingTodo>>);

impl PendingSlot {
    pub fn set(&self, card: Option<PendingTodo>) {
        if let Ok(mut slot) = self.0.lock() {
            *slot = card;
        }
    }

    pub fn get(&self) -> Option<PendingTodo> {
        self.0.lock().ok().and_then(|slot| slot.clone())
    }

    pub fn clear(&self) {
        self.set(None);
    }

    /// The shell clears the card itself once a to-do is added, so a canvas closed mid-add cannot bring
    /// back a card that was already used. A duplicate leaves it.
    pub fn clear_if_added(&self, result: &Value) {
        if result.get("added").is_some() {
            self.clear();
        }
    }
}
