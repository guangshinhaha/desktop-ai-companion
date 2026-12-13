//! What the meeting-notes sync keeps (#262, decision 0023, decision 0017 sections 1, 2 and 6). Prototype build
//! only. Per connection: whether the user confirmed the preview, the read cursor, and the notes already read (a
//! note id and a time: no title, no text). The proposed items themselves are ordinary items. A note's body is
//! never written here: only the model's short `what` and its quote, which land in the item, and which the
//! caller has already checked against the note.

use super::items::{upsert_in, Action, ItemDraft, Kind, Origin, Owner, Via};
use super::{Result, Store, StoreError};
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};

/// The most notes one connection remembers. The service refuses more in one request, so the oldest are
/// pruned rather than ever stopping the sync.
pub const KNOWN_NOTES: i64 = 5000;

/// The `rule` of an item the notes sync made.
pub const RULE: &str = "meeting_notes";

/// What the sync remembers about one connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotesState {
    pub confirmed: bool,
    /// Newest note time (unix milliseconds) the sync has fully handled. The next read starts here.
    pub cursor_ms: Option<i64>,
    pub last_run: Option<i64>,
}

/// One to-do the service found, checked and ready to become a `proposed` item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteTodo {
    pub note: String,
    pub title: String,
    pub why: String,
    pub due_at: Option<i64>,
    /// Mine (a to-do) or someone else's (a follow-up: waiting on them).
    pub mine: bool,
    /// JSON pointer to the source: the note id and who owes it. No text from the note.
    pub external: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NotesApplied {
    pub created: usize,
}

/// The dedupe key: the connection is in it (a disconnect finds its items by it), then the note, then a short
/// hash of what the to-do says, so two to-dos from one note stay apart and a repeat changes nothing.
pub fn dedupe_key(connection: &str, note: &str, what: &str) -> String {
    let norm: String = what.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let digest = Sha256::digest(norm.as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("notes:{connection}:{note}:{hex}")
}

impl Store {
    pub(super) fn migrate_meeting_notes(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS notes_state (
               connection TEXT PRIMARY KEY,
               confirmed INTEGER NOT NULL DEFAULT 0 CHECK (confirmed IN (0, 1)),
               cursor_ms INTEGER, last_run INTEGER);
             CREATE TABLE IF NOT EXISTS notes_seen (
               connection TEXT NOT NULL, note TEXT NOT NULL, at_ms INTEGER NOT NULL,
               PRIMARY KEY (connection, note));",
        )?;
        Ok(())
    }

    pub fn notes_state(&self, connection: &str) -> Result<NotesState> {
        let row: Option<(bool, Option<i64>, Option<i64>)> = self
            .conn
            .query_row("SELECT confirmed, cursor_ms, last_run FROM notes_state WHERE connection = ?1", [connection], |r| {
                Ok((r.get::<_, i64>(0)? == 1, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        Ok(row.map(|(confirmed, cursor_ms, last_run)| NotesState { confirmed, cursor_ms, last_run }).unwrap_or(NotesState {
            confirmed: false,
            cursor_ms: None,
            last_run: None,
        }))
    }

    /// The user's yes to the first batch. One-way; disconnecting deletes the row, so a reconnect previews again.
    pub fn notes_confirm(&mut self, connection: &str) -> Result<()> {
        let tx = self.write_tx()?;
        require_notes_connection(&tx, connection)?;
        tx.execute(
            "INSERT INTO notes_state (connection, confirmed) VALUES (?1, 1) ON CONFLICT (connection) DO UPDATE SET confirmed = 1",
            [connection],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Notes already read: note id and the time (ms) of the note.
    pub fn notes_seen(&self, connection: &str) -> Result<Vec<(String, i64)>> {
        let mut st = self.conn.prepare("SELECT note, at_ms FROM notes_seen WHERE connection = ?1 ORDER BY note")?;
        let rows = st.query_map([connection], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Records one finished read in one transaction: new to-dos as `proposed` items (an upsert on the dedupe
    /// key, so a repeat changes nothing), the notes now read, the cursor and the time of the run. Items come in
    /// through `Via::Assistant` with `Origin::Outside`, so the store itself refuses any that would start open.
    pub fn apply_notes(&mut self, connection: &str, todos: &[NoteTodo], seen: &[(String, i64)], cursor_ms: Option<i64>, now: i64) -> Result<NotesApplied> {
        let tx = self.write_tx()?;
        require_notes_connection(&tx, connection)?;
        let mut applied = NotesApplied::default();
        for t in todos {
            let key = dedupe_key(connection, &t.note, &t.title);
            let existed: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM items WHERE dedupe_key = ?1)", [&key], |r| r.get(0))?;
            upsert_in(
                &tx,
                &ItemDraft {
                    kind: if t.mine { Kind::Todo } else { Kind::FollowUp },
                    title: &t.title,
                    why: &t.why,
                    rule: RULE,
                    owner: Owner::Me,
                    account: Some(connection),
                    external: Some(&t.external),
                    subject: Some(&t.note),
                    dedupe_key: &key,
                    due_at: t.due_at,
                    // Code chooses the action. A note never names one (TD 2I).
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
        }
        for (note, at_ms) in seen {
            tx.execute(
                "INSERT INTO notes_seen (connection, note, at_ms) VALUES (?1, ?2, ?3) ON CONFLICT (connection, note) DO UPDATE SET at_ms = excluded.at_ms",
                params![connection, note, at_ms],
            )?;
        }
        tx.execute(
            "DELETE FROM notes_seen WHERE connection = ?1 AND note NOT IN
               (SELECT note FROM notes_seen WHERE connection = ?1 ORDER BY at_ms DESC, note LIMIT ?2)",
            params![connection, KNOWN_NOTES],
        )?;
        tx.execute(
            "INSERT INTO notes_state (connection, cursor_ms, last_run) VALUES (?1, ?2, ?3)
             ON CONFLICT (connection) DO UPDATE SET
               cursor_ms = CASE WHEN excluded.cursor_ms IS NULL THEN cursor_ms WHEN cursor_ms IS NULL THEN excluded.cursor_ms
                                ELSE MAX(cursor_ms, excluded.cursor_ms) END,
               last_run = excluded.last_run",
            params![connection, cursor_ms, now],
        )?;
        tx.execute("UPDATE connections SET last_sync = ?2 WHERE id = ?1", params![connection, now])?;
        tx.commit()?;
        Ok(applied)
    }

    /// Removes everything this module keeps for a connection. `remove_connection` calls it in its own transaction.
    pub(super) fn forget_notes_in(tx: &rusqlite::Transaction<'_>, connection: &str) -> Result<()> {
        tx.execute("DELETE FROM notes_state WHERE connection = ?1", [connection])?;
        tx.execute("DELETE FROM notes_seen WHERE connection = ?1", [connection])?;
        Ok(())
    }
}

fn require_notes_connection(tx: &rusqlite::Transaction<'_>, id: &str) -> Result<()> {
    let ok: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM connections WHERE id = ?1 AND provider = 'notes')", [id], |r| r.get(0))?;
    if ok {
        Ok(())
    } else {
        Err(StoreError::Db("no such connection".into()))
    }
}
