//! Saved dashboard views and how they are drawn (#184, TD 2D). A view is saved as its canonical description
//! (`dashboard::View::to_json`) and nothing else: no row, no title of an item, no reply text. It is read back
//! through `dashboard::parse` every time, so a stored row that holds anything the tables do not is refused, and
//! it is drawn from local data by code alone: no model is asked when a saved view is shown. The query is built
//! from the allowed words (`&'static str`); the only values bound as parameters are those same words and the
//! clock. Item and run text is personal data: it leaves only in the rows handed to the page, and no error here
//! carries it.

use super::{Result, Store, StoreError};
use crate::dashboard::{parse, Source, View, Widget, MAX_ROWS};
use rusqlite::{params_from_iter, types::Value as Sql, OptionalExtension, Transaction};
use serde_json::{json, Value};

/// How many views are kept. A new one is refused when this many are saved, so a model cannot fill the store;
/// the officer deletes one to make room.
pub const MAX_VIEWS: usize = 12;

/// A saved view as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub id: i64,
    pub title: String,
    pub created_at: i64,
}

/// What reading a saved view came to.
#[derive(Debug, Clone, PartialEq)]
pub enum Drawn {
    /// No such view.
    Missing,
    /// The saved text is not a view made of known parts. Nothing is drawn.
    Unreadable,
    /// The view's title and one entry per widget, from local data.
    Ready { title: String, widgets: Vec<Value> },
}

fn column(group: &str) -> &'static str {
    match group {
        "state" => "state",
        "kind" => "kind",
        "owner" => "owner",
        "work" => "COALESCE(work, 'none')",
        "rule" => "rule",
        _ => "status",
    }
}

fn filter_column(field: &str) -> &'static str {
    match field {
        "state" => "state",
        "kind" => "kind",
        "owner" => "owner",
        "work" => "work",
        _ => "status",
    }
}

/// The `WHERE` of a widget, as fixed text with `?` for each bound word, and those words. `now` is bound for `overdue`.
fn clause(w: &Widget, now: i64) -> (String, Vec<Sql>) {
    let (mut sql, mut args) = (String::new(), Vec::<Sql>::new());
    let items = w.from == Source::Items;
    if items {
        sql.push_str("purged_at IS NULL");
    } else {
        sql.push_str("1 = 1");
    }
    for (field, value) in &w.filters {
        if *field == "overdue" {
            sql.push_str(" AND due_at IS NOT NULL AND due_at < ? AND state IN ('open', 'snoozed')");
            args.push(Sql::Integer(now));
        } else {
            sql.push_str(&format!(" AND {} = ?", filter_column(field)));
            args.push(Sql::Text((*value).to_string()));
        }
    }
    (sql, args)
}

fn draw(tx: &Transaction<'_>, w: &Widget, now: i64) -> Result<Value> {
    let (wh, args) = clause(w, now);
    let from = w.from.word();
    let head = json!({ "kind": w.kind, "from": from });
    let mut out = head.as_object().cloned().unwrap_or_default();
    let limit = MAX_ROWS as i64;
    match (w.kind, w.from) {
        ("count", Source::Items) => {
            let n: i64 = tx.query_row(&format!("SELECT COUNT(*) FROM items WHERE {wh}"), params_from_iter(args), |r| r.get(0))?;
            out.insert("n".into(), json!(n));
        }
        ("count", Source::Runs) => {
            let n: i64 = tx.query_row(&format!("SELECT COUNT(*) FROM runs WHERE {wh}"), params_from_iter(args), |r| r.get(0))?;
            out.insert("n".into(), json!(n));
        }
        ("table", _) => {
            let g = w.group_by.unwrap_or("status");
            let col = column(g);
            let table = if w.from == Source::Items { "items" } else { "runs" };
            let sql = format!("SELECT {col} AS label, COUNT(*) AS n FROM {table} WHERE {wh} GROUP BY label ORDER BY n DESC, label LIMIT {limit}");
            let mut st = tx.prepare(&sql)?;
            let rows: Vec<Value> = st
                .query_map(params_from_iter(args), |r| Ok(json!({ "label": r.get::<_, String>(0)?, "n": r.get::<_, i64>(1)? })))?
                .collect::<std::result::Result<_, _>>()?;
            out.insert("group_by".into(), json!(g));
            out.insert("rows".into(), Value::Array(rows));
        }
        ("list" | "timeline", Source::Items) => {
            let order = if w.kind == "list" { "id DESC" } else { "due_at ASC, id" };
            let extra = if w.kind == "timeline" { " AND due_at IS NOT NULL" } else { "" };
            let sql = format!("SELECT title, state, due_at FROM items WHERE {wh}{extra} ORDER BY {order} LIMIT {limit}");
            let mut st = tx.prepare(&sql)?;
            let rows: Vec<Value> = st
                .query_map(params_from_iter(args), |r| Ok(json!({ "title": r.get::<_, String>(0)?, "state": r.get::<_, String>(1)?, "at": r.get::<_, Option<i64>>(2)? })))?
                .collect::<std::result::Result<_, _>>()?;
            out.insert("rows".into(), Value::Array(rows));
        }
        ("list" | "timeline", Source::Runs) => {
            let inner = format!(
                "SELECT t.name AS title, r.status AS state, r.started_at AS at FROM runs r JOIN tasks t ON t.id = r.task_id AND t.version = r.task_version WHERE {} ORDER BY r.started_at DESC, r.id DESC LIMIT {limit}",
                wh.replace("status = ?", "r.status = ?")
            );
            let sql = if w.kind == "timeline" { format!("SELECT title, state, at FROM ({inner}) ORDER BY at ASC") } else { inner };
            let mut st = tx.prepare(&sql)?;
            let rows: Vec<Value> = st
                .query_map(params_from_iter(args), |r| Ok(json!({ "title": r.get::<_, String>(0)?, "state": r.get::<_, String>(1)?, "at": r.get::<_, Option<i64>>(2)? })))?
                .collect::<std::result::Result<_, _>>()?;
            out.insert("rows".into(), Value::Array(rows));
        }
        _ => return Err(StoreError::Db("unknown widget".into())),
    }
    Ok(Value::Object(out))
}

impl Store {
    /// The saved-views table. Additive and idempotent. The CHECK keeps a raw write from storing something that is
    /// not JSON text of a sane size; the real check is `dashboard::parse` on every read.
    pub(super) fn migrate_dashboards(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS dashboard_views (
               id INTEGER PRIMARY KEY,
               title TEXT NOT NULL,
               spec TEXT NOT NULL CHECK (length(spec) <= 4000),
               created_at INTEGER NOT NULL);",
        )?;
        Ok(())
    }

    /// Whether another view may be saved.
    pub fn dashboards_full(&self) -> Result<bool> {
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM dashboard_views", [], |r| r.get(0))?;
        Ok(n as usize >= MAX_VIEWS)
    }

    /// Saves a view, and returns its id, or `None` when `MAX_VIEWS` are already saved. Only a `View` can be saved,
    /// so what is stored is the canonical description built from the allowed words.
    pub fn save_dashboard(&mut self, view: &View, now: i64) -> Result<Option<i64>> {
        let tx = self.write_tx()?;
        let n: i64 = tx.query_row("SELECT COUNT(*) FROM dashboard_views", [], |r| r.get(0))?;
        if n as usize >= MAX_VIEWS {
            return Ok(None);
        }
        tx.execute("INSERT INTO dashboard_views (title, spec, created_at) VALUES (?1, ?2, ?3)", rusqlite::params![view.title, view.to_json().to_string(), now])?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(Some(id))
    }

    /// The saved views, newest first.
    pub fn dashboards(&self) -> Result<Vec<Saved>> {
        let mut st = self.conn.prepare("SELECT id, title, created_at FROM dashboard_views ORDER BY id DESC")?;
        let rows = st.query_map([], |r| Ok(Saved { id: r.get(0)?, title: r.get(1)?, created_at: r.get(2)? }))?.collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// Forgets a view. Whether one was there.
    pub fn delete_dashboard(&mut self, id: i64) -> Result<bool> {
        Ok(self.conn.execute("DELETE FROM dashboard_views WHERE id = ?1", [id])? > 0)
    }

    /// Reads a saved view back through the same check as a model's reply, and draws it from local data. No model
    /// is involved: this runs the same way offline, and on every press of Show.
    pub fn draw_dashboard(&self, id: i64, now: i64) -> Result<Drawn> {
        let spec: Option<String> = self.conn.query_row("SELECT spec FROM dashboard_views WHERE id = ?1", [id], |r| r.get(0)).optional()?;
        match spec {
            Some(spec) => self.draw_spec(&spec, now),
            None => Ok(Drawn::Missing),
        }
    }

    /// Draws a saved description from its text. The text is read through the same check as a model's reply, so a
    /// row that holds anything the tables do not (an edited file, a newer build's view) is `Unreadable`.
    pub fn draw_spec(&self, spec: &str, now: i64) -> Result<Drawn> {
        let Ok(v) = serde_json::from_str::<Value>(spec) else { return Ok(Drawn::Unreadable) };
        let Ok(view) = parse(&v) else { return Ok(Drawn::Unreadable) };
        let tx = self.read_tx()?;
        let widgets = view.widgets.iter().map(|w| draw(&tx, w, now)).collect::<Result<Vec<_>>>()?;
        Ok(Drawn::Ready { title: view.title, widgets })
    }
}
