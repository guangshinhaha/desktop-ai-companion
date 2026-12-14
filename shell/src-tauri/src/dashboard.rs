//! Dashboards (#184, PRD F-4, TD 2D): the description of a view, and the check that decides whether a
//! description is one. A view is a title and one to four widgets, each made only of the parts in the tables
//! below. The model's reply is data: it is read into these types, and anything that does not fit, an unknown
//! key, widget, source, field or value, rejects the whole reply, never repaired. What is saved is built from
//! the allowed words in this file (`&'static str`), not copied from the reply, so a saved view can say nothing
//! the tables do not. The process checks the same things (`service/src/dashboards.ts`); the shell checks again
//! because it does not trust the process with what a model said. `service/test/fixtures/views.json` is run
//! against both. Nothing here logs, and an error carries no text from a reply or a request.

use crate::idea_model::plain;
use serde_json::{json, Map, Value};

pub const MAX_WIDGETS: usize = 4;
pub const TITLE_MAX: usize = 80;
pub const REQUEST_MAX: usize = 300;
/// The most rows a list or timeline draws, and the most groups a table draws.
pub const MAX_ROWS: usize = 20;

pub const KINDS: [&str; 4] = ["count", "list", "table", "timeline"];
pub const SOURCES: [&str; 2] = ["items", "runs"];
/// The filters of a widget over `items`, each with the values it may take. `overdue` is a flag and can only be true.
pub const ITEM_FILTERS: [(&str, &[&str]); 5] = [
    ("state", &["proposed", "open", "snoozed", "done", "dismissed", "expired"]),
    ("kind", &["todo", "task_due", "unfinished", "needs_check", "follow_up", "idea", "update"]),
    ("owner", &["me", "assistant"]),
    ("work", &["not_started", "working", "waiting_approval", "ready", "failed"]),
    ("overdue", &["true"]),
];
pub const RUN_FILTERS: [(&str, &[&str]); 1] = [("status", &["running", "finished", "stopped", "refused", "ended"])];
pub const ITEM_GROUPS: [&str; 5] = ["state", "kind", "owner", "work", "rule"];
pub const RUN_GROUPS: [&str; 1] = ["status"];

/// The reply was not a view made only of known parts. It says nothing more: no part of the reply is repeated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unknown;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Items,
    Runs,
}

impl Source {
    pub fn word(self) -> &'static str {
        match self {
            Source::Items => "items",
            Source::Runs => "runs",
        }
    }
    fn filters(self) -> &'static [(&'static str, &'static [&'static str])] {
        match self {
            Source::Items => &ITEM_FILTERS,
            Source::Runs => &RUN_FILTERS,
        }
    }
    fn groups(self) -> &'static [&'static str] {
        match self {
            Source::Items => &ITEM_GROUPS,
            Source::Runs => &RUN_GROUPS,
        }
    }
}

/// One widget. Every string in it is one of the allowed words above, never text from a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Widget {
    pub kind: &'static str,
    pub from: Source,
    /// `(field, value)`, sorted by field. `overdue` holds the value "true".
    pub filters: Vec<(&'static str, &'static str)>,
    /// Present for a table and only for a table.
    pub group_by: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub title: String,
    pub widgets: Vec<Widget>,
}

/// One word of a table, found by value (never by reference to the reply's own string).
fn word(table: &[&'static str], s: &str) -> Option<&'static str> {
    table.iter().copied().find(|w| *w == s)
}

fn only_keys(o: &Map<String, Value>, keys: &[&str]) -> bool {
    o.keys().all(|k| keys.contains(&k.as_str()))
}

fn widget(v: &Value) -> Result<Widget, Unknown> {
    let o = v.as_object().filter(|o| only_keys(o, &["kind", "from", "where", "group_by"])).ok_or(Unknown)?;
    let kind = word(&KINDS, o.get("kind").and_then(Value::as_str).ok_or(Unknown)?).ok_or(Unknown)?;
    let from = match o.get("from").and_then(Value::as_str).and_then(|s| word(&SOURCES, s)) {
        Some("items") => Source::Items,
        Some("runs") => Source::Runs,
        _ => return Err(Unknown),
    };
    let mut filters: Vec<(&'static str, &'static str)> = Vec::new();
    if let Some(w) = o.get("where") {
        for (field, value) in w.as_object().ok_or(Unknown)? {
            let (name, values) = from.filters().iter().find(|(n, _)| *n == field).ok_or(Unknown)?;
            // `overdue` is the one boolean: only `true`. Every other value is one of the listed words.
            let chosen = if *name == "overdue" {
                if value == &Value::Bool(true) { values[0] } else { return Err(Unknown) }
            } else {
                word(values, value.as_str().ok_or(Unknown)?).ok_or(Unknown)?
            };
            filters.push((name, chosen));
        }
    }
    filters.sort_by_key(|(f, _)| *f);
    let group_by = match (kind == "table", o.get("group_by")) {
        (true, Some(g)) => Some(word(from.groups(), g.as_str().ok_or(Unknown)?).ok_or(Unknown)?),
        (false, None) => None,
        _ => return Err(Unknown),
    };
    Ok(Widget { kind, from, filters, group_by })
}

/// The view a description says, or `Unknown`. Exactly `title` and `widgets`; a title of plain words; one to four
/// widgets, each of known parts.
pub fn parse(v: &Value) -> Result<View, Unknown> {
    let o = v.as_object().filter(|o| o.len() == 2).ok_or(Unknown)?;
    let title = plain(o.get("title").and_then(Value::as_str).ok_or(Unknown)?, TITLE_MAX).ok_or(Unknown)?;
    let list = o.get("widgets").and_then(Value::as_array).filter(|l| (1..=MAX_WIDGETS).contains(&l.len())).ok_or(Unknown)?;
    let widgets = list.iter().map(widget).collect::<Result<Vec<_>, _>>()?;
    Ok(View { title, widgets })
}

impl Widget {
    pub fn to_json(&self) -> Value {
        let mut o = Map::new();
        o.insert("kind".into(), json!(self.kind));
        o.insert("from".into(), json!(self.from.word()));
        if !self.filters.is_empty() {
            let w: Map<String, Value> = self
                .filters
                .iter()
                .map(|(f, v)| (f.to_string(), if *f == "overdue" { Value::Bool(true) } else { json!(v) }))
                .collect();
            o.insert("where".into(), Value::Object(w));
        }
        if let Some(g) = self.group_by {
            o.insert("group_by".into(), json!(g));
        }
        Value::Object(o)
    }
}

impl View {
    /// The canonical description, the same text whatever order the reply wrote its keys in. `parse(to_json(v)) == v`.
    pub fn to_json(&self) -> Value {
        json!({ "title": self.title, "widgets": self.widgets.iter().map(Widget::to_json).collect::<Vec<_>>() })
    }
}

/// The officer's request as one plain line, or `None` when it is empty, too long or holds a control, direction
/// or zero-width character. Checked before anything is sent anywhere.
pub fn clean_request(text: &str) -> Option<String> {
    plain(text, REQUEST_MAX)
}
