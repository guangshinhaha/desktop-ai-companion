//! The store side of the `task_due` rule (#164, TD 2B): read the snapshot, call the pure rule, write the
//! result in one transaction. A crash midway leaves the old list, and running it again gives the same list.
//! Item text is personal data: no error here carries it.

use super::items::{apply_in, upsert_in};
use super::{Action, ItemDraft, ItemEvent, Kind, Origin, Owner, Result, State, Store, StoreError, Via};
use crate::rules::{task_due, Date, Every, Existing, Schedule, Series, Snapshot, Zone};
use rusqlite::{params, OptionalExtension, Transaction};

const RULE: &str = "task_due";

/// A series the officer has muted, for the list's Undo and the settings view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MutedRule {
    pub rule: String,
    pub subject: String,
    pub title: String,
    pub every: Every,
}

fn refused(why: &str) -> StoreError {
    StoreError::Db(why.into())
}

fn snapshot(tx: &Transaction<'_>) -> Result<Snapshot> {
    let mut series = Vec::new();
    let mut statement = tx.prepare(
        "SELECT subject, schedule, muted FROM rule_state WHERE rule = ?1 AND schedule IS NOT NULL ORDER BY subject",
    )?;
    let mut rows = statement.query([RULE])?;
    while let Some(row) = rows.next()? {
        let text: String = row.get(1)?;
        // A schedule this build cannot read is skipped, so one bad row cannot stop the others.
        if let Some(schedule) = Schedule::from_json(&text) {
            series.push(Series { subject: row.get(0)?, schedule, muted: row.get::<_, i64>(2)? != 0 });
        }
    }
    drop(rows);
    drop(statement);
    let mut items = Vec::new();
    let mut statement = tx.prepare(
        "SELECT id, subject, state, due_at FROM items WHERE rule = ?1 AND purged_at IS NULL AND subject IS NOT NULL
         ORDER BY dedupe_key",
    )?;
    let mut rows = statement.query([RULE])?;
    while let Some(row) = rows.next()? {
        items.push(Existing {
            id: row.get(0)?,
            subject: row.get(1)?,
            state: State::parse(&row.get::<_, String>(2)?)?,
            due_at: row.get(3)?,
        });
    }
    Ok(Snapshot { series, items })
}

/// The whole pass, inside the caller's transaction.
pub(super) fn pass_in(tx: &Transaction<'_>, zone: &dyn Zone, now: i64) -> Result<()> {
    let snap = snapshot(tx)?;
    let desired = task_due(&snap, zone, now);
    for want in &desired.upserts {
        let draft = ItemDraft {
            kind: Kind::TaskDue,
            title: &want.title,
            why: want.why,
            rule: RULE,
            owner: Owner::Me,
            account: None,
            external: None,
            subject: Some(&want.subject),
            dedupe_key: &want.key,
            due_at: Some(want.due_at),
            action: Action::None,
            classification: &want.classification,
            origin: Origin::UserScheduled,
        };
        upsert_in(tx, &draft, Via::Rule, now)?;
    }
    for id in &desired.expire {
        apply_in(tx, *id, ItemEvent::Expire, Via::Rule, Some("A newer one replaced this"), now)?;
    }
    Ok(())
}

/// The body of [`Store::set_schedule`], inside a transaction the caller holds.
pub(super) fn set_schedule_in(tx: &Transaction<'_>, item: i64, every: Every, zone: &dyn Zone, now: i64) -> Result<()> {
    let found: Option<(String, String, String, String, Option<i64>)> = tx
        .query_row(
            "SELECT kind, owner, state, title, due_at FROM items WHERE id = ?1 AND purged_at IS NULL",
            [item],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    let (kind, owner, state, title, due_at) = found.ok_or_else(|| refused("no such item"))?;
    if kind != Kind::Todo.as_str() || owner != Owner::Me.as_str() || !matches!(state.as_str(), "open" | "snoozed") {
        return Err(refused("only an open to-do of yours can repeat"));
    }
    let classification: String =
        tx.query_row("SELECT classification FROM items WHERE id = ?1", [item], |r| r.get(0))?;
    let subject = format!("todo:{item}");
    let exists: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM rule_state WHERE rule = ?1 AND subject = ?2)",
        params![RULE, subject],
        |r| r.get(0),
    )?;
    if exists {
        return Err(refused("this to-do already repeats"));
    }
    let (anchor, minute) = match due_at {
        Some(t) => {
            let day = zone.date_of(t);
            (day, ((t - zone.at(day, 0)) / 60).clamp(0, 24 * 60 - 1) as u32)
        }
        None => {
            let today = zone.date_of(now);
            let day = if zone.at(today, 540) >= now { today } else { Date::from_days(today.days() + 1) };
            (day, 540)
        }
    };
    let schedule = Schedule { every, anchor, minute, title, classification };
    tx.execute(
        "INSERT INTO rule_state (rule, subject, schedule, dismiss_streak, muted) VALUES (?1, ?2, ?3, 0, 0)",
        params![RULE, subject, schedule.to_json()],
    )?;
    apply_in(tx, item, ItemEvent::Expire, Via::Shell, Some(every.now_repeats()), now)?;
    pass_in(tx, zone, now)?;
Ok(())
}

impl Store {
    /// Writes the items the series should have now and expires the ones an earlier period left open, in one
    /// transaction.
    pub fn task_due_pass(&mut self, zone: &dyn Zone, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        pass_in(&tx, zone, now)?;
        tx.commit()?;
        Ok(())
    }

    /// Turns an open or snoozed to-do of the officer's into a repeating series. The to-do expires into its
    /// first period item in the same transaction, so it never disappears without one.
    pub fn set_schedule(&mut self, item: i64, every: Every, zone: &dyn Zone, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        set_schedule_in(&tx, item, every, zone, now)?;
        tx.commit()?;
        Ok(())
    }

    /// The series the officer has muted, oldest subject first.
    pub fn muted_rules(&self) -> Result<Vec<MutedRule>> {
        let mut statement = self.conn.prepare(
            "SELECT rule, subject, schedule FROM rule_state WHERE rule = ?1 AND muted = 1 AND schedule IS NOT NULL
             ORDER BY subject",
        )?;
        let mut rows = statement.query([RULE])?;
        let mut muted = Vec::new();
        while let Some(row) = rows.next()? {
            let text: String = row.get(2)?;
            if let Some(s) = Schedule::from_json(&text) {
                muted.push(MutedRule { rule: row.get(0)?, subject: row.get(1)?, title: s.title, every: s.every });
            }
        }
        Ok(muted)
    }

    /// Unmutes a series. Its streak goes to 0, and if the current period's item was dismissed, that
    /// dismissal is undone so the item is open again. Without that, unmuting in the period that was muted
    /// would show nothing until the next occurrence.
    pub fn unmute(&mut self, rule: &str, subject: &str, zone: &dyn Zone, now: i64) -> Result<()> {
        if rule != RULE {
            return Err(refused("that rule cannot be muted"));
        }
        let tx = self.write_tx()?;
        let text: Option<String> = tx
            .query_row(
                "SELECT schedule FROM rule_state WHERE rule = ?1 AND subject = ?2 AND muted = 1",
                params![rule, subject],
                |r| r.get(0),
            )
            .optional()?
            .flatten();
        let schedule = text.as_deref().and_then(Schedule::from_json).ok_or_else(|| refused("that series is not muted"))?;
        let current = crate::rules::current_occurrence(&schedule, zone.date_of(now));
        let key = format!("due:{subject}:{}", current.key());
        let dismissed: Option<i64> = tx
            .query_row(
                "SELECT id FROM items WHERE dedupe_key = ?1 AND state = 'dismissed' AND purged_at IS NULL",
                [&key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(id) = dismissed {
            apply_in(&tx, id, ItemEvent::Undo, Via::Shell, None, now)?;
        }
        tx.execute(
            "UPDATE rule_state SET muted = 0, dismiss_streak = 0 WHERE rule = ?1 AND subject = ?2",
            params![rule, subject],
        )?;
        pass_in(&tx, zone, now)?;
        tx.commit()?;
        Ok(())
    }
}
