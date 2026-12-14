//! Idea cards written by the model (#183, TD 2D "In M3 the model may also propose ideas", TD 2I).
//! The model is shown the officer's open to-dos and may answer with ideas. Its reply is data and is
//! checked here, by code, before anything is written: the action must be one this module allows, the
//! reference must be a to-do that was in the list sent, and the text must be plain and short. Whatever
//! does not pass is dropped, never repaired. The model has no tools, and the action stored is always
//! chosen here, from [`ALLOWED`], never copied from the reply into a place that runs anything.
//! To-do titles are personal data: nothing here logs them or returns one in an error.

use crate::ideas::Wanted;
use serde_json::Value;
use std::collections::HashSet;

/// The rule name stored on every idea the model wrote.
pub const RULE: &str = "idea_model";
/// The actions a model-written idea may offer. Only one has a button behind it today (TD 2A's closed set
/// has more, but none of the others can be accepted yet). A new word needs its accept path first.
pub const ALLOWED: [&str; 1] = ["set_schedule"];
/// The most to-dos sent in one ask, newest first.
pub const MAX_TODOS: usize = 20;
/// The longest to-do title sent. A longer one is not sent at all.
pub const MAX_TITLE_SENT: usize = 200;
/// The most ideas kept from one reply. Slots under the cap of three are checked again when they are written.
pub const MAX_PER_ASK: usize = 3;
pub const TITLE_MAX: usize = 80;
pub const WHY_MAX: usize = 120;

/// An open to-do of the officer's that may be sent to the model, and may be the target of an idea.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: i64,
    pub title: String,
    pub classification: String,
}

/// What a reply came to: the ideas that passed, and how many of its entries did not.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Checked {
    pub ideas: Vec<Wanted>,
    pub dropped: usize,
}

/// `idea:model:<action>:<to-do id>`: one card per action and to-do, so asking again never makes a second.
pub fn key_for(action: &str, target: i64) -> String {
    format!("idea:model:{action}:{target}")
}

/// A character that has no place in a one-line title: a control character, a line or paragraph separator, or any
/// Unicode format character (category Cf: bidi marks, zero-width characters, the soft hyphen, the Arabic letter
/// mark, the tag characters). The Cf ranges are the ones in Unicode 16; the same set is checked in `ideas.ts`.
fn odd(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}')
        || matches!(
            c,
            '\u{ad}' | '\u{600}'..='\u{605}' | '\u{61c}' | '\u{6dd}' | '\u{70f}' | '\u{890}'..='\u{891}' | '\u{8e2}' | '\u{180e}'
                | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}'
                | '\u{fff9}'..='\u{fffb}' | '\u{110bd}' | '\u{110cd}' | '\u{13430}'..='\u{1343f}' | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}' | '\u{e0001}' | '\u{e0020}'..='\u{e007f}'
        )
}

/// Text from the model as one line of plain words: no control, direction or zero-width characters.
/// `None` when nothing is left or it is longer than `max` characters.
pub(crate) fn plain(text: &str, max: usize) -> Option<String> {
    if text.chars().any(odd) {
        return None;
    }
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!one.is_empty() && one.chars().count() <= max).then_some(one)
}

/// The reply as the ideas that may be written. `reply` is the process's `{"ideas":[...]}`, which is checked
/// here again because the process is not trusted with what the model said. `sent` is the to-dos shown to the model.
pub fn check(reply: &Value, sent: &[Candidate]) -> Checked {
    let mut out = Checked::default();
    let list = match reply {
        Value::Object(o) if o.len() == 1 => o.get("ideas").and_then(Value::as_array),
        _ => None,
    };
    let Some(list) = list else {
        out.dropped = 1;
        return out;
    };
    let mut seen: HashSet<i64> = HashSet::new();
    for entry in list {
        let ok = (|| {
            let o = entry.as_object().filter(|o| o.len() == 4)?;
            let action = o.get("action")?.as_str().filter(|a| ALLOWED.contains(a))?;
            // An integer only: `as_i64` is `None` for a float, a string or a number written as text.
            let target = o.get("ref")?.as_i64()?;
            let to_do = sent.iter().find(|c| c.id == target)?;
            let title = plain(o.get("title")?.as_str()?, TITLE_MAX)?;
            let why = plain(o.get("why")?.as_str()?, WHY_MAX)?;
            Some((action, to_do, title, why))
        })();
        match ok {
            Some((action, to_do, title, why)) if out.ideas.len() < MAX_PER_ASK && seen.insert(to_do.id) => out.ideas.push(Wanted {
                key: key_for(action, to_do.id),
                title,
                why,
                classification: to_do.classification.clone(),
                target: to_do.id,
            }),
            _ => out.dropped += 1,
        }
    }
    out
}
