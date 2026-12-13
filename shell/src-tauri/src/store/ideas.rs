//! The store side of the idea rules (#182, TD 2D): read the snapshot, call the pure rule, write the
//! result in one transaction. A crash midway leaves the old list, and running it again gives the same
//! list. Item text is personal data: no error here carries it.

use super::items::{apply_in, upsert_in};
use super::rules::set_schedule_in;
use super::{same_title, Action, ItemDraft, ItemEvent, Kind, Origin, Owner, Result, State, Store, StoreError, Via};
use crate::ideas::{idea_repeat, Existing, Snapshot, Typed, RULE};
use crate::rules::{Every, Schedule, Zone};
use rusqlite::{params, OptionalExtension, Transaction};

fn refused(why: &str) -> StoreError {
    StoreError::Db(why.into())
}

fn snapshot(tx: &Transaction<'_>) -> Result<Snapshot> {
    let mut snap = Snapshot::default();
    let mut statement = tx.prepare(
        "SELECT id, title, state, created_at, classification FROM items
         WHERE kind = 'todo' AND rule = 'typed' AND purged_at IS NULL ORDER BY id",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        snap.typed.push(Typed {
            id: row.get(0)?,
            title: row.get(1)?,
            state: State::parse(&row.get::<_, String>(2)?)?,
            created_at: row.get(3)?,
            classification: row.get(4)?,
        });
    }
    drop(rows);
    drop(statement);
    let mut statement = tx.prepare("SELECT schedule FROM rule_state WHERE rule = 'task_due' AND schedule IS NOT NULL")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(s) = Schedule::from_json(&row.get::<_, String>(0)?) {
            snap.scheduled.push(same_title(&s.title));
        }
    }
    drop(rows);
    drop(statement);
    let mut statement = tx.prepare("SELECT id, dedupe_key, state, purged_at IS NOT NULL FROM items WHERE rule = ?1 AND kind = 'idea' ORDER BY id")?;
    let mut rows = statement.query([RULE])?;
    while let Some(row) = rows.next()? {
        snap.ideas.push(Existing { id: row.get(0)?, key: row.get(1)?, state: State::parse(&row.get::<_, String>(2)?)?, purged: row.get(3)? });
    }
    Ok(snap)
}

impl Store {
    /// Writes the ideas the rules want now and expires the open ones that no longer apply, in one
    /// transaction. Ideas start `proposed`, so none of them notifies.
    pub fn idea_pass(&mut self, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        let desired = idea_repeat(&snapshot(&tx)?, now);
        for id in &desired.reopen {
            tx.execute("UPDATE items SET state = 'proposed', updated_at = ?2 WHERE id = ?1 AND state = 'expired' AND purged_at IS NULL", params![id, now])?;
            tx.execute(
                "INSERT INTO item_events (item, at, event, via, from_state, to_state, reason)
                 VALUES (?1, ?2, 'offered again', 'rule', 'expired', 'proposed', 'Typed again after the to-do was done')",
                params![id, now],
            )?;
        }
        for want in &desired.upserts {
            let target = want.target.to_string();
            let draft = ItemDraft {
                kind: Kind::Idea,
                title: &want.title,
                why: &want.why,
                rule: RULE,
                owner: Owner::Me,
                account: None,
                external: None,
                subject: None,
                dedupe_key: &want.key,
                due_at: None,
                // The one action this rule offers, picked here and never read from text.
                action: Action::SetSchedule(target),
                classification: &want.classification,
                origin: Origin::Proposed,
            };
            upsert_in(&tx, &draft, Via::Rule, now)?;
        }
        for id in &desired.expire {
            apply_in(&tx, *id, ItemEvent::Expire, Via::Rule, Some("This to-do no longer needs a schedule"), now)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The officer confirmed a "make it repeat" idea: the to-do it points at becomes a series and the idea
    /// closes, in one transaction, so nothing is half done. Nothing gets a schedule until this runs.
    pub fn accept_repeat_idea(&mut self, idea: i64, every: Every, zone: &dyn Zone, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        let found: Option<(String, String, Option<String>)> = tx
            .query_row(
                "SELECT kind, state, action_ref FROM items WHERE id = ?1 AND rule = ?2 AND action = 'set_schedule'
                   AND purged_at IS NULL",
                params![idea, RULE],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (kind, state, target) = found.ok_or_else(|| refused("no such idea"))?;
        let target: i64 = target.and_then(|t| t.parse().ok()).ok_or_else(|| refused("this idea points at nothing"))?;
        if kind != Kind::Idea.as_str() || !matches!(state.as_str(), "proposed" | "open") {
            return Err(refused("this idea is closed"));
        }
        set_schedule_in(&tx, target, every, zone, now)?;
        if state == "proposed" {
            apply_in(&tx, idea, ItemEvent::Accept, Via::Shell, None, now)?;
        }
        apply_in(&tx, idea, ItemEvent::Done, Via::Shell, Some(every.now_repeats()), now)?;
        tx.commit()?;
        Ok(())
    }
}
