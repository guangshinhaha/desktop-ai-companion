//! The store side of notifications (#166, TD 2C): the officer's notification settings, and the ledger of
//! requests the OS holds. A `notifications` row means the OS holds that request. Item text is personal
//! data: no error here carries it.

use super::{Kind, Owner, Result, State, Store};
use crate::notify::{briefing, plan, Briefing, NotifySettings, PlanItem, Planned, QuietHours};
use crate::rules::Zone;
use rusqlite::{params, OptionalExtension};
use std::collections::BTreeSet;

/// What one pass over the ledger found, for the reconcile that follows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifyRun {
    pub planned: Vec<Planned>,
    /// Requests whose time has passed that had not been counted before.
    pub delivered: u32,
    /// Items that are done, dismissed or expired, or purged: their delivered banners should go.
    pub closed: BTreeSet<i64>,
}


/// Every item the planner reads, and the ids of those that are closed or purged.
fn plan_items(tx: &rusqlite::Transaction) -> Result<(Vec<PlanItem>, BTreeSet<i64>)> {
    let mut items = Vec::new();
    let mut closed = BTreeSet::new();
    let mut statement = tx.prepare(
        "SELECT id, kind, state, owner, subject, title, due_at, snooze_until, purged_at, rule FROM items",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let state = State::parse(&row.get::<_, String>(2)?)?;
        let id: i64 = row.get(0)?;
        if row.get::<_, Option<i64>>(8)?.is_some() || matches!(state, State::Done | State::Dismissed | State::Expired) {
            closed.insert(id);
            continue;
        }
        items.push(PlanItem {
            id,
            kind: Kind::parse(&row.get::<_, String>(1)?)?,
            state,
            owner: Owner::parse(&row.get::<_, String>(3)?)?,
            subject: row.get(4)?,
            title: row.get(5)?,
            due_at: row.get(6)?,
            snooze_until: row.get(7)?,
            quiet: false,
            scheduled: row.get::<_, String>(9)? == "assistant_schedule",
        });
    }
    Ok((items, closed))
}

impl Store {
    /// The `settings` table and the `delivered_at` column, both additive and safe to run twice.
    pub(super) fn migrate_notify(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        let has: bool = self.conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('notifications') WHERE name = 'delivered_at')",
            [],
            |r| r.get(0),
        )?;
        if !has {
            self.conn.execute_batch("ALTER TABLE notifications ADD COLUMN delivered_at INTEGER;")?;
        }
        Ok(())
    }

    /// The officer's notification settings. A value this build cannot read falls back to the default.
    pub fn notify_settings(&self) -> Result<NotifySettings> {
        let read = |key: &str| -> Result<Option<String>> {
            Ok(self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?)
        };
        let mut settings = NotifySettings::default();
        match read("hide_names")?.as_deref() {
            Some("1") => settings.hide_names = true,
            Some("0") => settings.hide_names = false,
            _ => {}
        }
        if let Some(text) = read("quiet_hours")? {
            if text == "off" {
                settings.quiet_hours = None;
            } else if let Some((a, b)) = text.split_once('-') {
                if let (Ok(start), Ok(end)) = (a.parse::<u32>(), b.parse::<u32>()) {
                    if start < 24 * 60 && end < 24 * 60 {
                        settings.quiet_hours = Some(QuietHours { start, end });
                    }
                }
            }
        }
        Ok(settings)
    }

    pub fn set_notify_settings(&mut self, settings: &NotifySettings) -> Result<()> {
        let quiet = match settings.quiet_hours {
            None => "off".to_string(),
            Some(q) => format!("{}-{}", q.start.min(24 * 60 - 1), q.end.min(24 * 60 - 1)),
        };
        let tx = self.write_tx()?;
        for (key, value) in [("hide_names", if settings.hide_names { "1" } else { "0" }), ("quiet_hours", quiet.as_str())] {
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )?;
        }
        tx.commit()?;
        Ok(())
    }


    /// The briefing for today, once per local day (#260). One write transaction reads the day it was last
    /// handed out, and writes today in the same step, so two windows opening together cannot both get it.
    /// A second call the same day, and any call before the day changes, gives `None`. Reads the list and the
    /// snooze history only: no model, no network, no clock of its own.
    pub fn briefing_take(&mut self, zone: &dyn Zone, now: i64) -> Result<Option<Briefing>> {
        let today = zone.date_of(now).key();
        let tx = self.write_tx()?;
        let last: Option<String> =
            tx.query_row("SELECT value FROM settings WHERE key = 'briefing_day'", [], |r| r.get(0)).optional()?;
        if last.as_deref() == Some(today.as_str()) {
            return Ok(None);
        }
        let (items, _) = plan_items(&tx)?;
        let mut snoozes = std::collections::BTreeMap::new();
        {
            let mut statement =
                tx.prepare("SELECT item, COUNT(*) FROM item_events WHERE event = 'snoozed' GROUP BY item")?;
            let rows = statement.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u32>(1)?)))?;
            for row in rows {
                let (item, n) = row?;
                snoozes.insert(item, n);
            }
        }
        let made = briefing(&items, &snoozes, zone, now);
        tx.execute(
            "INSERT INTO settings (key, value) VALUES ('briefing_day', ?1)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [&today],
        )?;
        tx.commit()?;
        Ok(Some(made))
    }

    /// One write transaction: counts the requests that have fired, plans what should be pending, cancels
    /// the future rows that are no longer wanted, and names the items whose banners should go.
    pub fn notify_plan(&mut self, zone: &dyn Zone, now: i64) -> Result<NotifyRun> {
        let settings = self.notify_settings()?;
        let tx = self.write_tx()?;
        let delivered = tx.execute(
            "UPDATE notifications SET delivered_at = ?1
             WHERE state = 'scheduled' AND delivered_at IS NULL AND fire_at <= ?1",
            [now],
        )? as u32;
        let (items, closed) = plan_items(&tx)?;
        let planned = plan(&items, &settings, zone, now);
        let wanted: BTreeSet<(i64, i64)> = planned.iter().filter_map(|p| p.item.map(|i| (i, p.fire_at))).collect();
        let stale: Vec<i64> = {
            let mut statement = tx.prepare(
                "SELECT id, item, fire_at FROM notifications
                 WHERE state = 'scheduled' AND delivered_at IS NULL AND fire_at > ?1",
            )?;
            let rows = statement.query_map([now], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?)))?;
            let mut ids = Vec::new();
            for row in rows {
                let (id, item, fire_at) = row?;
                if !wanted.contains(&(item, fire_at)) {
                    ids.push(id);
                }
            }
            ids
        };
        for id in stale {
            tx.execute("UPDATE notifications SET state = 'cancelled' WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        Ok(NotifyRun { planned, delivered, closed })
    }

    /// One write transaction: a `scheduled` row for each item notification the OS now holds, unless a
    /// matching row exists. An item that closed in the meantime is skipped; the next pass removes its
    /// request.
    pub fn notify_record(&mut self, held: &[Planned]) -> Result<()> {
        let tx = self.write_tx()?;
        for p in held {
            let Some(item) = p.item else { continue };
            let state: Option<String> = tx
                .query_row("SELECT state FROM items WHERE id = ?1 AND purged_at IS NULL", [item], |r| r.get(0))
                .optional()?;
            if !matches!(state.as_deref(), Some("open" | "snoozed")) {
                continue;
            }
            let exists: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM notifications WHERE item = ?1 AND fire_at = ?2 AND state = 'scheduled')",
                params![item, p.fire_at],
                |r| r.get(0),
            )?;
            if !exists {
                tx.execute(
                    "INSERT INTO notifications (item, fire_at, state) VALUES (?1, ?2, 'scheduled')",
                    params![item, p.fire_at],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}
