//! Connected accounts (#173, TD 2E, decision 0017). Prototype build only. A connection is a row here and a
//! secret in the vault; this file never sees a token, and no error, audit record or view carries one. The
//! address is the user's own, shown in Settings and nowhere else: audit records hold the opaque connection id.

use super::{append_in, AuditEntry, Result, Store, StoreError};
use rusqlite::{params, OptionalExtension};

/// The one audit officer name the connection events carry: nobody signed in for them.
const WHO: &str = "prototype";
/// The settings row holding the pause flag.
pub(super) const PAUSED: &str = "connections_paused";
/// The settings row counting how many times the switch has been thrown.
const PAUSE_EPOCH: &str = "connections_pause_epoch";

/// What an account is for. Only `Personal` can be on: nothing in M2 turns a work account on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Label {
    Personal,
    Work,
}

impl Label {
    pub fn as_str(self) -> &'static str {
        match self {
            Label::Personal => "personal",
            Label::Work => "work",
        }
    }

    pub fn parse(word: &str) -> Option<Label> {
        match word {
            "personal" => Some(Label::Personal),
            "work" => Some(Label::Work),
            _ => None,
        }
    }
}

/// One connected account as the store holds it. No token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub id: String,
    pub provider: String,
    pub address: String,
    pub label: Label,
    pub enabled: bool,
    pub scopes: String,
    pub connected_at: i64,
    pub last_sync: Option<i64>,
}

/// A connection id: `c` and 32 hex. Opaque, so it never carries the address.
pub fn valid_connection_id(id: &str) -> bool {
    id.len() == 33 && id.starts_with('c') && id[1..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The granted scopes in plain words, for Settings. An unknown scope reads "Other access".
pub fn access_words(scopes: &str) -> String {
    // Google returns the email scope in its long form.
    let has = |s: &str| {
        scopes.split_whitespace().any(|x| x == s || (s == "email" && x == "https://www.googleapis.com/auth/userinfo.email"))
    };
    let mut words: Vec<&str> = match (has("openid"), has("email")) {
        (true, true) => vec!["Sign-in and email address"],
        (true, false) => vec!["Sign-in"],
        (false, true) => vec!["Email address"],
        (false, false) => vec![],
    };
    let mut other = false;
    for s in scopes.split_whitespace() {
        match s {
            "openid" | "email" | "https://www.googleapis.com/auth/userinfo.email" => {}
            "https://www.googleapis.com/auth/gmail.readonly" => words.push("Read mail"),
            "https://www.googleapis.com/auth/calendar.events.readonly" => words.push("Read calendar events"),
            "https://www.googleapis.com/auth/tasks" => words.push("Read and change tasks"),
            "notes.read" => words.push("Read meeting notes"),
            _ => other = true,
        }
    }
    if other {
        words.push("Other access");
    }
    if words.is_empty() {
        return "No access".into();
    }
    words.dedup();
    words.join(", ")
}

fn audit(tx: &rusqlite::Transaction<'_>, now: i64, event: &str, shown: serde_json::Value) -> Result<()> {
    let shown = shown.to_string();
    append_in(
        tx,
        &AuditEntry { at: now, officer: WHO, event, task: None, run: None, item: None, step: None, shown: Some(&shown) },
    )?;
    Ok(())
}

fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<Connection> {
    let label: String = r.get(3)?;
    Ok(Connection {
        id: r.get(0)?,
        provider: r.get(1)?,
        address: r.get(2)?,
        // A word this build cannot read is the safer one.
        label: Label::parse(&label).unwrap_or(Label::Work),
        enabled: r.get::<_, i64>(4)? == 1,
        scopes: r.get(5)?,
        connected_at: r.get(6)?,
        last_sync: r.get(7)?,
    })
}

/// The table, as one definition for the first migration and the rebuild. The CHECK holds "work stays off" for any writer.
const TABLE_BODY: &str = "(
               id TEXT PRIMARY KEY,
               provider TEXT NOT NULL CHECK (provider IN ('google', 'notes')),
               address TEXT NOT NULL,
               label TEXT NOT NULL CHECK (label IN ('personal', 'work')),
               enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
               scopes TEXT NOT NULL,
               connected_at INTEGER NOT NULL,
               connectors TEXT NOT NULL DEFAULT '',
               last_sync INTEGER,
               CHECK (label = 'personal' OR enabled = 0),
               UNIQUE (provider, address))";

const COLUMNS: &str = "id, provider, address, label, enabled, scopes, connected_at, last_sync";

impl Store {
    /// The `connections` table. Additive and idempotent. The CHECK holds "work stays off" for any writer.
    pub(super) fn migrate_connections(&self) -> Result<()> {
        self.conn.execute_batch(&format!("CREATE TABLE IF NOT EXISTS connections {};", TABLE_BODY))?;
        // A store made before #262 allows only 'google'. SQLite cannot change a CHECK, so the table is rebuilt
        // once, in one transaction, with every row kept.
        let sql: String = self.conn.query_row("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'connections'", [], |r| r.get(0))?;
        if !sql.contains("'notes'") {
            self.conn.execute_batch(&format!(
                "BEGIN IMMEDIATE;
                 ALTER TABLE connections RENAME TO connections_old;
                 CREATE TABLE connections {TABLE_BODY};
                 INSERT INTO connections (id, provider, address, label, enabled, scopes, connected_at, connectors, last_sync)
                   SELECT id, provider, address, label, enabled, scopes, connected_at, connectors, last_sync FROM connections_old;
                 DROP TABLE connections_old;
                 COMMIT;"
            ))?;
        }
        Ok(())
    }

    /// Stores a connection and its `connector_connected` record in one transaction. A personal account starts
    /// on and a work account off; no function here turns a work account on.
    pub fn add_connection(&mut self, id: &str, provider: &str, address: &str, label: Label, scopes: &str, now: i64) -> Result<()> {
        if !valid_connection_id(id) {
            return Err(StoreError::Db("not a connection id".into()));
        }
        let tx = self.write_tx()?;
        let enabled = i64::from(label == Label::Personal);
        tx.execute(
            "INSERT INTO connections (id, provider, address, label, enabled, scopes, connected_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![id, provider, address.to_lowercase(), label.as_str(), enabled, scopes, now],
        )?;
        audit(&tx, now, "connector_connected", serde_json::json!({ "connection": id, "provider": provider, "label": label.as_str() }))?;
        tx.commit()?;
        Ok(())
    }

    /// Records that a sign-in was refused. `why` is a word from a closed set, never an address.
    pub fn record_refusal(&mut self, provider: &str, why: &str, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        audit(&tx, now, "connector_refused", serde_json::json!({ "provider": provider, "why": why }))?;
        tx.commit()?;
        Ok(())
    }

    /// Whether this address is already connected for the provider.
    pub fn connection_exists(&self, provider: &str, address: &str) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM connections WHERE provider = ?1 AND address = ?2)",
            params![provider, address.to_lowercase()],
            |r| r.get(0),
        )?)
    }

    /// Every connection, oldest first.
    pub fn connections(&self) -> Result<Vec<Connection>> {
        let mut st = self.conn.prepare(&format!("SELECT {COLUMNS} FROM connections ORDER BY connected_at, id"))?;
        let rows = st.query_map([], read)?.collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    pub fn connection(&self, id: &str) -> Result<Option<Connection>> {
        Ok(self
            .conn
            .query_row(&format!("SELECT {COLUMNS} FROM connections WHERE id = ?1"), [id], read)
            .optional()?)
    }

    /// Whether "pause all" is on.
    pub fn paused(&self) -> Result<bool> {
        let value: Option<String> =
            self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [PAUSED], |r| r.get(0)).optional()?;
        Ok(value.as_deref() == Some("1"))
    }

    /// How many times the switch has been thrown. A call that sees it change while it ran was stopped, even if
    /// the switch is off again by the time it ends (#312 item 2).
    pub fn pause_epoch(&self) -> Result<i64> {
        let v: Option<String> = self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [PAUSE_EPOCH], |r| r.get(0)).optional()?;
        Ok(v.and_then(|v| v.parse().ok()).unwrap_or(0))
    }

    /// Pause or resume every connection. The flag and its audit record go in one transaction, and a call
    /// that changes nothing writes nothing.
    pub fn set_paused(&mut self, paused: bool, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        let before: Option<String> =
            tx.query_row("SELECT value FROM settings WHERE key = ?1", [PAUSED], |r| r.get(0)).optional()?;
        if (before.as_deref() == Some("1")) == paused {
            return Ok(());
        }
        tx.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![PAUSED, if paused { "1" } else { "0" }],
        )?;
        if paused {
            // Every time the switch is thrown, however briefly, a call that was running when it was thrown
            // is thrown away (TD 2E "Limits"): the epoch tells a call that the switch went on and off again.
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, '1') ON CONFLICT(key) DO UPDATE SET value = CAST(value AS INTEGER) + 1",
                [PAUSE_EPOCH],
            )?;
        }
        let count: i64 = tx.query_row("SELECT count(*) FROM connections", [], |r| r.get(0))?;
        audit(&tx, now, if paused { "connectors_paused" } else { "connectors_resumed" }, serde_json::json!({ "connections": count }))?;
        tx.commit()?;
        Ok(())
    }

    /// The one gate every sync passes (#174, #176, #177, and the relay in #268): the connection exists, is on,
    /// and nothing is paused. A work account is never on. A store that cannot be read says no.
    pub fn may_sync(&self, id: &str) -> bool {
        let on = self
            .conn
            .query_row("SELECT enabled = 1 FROM connections WHERE id = ?1", [id], |r| r.get::<_, bool>(0))
            .unwrap_or(false);
        on && matches!(self.paused(), Ok(false))
    }

    /// Removes a connection and what came from it, in one transaction, and returns how many items it
    /// blanked. Derived items are the ones whose `account` is the id, or whose key holds it (a purged item
    /// keeps its key but loses `account`). Each is blanked the way the retention purge does, not deleted:
    /// `items.id` is reused by SQLite once freed, and a notification, a click or an audit reference could
    /// then point at a stranger's item. The key is freed, so the same thing can come back after a reconnect.
    pub fn remove_connection(&mut self, id: &str, revoked: bool, now: i64) -> Result<usize> {
        if !valid_connection_id(id) {
            return Err(StoreError::Db("not a connection id".into()));
        }
        let tx = self.write_tx()?;
        let exists: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM connections WHERE id = ?1)", [id], |r| r.get(0))?;
        if !exists {
            return Err(StoreError::Db("no such connection".into()));
        }
        let mut derived: Vec<i64> = {
            let mut st = tx.prepare("SELECT id FROM items WHERE account = ?1 OR dedupe_key LIKE '%:' || ?1 || ':%'")?;
            let ids = st.query_map([id], |r| r.get(0))?;
            ids.collect::<std::result::Result<_, _>>()?
        };
        // A derived to-do set to repeat copied its title into a series and makes new period items from it:
        // the series goes, and so does every item it made (decision 0017 section 6.1).
        let mut next = 0;
        while next < derived.len() {
            let subject = format!("todo:{}", derived[next]);
            next += 1;
            tx.execute("DELETE FROM rule_state WHERE subject = ?1", [&subject])?;
            let made: Vec<i64> = {
                let mut st = tx.prepare("SELECT id FROM items WHERE dedupe_key LIKE 'due:' || ?1 || ':%'")?;
                let ids = st.query_map([&subject], |r| r.get(0))?;
                ids.collect::<std::result::Result<_, _>>()?
            };
            for m in made {
                if !derived.contains(&m) {
                    derived.push(m);
                }
            }
        }
        for item in &derived {
            // `purged_at` first: an item's history can be deleted only once it is set.
            tx.execute(
                "UPDATE items SET purged_at = COALESCE(purged_at, ?2), title = '', why = '', account = NULL, external = NULL,
                   subject = NULL, action = 'none', action_ref = NULL, dedupe_key = 'removed:' || id WHERE id = ?1",
                params![item, now],
            )?;
            tx.execute("DELETE FROM item_events WHERE item = ?1", [item])?;
            tx.execute("DELETE FROM notifications WHERE item = ?1", [item])?;
        }
        let provider: String = tx.query_row("SELECT provider FROM connections WHERE id = ?1", [id], |r| r.get(0))?;
        Store::forget_gmail_in(&tx, id)?;
        Store::forget_calendar_in(&tx, id)?;
        Store::forget_tasks_in(&tx, id)?;
        Store::forget_notes_in(&tx, id)?;
        tx.execute("DELETE FROM connections WHERE id = ?1", [id])?;
        audit(&tx, now, "connector_removed", serde_json::json!({ "connection": id, "provider": provider, "items": derived.len(), "revoked": if provider == "google" { serde_json::json!(revoked) } else { serde_json::Value::Null } }))?;
        tx.commit()?;
        Ok(derived.len())
    }

    /// The only JSON the web view gets about connections. The address, label, plain-words access and last
    /// sync: never a token, a client or a secret.
    pub fn connections_view_json(&self) -> Result<serde_json::Value> {
        let paused = self.paused()?;
        let rows: Vec<serde_json::Value> = self
            .connections()?
            .iter()
            .map(|c| {
                serde_json::json!({
                    "id": c.id, "provider": c.provider, "address": c.address, "label": c.label.as_str(),
                    "enabled": c.enabled, "access": access_words(&c.scopes), "last_sync": c.last_sync,
                    "mail": c.scopes.split_whitespace().any(|s| s == "https://www.googleapis.com/auth/gmail.readonly"),
                    "calendar": c.scopes.split_whitespace().any(|s| s == "https://www.googleapis.com/auth/calendar.events.readonly"),
                    "tasks": c.scopes.split_whitespace().any(|s| s == "https://www.googleapis.com/auth/tasks"),
                    "tasks_link": self.tasks_view_json(&c.id).unwrap_or(serde_json::Value::Null),
                    "notes": c.provider == "notes",
                })
            })
            .collect();
        Ok(serde_json::json!({ "paused": paused, "connections": rows }))
    }
}

impl Store {
    /// The user's own blocked domains, space, comma or line separated. Empty by default; editing it is #174.
    pub fn blocked_domains(&self) -> Result<Vec<String>> {
        let value: Option<String> =
            self.conn.query_row("SELECT value FROM settings WHERE key = 'blocked_domains'", [], |r| r.get(0)).optional()?;
        Ok(value.unwrap_or_default().split(|c: char| c.is_whitespace() || c == ',').filter(|d| !d.is_empty()).map(str::to_string).collect())
    }
}
