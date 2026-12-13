//! What the mail follow-up sync keeps (#174, decision 0017 sections 1, 2 and 6). Prototype build only.
//! Per connection: whether the user confirmed the preview, the read cursor, and the threads that already
//! have a follow-up (a thread id and an item id: no subject, address or body). Notes about a later reply sit
//! in `item_notes`. A mail body is never written here: only the model's short `what` and its quote, which
//! land in the item itself, and which the caller has already checked.

use super::items::{upsert_in, Action, ItemDraft, Kind, Origin, Owner, Via};
use super::{Result, Store, StoreError};
use rusqlite::{params, OptionalExtension};
use std::collections::HashMap;

/// The most threads one connection remembers. The service refuses more in one request, so the oldest are
/// pruned (by newest message) rather than ever stopping the sync.
pub const KNOWN_THREADS: i64 = 5000;

/// What the sync remembers about one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GmailState {
    /// The user has confirmed the preview of the first batch.
    pub confirmed: bool,
    /// Newest message time (unix seconds) the sync has fully handled. The next read starts here.
    pub cursor: Option<i64>,
    pub last_run: Option<i64>,
}

/// One follow-up the service found, checked and ready to become a `proposed` item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUp {
    pub thread: String,
    pub message: String,
    pub title: String,
    pub why: String,
    pub due_at: Option<i64>,
    /// JSON: who owes, the sender's display name and keyed hash, thread and message ids.
    pub external: String,
    /// Newest message of the thread when it was read, in unix milliseconds.
    pub internal_ms: i64,
}

/// A later message in a thread that already has a follow-up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadNote {
    pub item: i64,
    pub message: String,
    pub text: String,
    pub internal_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Applied {
    pub created: usize,
    pub noted: usize,
}

/// The `rule` of an item the mail sync made.
pub const RULE: &str = "gmail_followup";

/// The dedupe key: the account is in it, because thread ids are per mailbox (decision 0017 section 1).
pub fn dedupe_key(connection: &str, thread: &str, message: &str) -> String {
    format!("followup:gmail:{connection}:{thread}:{message}")
}

impl Store {
    pub(super) fn migrate_gmail(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS gmail_state (
               connection TEXT PRIMARY KEY,
               confirmed INTEGER NOT NULL DEFAULT 0 CHECK (confirmed IN (0, 1)),
               cursor INTEGER, last_run INTEGER);
             CREATE TABLE IF NOT EXISTS gmail_threads (
               connection TEXT NOT NULL, thread TEXT NOT NULL, item INTEGER NOT NULL, last_ms INTEGER NOT NULL,
               PRIMARY KEY (connection, thread));
             CREATE TABLE IF NOT EXISTS item_notes (
               item INTEGER NOT NULL, message TEXT NOT NULL, at INTEGER NOT NULL, text TEXT NOT NULL,
               PRIMARY KEY (item, message));
             -- A purged or disconnected item takes its notes with it (both set `purged_at`).
             CREATE TRIGGER IF NOT EXISTS item_notes_purge AFTER UPDATE OF purged_at ON items
               WHEN NEW.purged_at IS NOT NULL
               BEGIN DELETE FROM item_notes WHERE item = NEW.id; END;",
        )?;
        Ok(())
    }

    /// The sync state of a connection; all clear for one that has none yet.
    pub fn gmail_state(&self, connection: &str) -> Result<GmailState> {
        let row: Option<(bool, Option<i64>, Option<i64>)> = self
            .conn
            .query_row("SELECT confirmed, cursor, last_run FROM gmail_state WHERE connection = ?1", [connection], |r| {
                Ok((r.get::<_, i64>(0)? == 1, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        Ok(row.map(|(confirmed, cursor, last_run)| GmailState { confirmed, cursor, last_run }).unwrap_or(GmailState {
            confirmed: false,
            cursor: None,
            last_run: None,
        }))
    }

    /// The user's yes to the first batch. One-way: nothing here takes it back, and disconnecting deletes the
    /// row, so a reconnect previews again.
    pub fn gmail_confirm(&mut self, connection: &str) -> Result<()> {
        let tx = self.write_tx()?;
        require_connection(&tx, connection)?;
        tx.execute(
            "INSERT INTO gmail_state (connection, confirmed) VALUES (?1, 1)
             ON CONFLICT (connection) DO UPDATE SET confirmed = 1",
            [connection],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Threads that already have a follow-up (in any state), with the newest message seen: thread id, item
    /// id, unix milliseconds. A later message in one of them adds a note and never a new item.
    pub fn gmail_threads(&self, connection: &str) -> Result<Vec<(String, i64, i64)>> {
        let mut st = self.conn.prepare("SELECT thread, item, last_ms FROM gmail_threads WHERE connection = ?1 ORDER BY thread")?;
        let rows = st.query_map([connection], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Records one finished read in one transaction: new follow-ups as `proposed` items (an upsert on the
    /// dedupe key, so a repeat changes nothing), notes on live items, the cursor and the time of the run.
    /// Items come in through `Via::Assistant`, so the store itself refuses any that would start open.
    pub fn apply_gmail(&mut self, connection: &str, follow_ups: &[FollowUp], notes: &[ThreadNote], cursor: Option<i64>, now: i64) -> Result<Applied> {
        let tx = self.write_tx()?;
        require_connection(&tx, connection)?;
        let mut applied = Applied::default();
        for f in follow_ups {
            let key = dedupe_key(connection, &f.thread, &f.message);
            let existed: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM items WHERE dedupe_key = ?1)", [&key], |r| r.get(0))?;
            let id = upsert_in(
                &tx,
                &ItemDraft {
                    kind: Kind::FollowUp,
                    title: &f.title,
                    why: &f.why,
                    rule: RULE,
                    owner: Owner::Me,
                    account: Some(connection),
                    external: Some(&f.external),
                    subject: Some(&f.thread),
                    dedupe_key: &key,
                    due_at: f.due_at,
                    // Code chooses the action. Mail never names one (TD 2I).
                    action: Action::None,
                    classification: "personal",
                    origin: Origin::Outside,
                },
                Via::Assistant,
                now,
            )?;
            if !existed {
                applied.created += 1;
            }
            tx.execute(
                "INSERT INTO gmail_threads (connection, thread, item, last_ms) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (connection, thread) DO UPDATE SET last_ms = MAX(last_ms, excluded.last_ms)",
                params![connection, f.thread, id, f.internal_ms],
            )?;
        }
        for n in notes {
            // Only a thread this connection already follows, and only while its item is still live.
            let live: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM gmail_threads t JOIN items i ON i.id = t.item
                   WHERE t.connection = ?1 AND t.item = ?2 AND i.purged_at IS NULL AND i.state IN ('proposed', 'open', 'snoozed'))",
                params![connection, n.item],
                |r| r.get(0),
            )?;
            tx.execute(
                "UPDATE gmail_threads SET last_ms = MAX(last_ms, ?3) WHERE connection = ?1 AND item = ?2",
                params![connection, n.item, n.internal_ms],
            )?;
            if live {
                let added = tx.execute(
                    "INSERT OR IGNORE INTO item_notes (item, message, at, text) VALUES (?1, ?2, ?3, ?4)",
                    params![n.item, n.message, now, n.text],
                )?;
                applied.noted += added;
            }
        }
        // The process takes at most KNOWN_THREADS, so the table may not grow past it: the oldest go first. A
        // pruned thread that gets a new message is read as a new thread; the dedupe key makes that a repeat.
        tx.execute(
            "DELETE FROM gmail_threads WHERE connection = ?1 AND thread NOT IN
               (SELECT thread FROM gmail_threads WHERE connection = ?1 ORDER BY last_ms DESC, thread LIMIT ?2)",
            params![connection, KNOWN_THREADS],
        )?;
        tx.execute(
            "INSERT INTO gmail_state (connection, cursor, last_run) VALUES (?1, ?2, ?3)
             ON CONFLICT (connection) DO UPDATE SET
               cursor = CASE WHEN excluded.cursor IS NULL THEN cursor WHEN cursor IS NULL THEN excluded.cursor
                             ELSE MAX(cursor, excluded.cursor) END,
               last_run = excluded.last_run",
            params![connection, cursor, now],
        )?;
        tx.execute("UPDATE connections SET last_sync = ?2 WHERE id = ?1", params![connection, now])?;
        tx.commit()?;
        Ok(applied)
    }

    /// The newest note on each item that has one, for the list.
    pub fn latest_notes(&self) -> Result<HashMap<i64, String>> {
        let mut st = self.conn.prepare(
            "SELECT item, text FROM item_notes n WHERE rowid = (SELECT MAX(rowid) FROM item_notes WHERE item = n.item)",
        )?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Removes everything this module keeps for a connection. `remove_connection` calls it in its own
    /// transaction; the notes go with their items (the trigger above).
    pub(super) fn forget_gmail_in(tx: &rusqlite::Transaction<'_>, connection: &str) -> Result<()> {
        tx.execute("DELETE FROM gmail_state WHERE connection = ?1", [connection])?;
        tx.execute("DELETE FROM gmail_threads WHERE connection = ?1", [connection])?;
        Ok(())
    }
}

fn require_connection(tx: &rusqlite::Transaction<'_>, id: &str) -> Result<()> {
    let ok: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM connections WHERE id = ?1)", [id], |r| r.get(0))?;
    if ok {
        Ok(())
    } else {
        Err(StoreError::Db("no such connection".into()))
    }
}
