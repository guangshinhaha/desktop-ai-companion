//! What the calendar sync keeps (#176, decision 0017 sections 1 and 6, TD 2E). Prototype build only.
//! For each connection, the events of the next two days: id, start, end, title and the keyed hashes of the
//! attendees' addresses. Never a description, a place, a conference link, an attendee's name or an address.
//! The set is replaced at each sync and an event is gone once it ends. No model reads any of it: the match
//! to an open item is made here, by comparing hashes, when the page asks.

use super::{Result, Store, StoreError};
use rusqlite::{params, OptionalExtension};

/// How far ahead the meetings are read and shown: two days (TD 2E).
pub const WINDOW_SECS: i64 = 2 * 86_400;
/// The most events one connection keeps, and the most attendees one event keeps.
pub const MAX_EVENTS: usize = 100;
pub const MAX_PEOPLE: usize = 100;
/// The most open items shown beside one meeting.
pub const MAX_RELATED: usize = 3;

/// One meeting, already checked by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub id: String,
    pub start: i64,
    pub end: i64,
    pub title: String,
    /// Keyed hashes (64 hex) of the other attendees. The user's own address is not in it.
    pub people: Vec<String>,
}

/// An open item that involves a person at the meeting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Related {
    pub item: i64,
    pub title: String,
}

/// A meeting with the open items beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Meeting {
    pub connection: String,
    pub id: String,
    pub start: i64,
    pub end: i64,
    pub title: String,
    pub related: Vec<Related>,
}

impl Store {
    pub(super) fn migrate_calendar(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS calendar_events (
               connection TEXT NOT NULL, event TEXT NOT NULL, start INTEGER NOT NULL, end INTEGER NOT NULL,
               title TEXT NOT NULL, people TEXT NOT NULL,
               PRIMARY KEY (connection, event));
             CREATE TABLE IF NOT EXISTS calendar_state (connection TEXT PRIMARY KEY, last_run INTEGER NOT NULL);",
        )?;
        Ok(())
    }

    /// When the calendar of a connection was last read (unix seconds).
    pub fn calendar_last_run(&self, connection: &str) -> Result<Option<i64>> {
        Ok(self.conn.query_row("SELECT last_run FROM calendar_state WHERE connection = ?1", [connection], |r| r.get(0)).optional()?)
    }

    /// Replaces a connection's events with this read, in one transaction. An event that has already ended is
    /// not kept. Returns how many were kept.
    pub fn apply_calendar(&mut self, connection: &str, events: &[CalendarEvent], now: i64) -> Result<usize> {
        let tx = self.write_tx()?;
        let exists: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM connections WHERE id = ?1)", [connection], |r| r.get(0))?;
        if !exists {
            return Err(StoreError::Db("no such connection".into()));
        }
        tx.execute("DELETE FROM calendar_events WHERE connection = ?1", [connection])?;
        let mut kept = 0;
        for e in events.iter().filter(|e| e.end > now && e.start < now + WINDOW_SECS).take(MAX_EVENTS) {
            let people = serde_json::to_string(&e.people.iter().take(MAX_PEOPLE).collect::<Vec<_>>()).map_err(|_| StoreError::Db("people".into()))?;
            tx.execute(
                "INSERT OR REPLACE INTO calendar_events (connection, event, start, end, title, people) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![connection, e.id, e.start, e.end, e.title, people],
            )?;
            kept += 1;
        }
        tx.execute(
            "INSERT INTO calendar_state (connection, last_run) VALUES (?1, ?2) ON CONFLICT (connection) DO UPDATE SET last_run = excluded.last_run",
            params![connection, now],
        )?;
        tx.execute("UPDATE connections SET last_sync = ?2 WHERE id = ?1", params![connection, now])?;
        tx.commit()?;
        Ok(kept)
    }

    /// The meetings that have not ended and start before `until`, soonest first, each with the open items
    /// that involve one of its attendees. An item matches when it is open, belongs to the same account and
    /// its sender's hash (`external.from_hash`, put there by the mail sync) is among the meeting's. Reading
    /// writes nothing and calls no model.
    pub fn calendar_meetings(&self, now: i64, until: i64) -> Result<Vec<Meeting>> {
        let mut st = self.conn.prepare(
            "SELECT connection, event, start, end, title, people FROM calendar_events
             WHERE end > ?1 AND start < ?2 ORDER BY start, end, connection, event",
        )?;
        let events: Vec<(String, String, i64, i64, String, String)> = st
            .query_map(params![now, until], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
            .collect::<std::result::Result<_, _>>()?;
        // Open items that carry a person's hash, by account: id, title, due, hash.
        let mut st = self.conn.prepare(
            "SELECT account, id, title, due_at, external FROM items
             WHERE state = 'open' AND purged_at IS NULL AND account IS NOT NULL AND external IS NOT NULL
             ORDER BY due_at IS NULL, due_at, id",
        )?;
        let open: Vec<(String, i64, String, String)> = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(4)?)))?
            .collect::<std::result::Result<_, _>>()?;
        let hashed: Vec<(String, i64, String, String)> = open
            .into_iter()
            .filter_map(|(account, id, title, external)| {
                let v: serde_json::Value = serde_json::from_str(&external).ok()?;
                let hash = v.get("from_hash")?.as_str()?.to_string();
                Some((account, id, title, hash))
            })
            .collect();
        Ok(events
            .into_iter()
            .map(|(connection, id, start, end, title, people)| {
                let people: Vec<String> = serde_json::from_str(&people).unwrap_or_default();
                let related = hashed
                    .iter()
                    .filter(|(account, _, _, hash)| *account == connection && people.contains(hash))
                    .take(MAX_RELATED)
                    .map(|(_, item, title, _)| Related { item: *item, title: title.clone() })
                    .collect();
                Meeting { connection, id, start, end, title, related }
            })
            .collect())
    }

    /// Removes everything this module keeps for a connection. `remove_connection` calls it in its own
    /// transaction.
    pub(super) fn forget_calendar_in(tx: &rusqlite::Transaction<'_>, connection: &str) -> Result<()> {
        tx.execute("DELETE FROM calendar_events WHERE connection = ?1", [connection])?;
        tx.execute("DELETE FROM calendar_state WHERE connection = ?1", [connection])?;
        Ok(())
    }
}
