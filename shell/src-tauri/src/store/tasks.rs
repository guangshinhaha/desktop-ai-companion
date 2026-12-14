//! What the Google Tasks sync keeps (#177, decision 0017 sections 1, 6 and 7, TD 2E). Prototype build only.
//! For each connection: the one list the user linked, a link between a local item and a Google task with the
//! values both sides agreed on last (`g_*`), and the inserts that may have been half-sent.
//!
//! The last agreed values are what make the sync converge. A local edit is "the item differs from what was
//! agreed"; a Google edit is "the task differs from what was agreed". Nothing is queued as a diff, so a push
//! that runs twice sends the same values twice and a crash between a push and the note of it is repaired by the
//! next pull. Only an insert needs a row of its own (`pending_changes`): Google takes no client id, so a crash
//! after the insert but before its id was saved would send the task twice.
//!
//! Item text lives in the encrypted store like every item. Nothing here is a token, an address or a note: a
//! task's notes are neither read into the store nor changed (the item has no field for them).

use super::items::{apply_in, upsert_in};
use super::{Action, ItemDraft, ItemEvent, Kind, Origin, Owner, Result, State, Store, StoreError, Via};
use rusqlite::{params, OptionalExtension, Transaction};

/// The rule name and the key prefix of an item that came from a Google task.
pub const RULE: &str = "google_tasks";

/// `task:google:<connection>:<task id>`: one item per Google task. It holds the connection id between colons, so
/// a disconnect finds it (`remove_connection`).
pub fn dedupe_key(connection: &str, task: &str) -> String {
    format!("task:google:{connection}:{task}")
}

/// The list a connection is linked to. Chosen by the user, never by a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TasksLink {
    pub connection: String,
    pub list_id: String,
    pub list_title: String,
    pub linked_at: i64,
    /// Whether to-dos the user types here go to this list. At most one connection has it.
    pub sends_new: bool,
    pub last_run: Option<i64>,
    /// The newest `updated` Google sent, for `updatedMin`.
    pub watermark: Option<String>,
}

/// What both sides agreed on last, for one task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agreed {
    pub title: String,
    /// `YYYY-MM-DD`, Google keeps only a date.
    pub due: Option<String>,
    pub completed: bool,
    pub updated: String,
}

/// A linked item as the sync reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedItem {
    pub item: i64,
    pub task: String,
    pub title: String,
    pub due_at: Option<i64>,
    pub state: State,
    /// Whether the user (in the app or on the phone channel) made the item's latest move, as opposed to a rule
    /// or the sync. Only the user's own moves are pushed.
    pub moved_by_user: bool,
    pub agreed: Agreed,
}

/// A to-do the user typed that has no Google task yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTodo {
    pub item: i64,
    pub title: String,
    pub due_at: Option<i64>,
}

/// An insert that may have reached Google without its id being saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub item: i64,
    pub fingerprint: String,
    pub ambiguous: bool,
    pub started_at: i64,
}

/// What a remote task changes here. A `None` leaves that part alone. `local_*` change the item; `agree_*` move
/// the agreed value, which is the same value when the item took it and may be set alone when both sides
/// already held it.
#[derive(Debug, Clone, Default)]
pub struct Reconciled {
    pub local_title: Option<String>,
    pub local_due_at: Option<Option<i64>>,
    pub local_completed: Option<bool>,
    /// `personal`, or `unknown` for text the model filter would hold back (see `connectors::tasks::classify`).
    pub classification: Option<&'static str>,
    pub agree_title: Option<String>,
    pub agree_due: Option<Option<String>>,
    pub agree_completed: Option<bool>,
    pub updated: Option<String>,
}

fn refused(why: &str) -> StoreError {
    StoreError::Db(why.into())
}

fn read_link(r: &rusqlite::Row<'_>) -> rusqlite::Result<TasksLink> {
    Ok(TasksLink {
        connection: r.get(0)?,
        list_id: r.get(1)?,
        list_title: r.get(2)?,
        linked_at: r.get(3)?,
        sends_new: r.get::<_, i64>(4)? == 1,
        last_run: r.get(5)?,
        watermark: r.get(6)?,
    })
}

const LINK_COLUMNS: &str = "connection, list_id, list_title, linked_at, sends_new, last_run, watermark";

impl Store {
    /// The tables. Additive and idempotent.
    pub(super) fn migrate_tasks(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS tasks_state (
               connection TEXT PRIMARY KEY, list_id TEXT NOT NULL, list_title TEXT NOT NULL,
               linked_at INTEGER NOT NULL,
               sends_new INTEGER NOT NULL DEFAULT 0 CHECK (sends_new IN (0, 1)),
               last_run INTEGER, watermark TEXT);
             -- At most one connection takes the user's new to-dos, whatever writes the row.
             CREATE UNIQUE INDEX IF NOT EXISTS tasks_state_one_sender ON tasks_state (sends_new) WHERE sends_new = 1;
             CREATE TABLE IF NOT EXISTS task_links (
               item INTEGER PRIMARY KEY, connection TEXT NOT NULL, list_id TEXT NOT NULL, task_id TEXT NOT NULL,
               g_title TEXT NOT NULL, g_due TEXT, g_completed INTEGER NOT NULL CHECK (g_completed IN (0, 1)),
               g_updated TEXT NOT NULL,
               UNIQUE (connection, list_id, task_id));
             CREATE TABLE IF NOT EXISTS pending_changes (
               item INTEGER PRIMARY KEY, connection TEXT NOT NULL, list_id TEXT NOT NULL,
               op TEXT NOT NULL CHECK (op = 'insert'), fingerprint TEXT NOT NULL,
               state TEXT NOT NULL CHECK (state IN ('sending', 'ambiguous')), started_at INTEGER NOT NULL);",
        )?;
        Ok(())
    }

    pub fn tasks_link(&self, connection: &str) -> Result<Option<TasksLink>> {
        Ok(self
            .conn
            .query_row(&format!("SELECT {LINK_COLUMNS} FROM tasks_state WHERE connection = ?1"), [connection], read_link)
            .optional()?)
    }

    /// Every linked connection, oldest link first.
    pub fn tasks_links(&self) -> Result<Vec<TasksLink>> {
        let mut st = self.conn.prepare(&format!("SELECT {LINK_COLUMNS} FROM tasks_state ORDER BY linked_at, connection"))?;
        let rows = st.query_map([], read_link)?.collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// Links a connection to the one list the user picked. Refused for an account that is not on, one with no
    /// tasks access, and one that already has a list (unlink first). The first list linked takes the user's new
    /// to-dos unless another connection already does.
    pub fn link_tasks_list(&mut self, connection: &str, list_id: &str, list_title: &str, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        let (label, enabled, scopes): (String, i64, String) = tx
            .query_row("SELECT label, enabled, scopes FROM connections WHERE id = ?1", [connection], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?
            .ok_or_else(|| refused("no such connection"))?;
        if label != "personal" || enabled != 1 {
            return Err(refused("only a personal account that is on can link a list"));
        }
        if !scopes.split_whitespace().any(|s| s == "https://www.googleapis.com/auth/tasks") {
            return Err(refused("this account was connected without tasks"));
        }
        if list_id.trim().is_empty() || list_title.trim().is_empty() {
            return Err(refused("a list needs an id and a name"));
        }
        let taken: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM tasks_state WHERE connection = ?1)", [connection], |r| r.get(0))?;
        if taken {
            return Err(refused("this account already has a list linked"));
        }
        let sender: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM tasks_state WHERE sends_new = 1)", [], |r| r.get(0))?;
        tx.execute(
            "INSERT INTO tasks_state (connection, list_id, list_title, linked_at, sends_new) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![connection, list_id, list_title.trim(), now, i64::from(!sender)],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The user moves "new to-dos go here" to this connection.
    pub fn set_tasks_sender(&mut self, connection: &str) -> Result<()> {
        let tx = self.write_tx()?;
        let linked: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM tasks_state WHERE connection = ?1)", [connection], |r| r.get(0))?;
        if !linked {
            return Err(refused("this account has no list linked"));
        }
        tx.execute("UPDATE tasks_state SET sends_new = 0 WHERE sends_new = 1", [])?;
        tx.execute("UPDATE tasks_state SET sends_new = 1 WHERE connection = ?1", [connection])?;
        tx.commit()?;
        Ok(())
    }

    /// Stops syncing a connection's list. The items that came from it are blanked the way a disconnect blanks
    /// them; an item made in the app keeps its text and loses its link. Nothing changes in Google. Returns how
    /// many items were blanked.
    pub fn unlink_tasks_list(&mut self, connection: &str, now: i64) -> Result<usize> {
        let tx = self.write_tx()?;
        let n = Store::blank_task_items_in(&tx, connection, now)?;
        Store::forget_tasks_in(&tx, connection)?;
        tx.commit()?;
        Ok(n)
    }

    /// Blanks the items that came from this connection's tasks. Blanked, not deleted: `items.id` is reused by
    /// SQLite once freed (see `remove_connection`).
    fn blank_task_items_in(tx: &Transaction<'_>, connection: &str, now: i64) -> Result<usize> {
        let ids: Vec<i64> = {
            let mut st = tx.prepare("SELECT id FROM items WHERE dedupe_key LIKE 'task:google:' || ?1 || ':%'")?;
            let ids = st.query_map([connection], |r| r.get(0))?;
            ids.collect::<std::result::Result<_, _>>()?
        };
        for id in &ids {
            tx.execute(
                "UPDATE items SET purged_at = COALESCE(purged_at, ?2), title = '', why = '', account = NULL, external = NULL,
                   subject = NULL, action = 'none', action_ref = NULL, dedupe_key = 'removed:' || id WHERE id = ?1",
                params![id, now],
            )?;
            tx.execute("DELETE FROM item_events WHERE item = ?1", [id])?;
            tx.execute("DELETE FROM notifications WHERE item = ?1", [id])?;
        }
        Ok(ids.len())
    }

    /// Removes everything this module keeps for a connection. `remove_connection` calls it in its own
    /// transaction; items made in the app lose their link and keep their text.
    pub(super) fn forget_tasks_in(tx: &Transaction<'_>, connection: &str) -> Result<()> {
        tx.execute("DELETE FROM task_links WHERE connection = ?1", [connection])?;
        tx.execute("DELETE FROM pending_changes WHERE connection = ?1", [connection])?;
        tx.execute("DELETE FROM tasks_state WHERE connection = ?1", [connection])?;
        Ok(())
    }

    /// The retention purge's share: a purged item has no link (decision 0017 section 6.7).
    pub(super) fn forget_task_link_in(tx: &Transaction<'_>, item: i64) -> Result<()> {
        tx.execute("DELETE FROM task_links WHERE item = ?1", [item])?;
        tx.execute("DELETE FROM pending_changes WHERE item = ?1", [item])?;
        Ok(())
    }

    /// Every item linked to a task of this connection's list, with what was agreed, oldest first.
    pub fn tasks_linked(&self, connection: &str) -> Result<Vec<LinkedItem>> {
        let mut st = self.conn.prepare(
            "SELECT l.item, l.task_id, i.title, i.due_at, i.state, l.g_title, l.g_due, l.g_completed, l.g_updated,
               COALESCE((SELECT via IN ('shell', 'channel') FROM item_events e
                 WHERE e.item = i.id AND e.event <> 'edited' AND substr(e.event, 1, 5) <> 'work_' ORDER BY e.id DESC LIMIT 1), 0)
             FROM task_links l JOIN items i ON i.id = l.item
             WHERE l.connection = ?1 AND i.purged_at IS NULL ORDER BY l.item",
        )?;
        let mut rows = st.query([connection])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            out.push(LinkedItem {
                item: r.get(0)?,
                task: r.get(1)?,
                title: r.get(2)?,
                due_at: r.get(3)?,
                state: State::parse(&r.get::<_, String>(4)?)?,
                moved_by_user: r.get::<_, i64>(9)? == 1,
                agreed: Agreed { title: r.get(5)?, due: r.get(6)?, completed: r.get::<_, i64>(7)? == 1, updated: r.get(8)? },
            });
        }
        Ok(out)
    }

    /// The to-dos the user typed since the list was linked that have no Google task and no insert in flight.
    /// Only the user's own: an item whose first record was written by the user in the app or on the phone
    /// channel, never one a rule, the assistant, a sync or a mail follow-up made.
    pub fn tasks_unsent(&self, connection: &str) -> Result<Vec<NewTodo>> {
        let Some(link) = self.tasks_link(connection)? else { return Ok(vec![]) };
        if !link.sends_new {
            return Ok(vec![]);
        }
        let mut st = self.conn.prepare(
            "SELECT i.id, i.title, i.due_at FROM items i
             WHERE i.kind = 'todo' AND i.owner = 'me' AND i.rule = 'typed' AND i.purged_at IS NULL
               AND i.state IN ('open', 'snoozed') AND i.created_at >= ?1
               AND (SELECT via FROM item_events e WHERE e.item = i.id AND e.event = 'created') IN ('shell', 'channel')
               AND NOT EXISTS (SELECT 1 FROM task_links l WHERE l.item = i.id)
               AND NOT EXISTS (SELECT 1 FROM pending_changes p WHERE p.item = i.id)
             ORDER BY i.id",
        )?;
        let rows = st
            .query_map([link.linked_at], |r| Ok(NewTodo { item: r.get(0)?, title: r.get(1)?, due_at: r.get(2)? }))?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// The task ids of a connection that already belong to an item, so a pull knows which are new.
    pub fn tasks_linked_ids(&self, connection: &str) -> Result<Vec<String>> {
        let mut st = self.conn.prepare("SELECT task_id FROM task_links WHERE connection = ?1")?;
        let rows = st.query_map([connection], |r| r.get(0))?.collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// A new item for a Google task nobody here has seen, with its link, in one transaction. It starts open (it
    /// is the user's own task) or done, with `via = sync`. The key is the task's, so writing it again is the same
    /// item. Returns the item id.
    pub fn task_create_from_remote(&mut self, connection: &str, list_id: &str, task: &str, title: &str, due_at: Option<i64>, classification: &str, agreed: &Agreed, now: i64) -> Result<i64> {
        let tx = self.write_tx()?;
        let key = dedupe_key(connection, task);
        let external = serde_json::json!({ "task": task, "list": list_id }).to_string();
        let draft = ItemDraft {
            kind: Kind::Todo,
            title,
            why: "From Google Tasks",
            rule: RULE,
            owner: Owner::Me,
            account: Some(connection),
            external: Some(&external),
            subject: None,
            dedupe_key: &key,
            due_at,
            action: Action::None,
            classification,
            origin: Origin::Typed,
        };
        let id = upsert_in(&tx, &draft, Via::Sync, now)?;
        if agreed.completed {
            let state: String = tx.query_row("SELECT state FROM items WHERE id = ?1", [id], |r| r.get(0))?;
            if matches!(State::parse(&state)?, State::Open | State::Snoozed) {
                apply_in(&tx, id, ItemEvent::Done, Via::Sync, None, now)?;
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO task_links (item, connection, list_id, task_id, g_title, g_due, g_completed, g_updated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, connection, list_id, task, agreed.title, agreed.due, i64::from(agreed.completed), agreed.updated],
        )?;
        tx.commit()?;
        Ok(id)
    }

    /// Applies what the sync decided for one linked item, in one transaction. A completion or a reopening is
    /// a state move with `via = sync`, through the same table as any other move; a title or date goes in as
    /// written. The agreed values move with the item, so the next sync sees no difference.
    pub fn task_reconcile(&mut self, item: i64, change: &Reconciled, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        let state: String = tx
            .query_row("SELECT state FROM items WHERE id = ?1 AND purged_at IS NULL", [item], |r| r.get(0))
            .optional()?
            .ok_or_else(|| refused("no such item"))?;
        let state = State::parse(&state)?;
        // A closed item keeps the time it was closed (the purge counts from it), so it takes no new text.
        let open = matches!(state, State::Proposed | State::Open | State::Snoozed);
        if let Some(t) = &change.local_title {
            if open {
                tx.execute("UPDATE items SET title = ?2, updated_at = ?3 WHERE id = ?1", params![item, t, now])?;
            }
        }
        if let Some(d) = &change.local_due_at {
            if open {
                tx.execute("UPDATE items SET due_at = ?2, updated_at = ?3 WHERE id = ?1", params![item, d, now])?;
            }
        }
        if let Some(c) = change.classification {
            tx.execute("UPDATE items SET classification = ?2 WHERE id = ?1", params![item, c])?;
        }
        match change.local_completed {
            Some(true) if matches!(state, State::Open | State::Snoozed) => {
                apply_in(&tx, item, ItemEvent::Done, Via::Sync, None, now)?;
            }
            Some(false) if state == State::Done => {
                apply_in(&tx, item, ItemEvent::Undo, Via::Sync, None, now)?;
            }
            _ => {}
        }
        if let Some(t) = &change.agree_title {
            tx.execute("UPDATE task_links SET g_title = ?2 WHERE item = ?1", params![item, t])?;
        }
        if let Some(d) = &change.agree_due {
            tx.execute("UPDATE task_links SET g_due = ?2 WHERE item = ?1", params![item, d])?;
        }
        if let Some(c) = change.agree_completed {
            tx.execute("UPDATE task_links SET g_completed = ?2 WHERE item = ?1", params![item, i64::from(c)])?;
        }
        if let Some(u) = &change.updated {
            tx.execute("UPDATE task_links SET g_updated = ?2 WHERE item = ?1", params![item, u])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Google no longer has this task. The item is dismissed here (with undo, which is #178's to offer) and the
    /// link is dropped; an item already closed stays as it is. Nothing is sent to Google.
    pub fn task_gone_in_google(&mut self, item: i64, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        let state: Option<String> = tx.query_row("SELECT state FROM items WHERE id = ?1 AND purged_at IS NULL", [item], |r| r.get(0)).optional()?;
        if let Some(state) = state {
            if matches!(State::parse(&state)?, State::Proposed | State::Open | State::Snoozed) {
                apply_in(&tx, item, ItemEvent::Dismiss, Via::Sync, Some("Deleted in Google Tasks"), now)?;
            }
        }
        tx.execute("DELETE FROM task_links WHERE item = ?1", [item])?;
        tx.commit()?;
        Ok(())
    }

    /// Notes that a sync of this connection finished: when, and the newest `updated` it saw.
    pub fn tasks_done(&mut self, connection: &str, watermark: Option<&str>, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        tx.execute(
            "UPDATE tasks_state SET last_run = ?2, watermark = COALESCE(?3, watermark) WHERE connection = ?1",
            params![connection, now, watermark],
        )?;
        tx.execute("UPDATE connections SET last_sync = ?2 WHERE id = ?1", params![connection, now])?;
        tx.commit()?;
        Ok(())
    }

    // ------------------------------------------------------------ the insert in flight

    pub fn tasks_pending(&self, connection: &str) -> Result<Vec<Pending>> {
        let mut st = self
            .conn
            .prepare("SELECT item, fingerprint, state, started_at FROM pending_changes WHERE connection = ?1 ORDER BY item")?;
        let rows = st
            .query_map([connection], |r| Ok(Pending { item: r.get(0)?, fingerprint: r.get(1)?, ambiguous: r.get::<_, String>(2)? == "ambiguous", started_at: r.get(3)? }))?
            .collect::<std::result::Result<_, _>>()?;
        Ok(rows)
    }

    /// Written before `tasks.insert` is sent (decision 0017 section 7), so a crash leaves a row to recover from.
    /// The time is when this send began; sending again moves it forward.
    pub fn task_insert_begin(&mut self, connection: &str, list_id: &str, item: i64, fingerprint: &str, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        tx.execute(
            "INSERT INTO pending_changes (item, connection, list_id, op, fingerprint, state, started_at) VALUES (?1, ?2, ?3, 'insert', ?4, 'sending', ?5)
             ON CONFLICT (item) DO UPDATE SET fingerprint = excluded.fingerprint, state = 'sending', started_at = excluded.started_at",
            params![item, connection, list_id, fingerprint, now],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// More than one task could be the one that was sent. The user picks (#178); until then nothing is sent again.
    pub fn task_insert_ambiguous(&mut self, item: i64) -> Result<()> {
        self.conn.execute("UPDATE pending_changes SET state = 'ambiguous' WHERE item = ?1", [item])?;
        Ok(())
    }

    /// Google has the task: save its id as the link and clear the row, in one transaction.
    pub fn task_insert_done(&mut self, connection: &str, list_id: &str, item: i64, task: &str, agreed: &Agreed) -> Result<()> {
        let tx = self.write_tx()?;
        tx.execute(
            "INSERT OR REPLACE INTO task_links (item, connection, list_id, task_id, g_title, g_due, g_completed, g_updated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![item, connection, list_id, task, agreed.title, agreed.due, i64::from(agreed.completed), agreed.updated],
        )?;
        tx.execute("DELETE FROM pending_changes WHERE item = ?1", [item])?;
        tx.commit()?;
        Ok(())
    }

    /// The sync could not tell the insert apart and the item is gone: nothing is left to send.
    pub fn task_insert_drop(&mut self, item: i64) -> Result<()> {
        self.conn.execute("DELETE FROM pending_changes WHERE item = ?1", [item])?;
        Ok(())
    }

    /// The only JSON the web view gets about tasks, per connection: the list's name, whether it takes new
    /// to-dos, when it last synced and how many inserts wait for the user. Never an id of a list or a task.
    pub fn tasks_view_json(&self, connection: &str) -> Result<serde_json::Value> {
        let Some(link) = self.tasks_link(connection)? else { return Ok(serde_json::Value::Null) };
        let waiting = self.tasks_pending(connection)?.iter().filter(|p| p.ambiguous).count();
        Ok(serde_json::json!({ "list": link.list_title, "sends_new": link.sends_new, "last_run": link.last_run, "waiting": waiting }))
    }
}

impl Store {
    /// The title, due time and state of one item, for the insert recovery to decide whether anything is left to
    /// send. None for a purged or missing item.
    pub fn task_item_state(&self, item: i64) -> Result<Option<State>> {
        let s: Option<String> = self.conn.query_row("SELECT state FROM items WHERE id = ?1 AND purged_at IS NULL", [item], |r| r.get(0)).optional()?;
        s.map(|s| State::parse(&s)).transpose()
    }
}

impl Store {
    /// The current title and due time of an item, for sending an insert again.
    pub fn tasks_item_text(&self, item: i64) -> Result<Option<(String, Option<i64>)>> {
        Ok(self
            .conn
            .query_row("SELECT title, due_at FROM items WHERE id = ?1 AND purged_at IS NULL", [item], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }
}
