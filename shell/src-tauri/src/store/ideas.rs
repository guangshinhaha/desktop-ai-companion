//! The store side of the idea rules (#182, TD 2D): read the snapshot, call the pure rule, write the
//! result in one transaction. A crash midway leaves the old list, and running it again gives the same
//! list. Item text is personal data: no error here carries it.

use super::items::{apply_in, upsert_in};
use super::rules::set_schedule_in;
use super::{same_title, Action, ItemDraft, ItemEvent, Kind, Origin, Owner, Result, State, Store, StoreError, Via};
use crate::idea_model::{self, Candidate, MAX_TITLE_SENT, MAX_TODOS, RULE as MODEL_RULE};
use crate::ideas::{idea_repeat, Existing, Snapshot, Typed, Wanted, MAX_OPEN, RULE};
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
    drop(rows);
    drop(statement);
    snap.model_open = live_ideas(tx, MODEL_RULE)?;
    Ok(snap)
}

/// How many ideas of one rule are proposed, open or snoozed.
fn live_ideas(tx: &Transaction<'_>, rule: &str) -> Result<usize> {
    let n: i64 = tx.query_row(
        "SELECT COUNT(*) FROM items WHERE kind = 'idea' AND rule = ?1 AND purged_at IS NULL AND state IN ('proposed', 'open', 'snoozed')",
        [rule],
        |r| r.get(0),
    )?;
    Ok(n as usize)
}

/// Whether a to-do may still be made to repeat: an open or snoozed to-do of the officer's that is in no series.
fn schedulable(tx: &Transaction<'_>, id: i64) -> Result<bool> {
    let title: Option<String> = tx
        .query_row(
            "SELECT title FROM items WHERE id = ?1 AND kind = 'todo' AND owner = 'me' AND state IN ('open', 'snoozed') AND purged_at IS NULL",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(title) = title else { return Ok(false) };
    let mut statement = tx.prepare("SELECT schedule FROM rule_state WHERE rule = 'task_due' AND schedule IS NOT NULL")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        if Schedule::from_json(&row.get::<_, String>(0)?).is_some_and(|s| same_title(&s.title) == same_title(&title)) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Moves the open model-written ideas whose to-do can no longer be made to repeat to `expired`.
fn expire_stale_model_ideas(tx: &Transaction<'_>, now: i64) -> Result<()> {
    let mut statement = tx.prepare(
        "SELECT id, action_ref FROM items WHERE kind = 'idea' AND rule = ?1 AND purged_at IS NULL
           AND state IN ('proposed', 'open', 'snoozed') ORDER BY id",
    )?;
    let rows: Vec<(i64, Option<String>)> = statement.query_map([MODEL_RULE], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<std::result::Result<_, _>>()?;
    drop(statement);
    for (id, target) in rows {
        let live = match target.and_then(|t| t.parse::<i64>().ok()) {
            Some(t) => schedulable(tx, t)?,
            None => false,
        };
        if !live {
            apply_in(tx, id, ItemEvent::Expire, Via::Rule, Some("This to-do no longer needs a schedule"), now)?;
        }
    }
    Ok(())
}

impl Store {
    /// Writes the ideas the rules want now and expires the open ones that no longer apply, in one
    /// transaction. Ideas start `proposed`, so none of them notifies.
    pub fn idea_pass(&mut self, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        // Model-written cards first: the ones that have gone stale give their slots back before the rule counts them.
        expire_stale_model_ideas(&tx, now)?;
        let desired = idea_repeat(&snapshot(&tx)?, now);
        for id in &desired.reopen {
            tx.execute("UPDATE items SET state = 'proposed', updated_at = ?2 WHERE id = ?1 AND state = 'expired' AND purged_at IS NULL", params![id, now])?;
            tx.execute(
                "INSERT INTO item_events (item, at, event, via, from_state, to_state, reason)
                 VALUES (?1, ?2, 'offered again', 'rule', 'expired', 'proposed', 'It applies again')",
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
            let why = if desired.displaced.contains(id) { "Only three ideas are open at once" } else { "This to-do no longer needs a schedule" };
            apply_in(&tx, *id, ItemEvent::Expire, Via::Rule, Some(why), now)?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The to-dos that may be shown to the model, newest first: open or snoozed, the officer's own, in no
    /// series, with no card of any kind already pointing at them (a dismissed one stays dismissed), at a
    /// classification the prototype route takes, and short enough to send whole. A to-do that is not
    /// returned is never sent.
    pub fn model_idea_candidates(&self) -> Result<Vec<Candidate>> {
        let tx = self.read_tx()?;
        let mut statement = tx.prepare(
            "SELECT id, title, classification FROM items
             WHERE kind = 'todo' AND owner = 'me' AND state IN ('open', 'snoozed') AND purged_at IS NULL
               AND classification IN ('personal', 'synthetic')
               AND NOT EXISTS (SELECT 1 FROM items i WHERE i.kind = 'idea' AND i.action = 'set_schedule' AND i.action_ref = CAST(items.id AS TEXT))
             ORDER BY id DESC",
        )?;
        let mut rows = statement.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let title: String = row.get(1)?;
            if title.trim().is_empty() || title.chars().count() > MAX_TITLE_SENT || !schedulable(&tx, id)? {
                continue;
            }
            out.push(Candidate { id, title, classification: row.get(2)? });
            if out.len() == MAX_TODOS {
                break;
            }
        }
        Ok(out)
    }

    /// Writes the checked ideas as `proposed` cards, in one transaction, and returns how many were made.
    /// Each is checked again against the list as it is now (the to-do may have been done meanwhile), and the
    /// cap of three open ideas, whoever made them, is held here. The cards are written as the assistant, so
    /// the store itself refuses any that would start open. A card for the same to-do and action is never
    /// made twice, and one that was dismissed or closed is left as it is. No card notifies.
    pub fn apply_model_ideas(&mut self, ideas: &[Wanted], now: i64) -> Result<usize> {
        let tx = self.write_tx()?;
        expire_stale_model_ideas(&tx, now)?;
        let live: i64 = tx.query_row(
            "SELECT COUNT(*) FROM items WHERE kind = 'idea' AND purged_at IS NULL AND state IN ('proposed', 'open', 'snoozed')",
            [],
            |r| r.get(0),
        )?;
        let mut room = MAX_OPEN.saturating_sub(live as usize);
        let mut made = 0;
        for want in ideas {
            if room == 0 {
                break;
            }
            let known: bool = tx.query_row("SELECT EXISTS (SELECT 1 FROM items WHERE dedupe_key = ?1)", [&want.key], |r| r.get(0))?;
            if known || !schedulable(&tx, want.target)? {
                continue;
            }
            let draft = ItemDraft {
                kind: Kind::Idea,
                title: &want.title,
                why: &want.why,
                rule: MODEL_RULE,
                owner: Owner::Me,
                account: None,
                external: None,
                subject: None,
                dedupe_key: &want.key,
                due_at: None,
                // Chosen here from the allowed words, never read from the reply.
                action: Action::SetSchedule(want.target.to_string()),
                classification: &want.classification,
                origin: Origin::Proposed,
            };
            upsert_in(&tx, &draft, Via::Assistant, now)?;
            room -= 1;
            made += 1;
        }
        tx.commit()?;
        Ok(made)
    }

    /// The officer confirmed a "make it repeat" idea: the to-do it points at becomes a series and the idea
    /// closes, in one transaction, so nothing is half done. Nothing gets a schedule until this runs.
    pub fn accept_repeat_idea(&mut self, idea: i64, every: Every, zone: &dyn Zone, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        let found: Option<(String, String, Option<String>)> = tx
            .query_row(
                "SELECT kind, state, action_ref FROM items WHERE id = ?1 AND rule IN (?2, ?3) AND action = 'set_schedule'
                   AND purged_at IS NULL",
                params![idea, RULE, MODEL_RULE],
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
