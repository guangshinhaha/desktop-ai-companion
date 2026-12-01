//! The one list (TD 2A): to-dos, reminders, follow-ups, ideas and updates are all items. Item text is
//! personal data, so it lives only in this encrypted file and no error or log line carries it.

use super::{Result, Store};

impl Store {
    /// The item tables. Additive and idempotent (`IF NOT EXISTS`), kept apart from `migrate` and
    /// `user_version`. The triggers hold three rules for any writer: the event history is append-only
    /// until its item is purged, and only an open or snoozed item has a scheduled notification.
    /// Foreign keys are off, so the notification triggers also refuse an item that does not exist.
    pub(super) fn migrate_items(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS items (
               id INTEGER PRIMARY KEY,
               kind TEXT NOT NULL CHECK (kind IN
                 ('todo', 'task_due', 'unfinished', 'needs_check', 'follow_up', 'idea', 'update')),
               title TEXT NOT NULL, why TEXT NOT NULL, rule TEXT NOT NULL,
               owner TEXT NOT NULL CHECK (owner IN ('me', 'assistant')),
               work TEXT, account TEXT, external TEXT, subject TEXT,
               dedupe_key TEXT NOT NULL UNIQUE,
               state TEXT NOT NULL CHECK (state IN
                 ('proposed', 'open', 'snoozed', 'done', 'dismissed', 'expired')),
               due_at INTEGER, snooze_until INTEGER,
               action TEXT NOT NULL CHECK (action IN
                 ('none', 'open_task', 'open_list_run', 'draft', 'open_link', 'build_dashboard',
                  'record_task', 'set_schedule')),
               action_ref TEXT,
               classification TEXT NOT NULL CHECK (classification IN
                 ('official-open', 'official-closed', 'restricted', 'confidential', 'secret',
                  'personal', 'synthetic', 'unknown')),
               created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
               -- Set by the retention purge: the row stays, without its text, to hold dedupe_key.
               purged_at INTEGER,
               CHECK ((action = 'none') = (action_ref IS NULL)),
               -- Only the assistant's items have a work status.
               CHECK ((owner = 'me' AND work IS NULL) OR (owner = 'assistant' AND work IS NOT NULL AND work IN
                 ('not_started', 'working', 'waiting_approval', 'ready', 'failed'))));
             CREATE TABLE IF NOT EXISTS item_events (
               id INTEGER PRIMARY KEY,
               item INTEGER NOT NULL REFERENCES items(id), at INTEGER NOT NULL, event TEXT NOT NULL,
               via TEXT NOT NULL CHECK (via IN ('shell', 'rule', 'assistant', 'channel', 'sync')),
               from_state TEXT, to_state TEXT NOT NULL, reason TEXT);
             CREATE INDEX IF NOT EXISTS item_events_by_item ON item_events (item, id);
             CREATE TABLE IF NOT EXISTS rule_state (
               rule TEXT NOT NULL, subject TEXT NOT NULL, schedule TEXT,
               dismiss_streak INTEGER NOT NULL DEFAULT 0,
               muted INTEGER NOT NULL DEFAULT 0 CHECK (muted IN (0, 1)),
               PRIMARY KEY (rule, subject));
             CREATE TABLE IF NOT EXISTS notifications (
               id INTEGER PRIMARY KEY,
               item INTEGER NOT NULL REFERENCES items(id), fire_at INTEGER NOT NULL,
               state TEXT NOT NULL CHECK (state IN ('scheduled', 'cancelled')));
             CREATE INDEX IF NOT EXISTS notifications_by_item ON notifications (item);
             CREATE TRIGGER IF NOT EXISTS item_events_no_update BEFORE UPDATE ON item_events
               BEGIN SELECT RAISE(ABORT, 'item events are append-only'); END;
             CREATE TRIGGER IF NOT EXISTS item_events_no_delete BEFORE DELETE ON item_events
               WHEN (SELECT purged_at FROM items WHERE id = OLD.item) IS NULL
               BEGIN SELECT RAISE(ABORT, 'item events are append-only'); END;
             -- A snoozed item may hold its wake-up notification: the OS holds and fires it (TD 2C).
             CREATE TRIGGER IF NOT EXISTS notifications_insert_guard BEFORE INSERT ON notifications
               WHEN NEW.state = 'scheduled' AND COALESCE(
                 (SELECT state FROM items WHERE id = NEW.item AND purged_at IS NULL), 'missing')
                 NOT IN ('open', 'snoozed')
               BEGIN SELECT RAISE(ABORT, 'only an open or snoozed item has a notification'); END;
             CREATE TRIGGER IF NOT EXISTS notifications_update_guard BEFORE UPDATE OF state, item ON notifications
               WHEN NEW.state = 'scheduled' AND COALESCE(
                 (SELECT state FROM items WHERE id = NEW.item AND purged_at IS NULL), 'missing')
                 NOT IN ('open', 'snoozed')
               BEGIN SELECT RAISE(ABORT, 'only an open or snoozed item has a notification'); END;",
        )?;
        Ok(())
    }
}
