//! The pending to-do card, held in memory only (#253, decision 0018). The page saves it here so a rebuilt
//! or reloaded main window can ask the same question again. It lives and dies with the process: nothing
//! here reaches disk, the chat engine or the network.

use serde_json::{json, Value};
use std::sync::Mutex;

/// Longest title or typed line accepted. A card is a short sentence, not a document.
const MAX_TEXT: usize = 2000;

/// Which question the card is asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind {
    Title,
    When,
    Confirm,
    Duplicate,
}

impl CardKind {
    fn name(self) -> &'static str {
        match self {
            CardKind::Title => "todo_title",
            CardKind::When => "todo_when",
            CardKind::Confirm => "todo_confirm",
            CardKind::Duplicate => "todo_duplicate",
        }
    }

    fn from_name(s: &str) -> Option<CardKind> {
        Some(match s {
            "todo_title" => CardKind::Title,
            "todo_when" => CardKind::When,
            "todo_confirm" => CardKind::Confirm,
            "todo_duplicate" => CardKind::Duplicate,
            _ => return None,
        })
    }
}

/// One pending card. `typed` is the line as the officer wrote it, kept for "Ask chat instead".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingCard {
    pub kind: CardKind,
    pub title: String,
    pub due: Option<i64>,
    pub dated: bool,
    pub typed: Option<String>,
}

impl PendingCard {
    /// Checks a card from the page at the boundary. Anything off is refused with a reason.
    pub fn from_json(v: &Value) -> Result<PendingCard, String> {
        let o = v.as_object().ok_or("the card must be an object")?;
        let kind = o
            .get("kind")
            .and_then(Value::as_str)
            .and_then(CardKind::from_name)
            .ok_or("unknown card kind")?;
        let title = o.get("title").and_then(Value::as_str).ok_or("the title must be text")?;
        if title.chars().count() > MAX_TEXT {
            return Err("the title is too long".into());
        }
        let due = match o.get("due") {
            None | Some(Value::Null) => None,
            Some(d) => Some(d.as_i64().ok_or("due must be a whole number")?),
        };
        let dated = match o.get("dated") {
            None | Some(Value::Null) => false,
            Some(d) => d.as_bool().ok_or("dated must be true or false")?,
        };
        let typed = match o.get("typed") {
            None | Some(Value::Null) => None,
            Some(t) => {
                let t = t.as_str().ok_or("typed must be text")?;
                if t.chars().count() > MAX_TEXT {
                    return Err("the typed line is too long".into());
                }
                Some(t.to_string())
            }
        };
        Ok(PendingCard { kind, title: title.to_string(), due, dated, typed })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "kind": self.kind.name(),
            "title": self.title,
            "due": self.due,
            "dated": self.dated,
            "typed": self.typed,
        })
    }
}

/// The one slot. Setting `None` clears it.
#[derive(Default)]
pub struct CardSlot(Mutex<Option<PendingCard>>);

impl CardSlot {
    pub fn set(&self, card: Option<PendingCard>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = card;
    }

    pub fn get(&self) -> Option<PendingCard> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}
