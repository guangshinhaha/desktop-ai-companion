//! The store side of scheduled assistant runs (#261, decision 0023). Prototype build only. A schedule is a row
//! the officer confirmed; each occurrence is an assistant task item, made ahead so its reminder is held by the
//! operating system (decision 0010), and claimed by one insert into `schedule_runs`, unique on the schedule and
//! the occurrence, so whichever pass gets there first runs it and no other does. Nothing here starts a timer.
//! Item text is personal data: no error or audit record here carries it.

use super::items::{apply_in, upsert_in};
use super::{append_in, Action, AuditEntry, Claim, ItemDraft, ItemEvent, Kind, Origin, Owner, Result, Store, StoreError, Via};
use crate::rules::{Date, Every, Zone};
use crate::schedules::{describe, first_anchor, latest_due, next_after, Occurrence, Recurrence, GRACE_SECS};
use rusqlite::{params, OptionalExtension, Transaction};

pub const RULE: &str = "assistant_schedule";
/// The audit officer name the schedule events carry: nobody signs in to the prototype.
const WHO: &str = "prototype";
/// Who set a schedule: the officer, by confirming the card in chat. The only value there is.
const SET_BY: &str = "officer";
pub const MAX_TITLE: usize = 200;

fn refused(why: &str) -> StoreError {
    StoreError::Db(why.into())
}

struct Row {
    id: i64,
    title: String,
    classification: String,
    every: Every,
    anchor: Date,
    minute: u32,
    paused: bool,
    from_at: i64,
    set_at: i64,
    set_by: String,
}

impl Row {
    fn recurrence(&self) -> Recurrence {
        Recurrence { every: self.every, anchor: self.anchor, minute: self.minute, from_at: self.from_at }
    }

    fn subject(&self) -> String {
        format!("schedule:{}", self.id)
    }
}

fn read(r: &rusqlite::Row<'_>) -> rusqlite::Result<Option<Row>> {
    let (every, anchor): (String, String) = (r.get(3)?, r.get(4)?);
    let minute: i64 = r.get(5)?;
    // A row this build cannot read is skipped, so one bad row cannot stop the others.
    let (Some(every), Some(anchor), true) = (Every::parse(&every), Date::parse(&anchor), (0..1440).contains(&minute)) else {
        return Ok(None);
    };
    Ok(Some(Row {
        id: r.get(0)?,
        title: r.get(1)?,
        classification: r.get(2)?,
        every,
        anchor,
        minute: minute as u32,
        paused: r.get::<_, i64>(6)? != 0,
        from_at: r.get(7)?,
        set_at: r.get(8)?,
        set_by: r.get(9)?,
    }))
}

const COLUMNS: &str = "id, title, classification, every, anchor, minute, paused, from_at, set_at, set_by";

fn all(tx: &Transaction<'_>) -> Result<Vec<Row>> {
    let mut statement = tx.prepare(&format!("SELECT {COLUMNS} FROM assistant_schedules ORDER BY id"))?;
    let rows = statement.query_map([], read)?;
    let mut out = Vec::new();
    for row in rows {
        out.extend(row?);
    }
    Ok(out)
}

fn one(tx: &Transaction<'_>, id: i64) -> Result<Row> {
    let found = tx
        .query_row(&format!("SELECT {COLUMNS} FROM assistant_schedules WHERE id = ?1"), [id], read)
        .optional()?
        .flatten();
    found.ok_or_else(|| refused("no such schedule"))
}

fn audit(tx: &Transaction<'_>, now: i64, event: &str, item: Option<i64>, shown: serde_json::Value) -> Result<()> {
    let shown = shown.to_string();
    append_in(tx, &AuditEntry { at: now, officer: WHO, event, task: None, run: None, item, step: None, shown: Some(&shown) })?;
    Ok(())
}

/// The item for one occurrence: an assistant task, open and not started, due at the occurrence. Made again with
/// the same key it is the same item, so a pass never doubles it.
fn ensure_item(tx: &Transaction<'_>, r: &Row, occ: &Occurrence, late: bool, now: i64) -> Result<i64> {
    let key = format!("sched:{}:{}", r.id, occ.at);
    let mut why = format!("{}, set by you", describe(r.every, r.anchor, r.minute));
    if late {
        why.push_str(". Ran late: the app was closed or this Mac was asleep at the time");
    }
    let subject = r.subject();
    let draft = ItemDraft {
        kind: Kind::Todo,
        title: &r.title,
        why: &why,
        rule: RULE,
        owner: Owner::Assistant,
        account: None,
        external: None,
        subject: Some(&subject),
        dedupe_key: &key,
        due_at: Some(occ.at),
        action: Action::None,
        classification: &r.classification,
        origin: Origin::UserScheduled,
    };
    upsert_in(tx, &draft, Via::Rule, now)
}

/// Expires the schedule's items that are open and have not started and never ran, due before `before`.
fn expire_pending(tx: &Transaction<'_>, subject: &str, before: i64, why: &str, now: i64) -> Result<()> {
    let ids: Vec<i64> = {
        let mut statement = tx.prepare(
            "SELECT id FROM items WHERE rule = ?1 AND subject = ?2 AND state = 'open' AND work = 'not_started'
               AND purged_at IS NULL AND due_at < ?3 AND id NOT IN (SELECT item FROM schedule_runs)",
        )?;
        let rows = statement.query_map(params![RULE, subject, before], |r| r.get(0))?;
        rows.collect::<std::result::Result<_, _>>()?
    };
    for id in ids {
        apply_in(tx, id, ItemEvent::Expire, Via::Rule, Some(why), now)?;
    }
    Ok(())
}

/// The whole pass, inside the caller's transaction. With `may_claim` false it only keeps each next
/// occurrence's item (and so its reminder) in place and claims nothing.
fn pass_in(tx: &Transaction<'_>, zone: &dyn Zone, now: i64, may_claim: bool) -> Result<Vec<Claim>> {
    close_interrupted_in(tx, now)?;
    let mut claims = Vec::new();
    for r in all(tx)? {
        let subject = r.subject();
        if r.paused {
            expire_pending(tx, &subject, i64::MAX, "Paused", now)?;
            continue;
        }
        let rec = r.recurrence();
        if let Some(occ) = latest_due(&rec, zone, now) {
            expire_pending(tx, &subject, occ.at, "A newer run replaced this", now)?;
            if may_claim {
                claim_in(tx, &r, &occ, now, &mut claims)?;
            }
        }
        if let Some(next) = next_after(&rec, zone, now) {
            ensure_item(tx, &r, &next, false, now)?;
        }
    }
    Ok(claims)
}

/// How long a claim may sit with its task still not started before it counts as cut short. Claim and start are
/// one pass apart (milliseconds), so a claim this old is a crash between the two.
const CLAIM_STALE_SECS: i64 = 60;

/// A run whose task ended `failed` with no outcome written (the app quit mid-run and the launch sweep failed the
/// task, or the end could not be written), or whose claim was never followed by a start (a crash between the two),
/// gets its outcome now, so every run that started has an end in the trail.
fn close_interrupted_in(tx: &Transaction<'_>, now: i64) -> Result<()> {
    let open: Vec<(i64, i64, i64, bool, String, &'static str)> = {
        let mut statement = tx.prepare(
            "SELECT r.schedule, r.occurrence, r.item, r.late, r.set_by, i.work FROM schedule_runs r JOIN items i ON i.id = r.item
             WHERE r.outcome IS NULL AND (i.work = 'failed' OR (i.work = 'not_started' AND r.claimed_at <= ?1 - ?2))",
        )?;
        let rows = statement.query_map(params![now, CLAIM_STALE_SECS], |x| {
            let work: String = x.get(5)?;
            let outcome = if work == "failed" { "failed" } else { "not_started" };
            Ok((x.get(0)?, x.get(1)?, x.get(2)?, x.get::<_, i64>(3)? != 0, x.get(4)?, outcome))
        })?;
        rows.collect::<std::result::Result<_, _>>()?
    };
    for (schedule, occurrence, item, late, set_by, outcome) in open {
        tx.execute("UPDATE schedule_runs SET outcome = ?3 WHERE schedule = ?1 AND occurrence = ?2", params![schedule, occurrence, outcome])?;
        let shown = serde_json::json!({ "schedule": schedule, "occurrence": occurrence, "set_by": set_by, "late": late, "outcome": outcome });
        audit(tx, now, "schedule_run_ended", Some(item), shown)?;
    }
    Ok(())
}

/// One insert is the claim. If the row is there already, another pass or another copy of the app took it.
fn claim_in(tx: &Transaction<'_>, r: &Row, occ: &Occurrence, now: i64, claims: &mut Vec<Claim>) -> Result<()> {
    // A claimed occurrence is settled: its item is never touched again, so a later pass cannot relabel an
    // on-time run as late. The item is written (with the late note) only when this pass makes the claim.
    let claimed: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM schedule_runs WHERE schedule = ?1 AND occurrence = ?2)",
        params![r.id, occ.at],
        |x| x.get(0),
    )?;
    if claimed {
        return Ok(());
    }
    let late = now - occ.at > GRACE_SECS;
    let item = ensure_item(tx, r, occ, late, now)?;
    let took = tx.execute(
        "INSERT OR IGNORE INTO schedule_runs (schedule, occurrence, item, claimed_at, late, set_by) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![r.id, occ.at, item, now, late, r.set_by],
    )?;
    if took == 0 {
        return Ok(());
    }
    let (state, work): (String, Option<String>) =
        tx.query_row("SELECT state, work FROM items WHERE id = ?1", [item], |x| Ok((x.get(0)?, x.get(1)?)))?;
    let shown = serde_json::json!({ "schedule": r.id, "occurrence": occ.at, "set_by": r.set_by, "set_at": r.set_at, "late": late });
    if state == "open" && work.as_deref() == Some("not_started") {
        audit(tx, now, "schedule_run_started", Some(item), shown)?;
        claims.push(Claim { schedule: r.id, occurrence: occ.at, item, late });
    } else {
        // The officer closed this occurrence, or started it by hand: it is not run a second time.
        tx.execute("UPDATE schedule_runs SET outcome = 'skipped' WHERE schedule = ?1 AND occurrence = ?2", params![r.id, occ.at])?;
        let mut shown = shown;
        shown["outcome"] = "skipped".into();
        audit(tx, now, "schedule_run_ended", Some(item), shown)?;
    }
    Ok(())
}

/// What Settings shows for one schedule.
fn view(tx: &Transaction<'_>, r: &Row, zone: &dyn Zone, now: i64) -> Result<serde_json::Value> {
    let next = (!r.paused).then(|| next_after(&r.recurrence(), zone, now)).flatten();
    let last: Option<(i64, bool, Option<String>)> = tx
        .query_row(
            "SELECT r.occurrence, r.late, COALESCE(r.outcome, CASE i.work WHEN 'failed' THEN 'failed' WHEN 'waiting_approval' THEN 'waiting' END)
             FROM schedule_runs r LEFT JOIN items i ON i.id = r.item WHERE r.schedule = ?1 ORDER BY r.occurrence DESC LIMIT 1",
            [r.id],
            |x| Ok((x.get(0)?, x.get::<_, i64>(1)? != 0, x.get(2)?)),
        )
        .optional()?;
    Ok(serde_json::json!({
        "id": r.id,
        "title": r.title,
        "classification": r.classification,
        "when": describe(r.every, r.anchor, r.minute),
        "paused": r.paused,
        "set_by": r.set_by,
        "set_at": r.set_at,
        "next_at": next.map(|n| n.at),
        "last": last.map(|(at, late, outcome)| serde_json::json!({ "at": at, "late": late, "outcome": outcome })),
    }))
}

impl Store {
    pub(super) fn migrate_schedules(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS assistant_schedules (
               id INTEGER PRIMARY KEY AUTOINCREMENT,
               title TEXT NOT NULL, classification TEXT NOT NULL,
               every TEXT NOT NULL, anchor TEXT NOT NULL, minute INTEGER NOT NULL,
               paused INTEGER NOT NULL DEFAULT 0, from_at INTEGER NOT NULL,
               set_by TEXT NOT NULL, set_at INTEGER NOT NULL);
             CREATE TABLE IF NOT EXISTS schedule_runs (
               schedule INTEGER NOT NULL, occurrence INTEGER NOT NULL, item INTEGER NOT NULL,
               claimed_at INTEGER NOT NULL, late INTEGER NOT NULL, set_by TEXT NOT NULL, outcome TEXT,
               PRIMARY KEY (schedule, occurrence));",
        )?;
        Ok(())
    }

    /// The officer confirmed a schedule: "every <weekday> at <time>, <title>". `weekday` is Monday = 0. It is a
    /// standing instruction, so its runs count as the officer starting them (decision 0023). The title is the
    /// officer's own words, kept here and shown in Settings, and never in the audit record.
    pub fn assistant_schedule_add(&mut self, title: &str, classification: &str, weekday: u32, minute: u32, zone: &dyn Zone, now: i64) -> Result<i64> {
        let title = title.trim();
        if title.is_empty() || title.chars().count() > MAX_TITLE {
            return Err(refused("a schedule needs a title of up to 200 characters"));
        }
        if classification == "unknown" || !crate::chat::LEVELS.contains(&classification) {
            return Err(refused("choose a classification for this schedule"));
        }
        if weekday > 6 || minute >= 24 * 60 {
            return Err(refused("not a day and time"));
        }
        let anchor = first_anchor(weekday, minute, zone, now).ok_or_else(|| refused("no such day"))?;
        let tx = self.write_tx()?;
        tx.execute(
            "INSERT INTO assistant_schedules (title, classification, every, anchor, minute, paused, from_at, set_by, set_at)
             VALUES (?1, ?2, 'weekly', ?3, ?4, 0, ?5, ?6, ?5)",
            params![title, classification, anchor.key(), minute, now, SET_BY],
        )?;
        let id = tx.last_insert_rowid();
        audit(&tx, now, "schedule_set", None, serde_json::json!({ "schedule": id, "set_by": SET_BY, "every": "weekly", "weekday": weekday, "minute": minute }))?;
        pass_in(&tx, zone, now, false)?;
        tx.commit()?;
        Ok(id)
    }

    /// Pauses or resumes. A resumed schedule skips what the pause covered: its first run is the next occurrence.
    pub fn assistant_schedule_pause(&mut self, id: i64, paused: bool, zone: &dyn Zone, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        let r = one(&tx, id)?;
        if r.paused == paused {
            return Ok(());
        }
        tx.execute("UPDATE assistant_schedules SET paused = ?2, from_at = ?3 WHERE id = ?1", params![id, paused, now])?;
        audit(&tx, now, "schedule_changed", None, serde_json::json!({ "schedule": id, "change": if paused { "paused" } else { "resumed" }, "by": SET_BY }))?;
        pass_in(&tx, zone, now, false)?;
        tx.commit()?;
        Ok(())
    }

    /// Deletes a schedule and its text. Runs already made stay as they are, and so does their history.
    pub fn assistant_schedule_delete(&mut self, id: i64, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        let r = one(&tx, id)?;
        expire_pending(&tx, &r.subject(), i64::MAX, "Schedule deleted", now)?;
        tx.execute("DELETE FROM assistant_schedules WHERE id = ?1", [id])?;
        audit(&tx, now, "schedule_changed", None, serde_json::json!({ "schedule": id, "change": "deleted", "by": SET_BY }))?;
        tx.commit()?;
        Ok(())
    }

    /// Every schedule, for Settings: when it runs, whether it is paused, who set it, the next and the last run.
    pub fn assistant_schedules(&mut self, zone: &dyn Zone, now: i64) -> Result<Vec<serde_json::Value>> {
        let tx = self.read_tx()?;
        all(&tx)?.iter().map(|r| view(&tx, r, zone, now)).collect()
    }

    /// The pass every event runs: keeps each schedule's next occurrence in place, expires what a newer run
    /// replaced, and, when `may_claim`, claims the occurrence that is due. A claim is returned for each one this
    /// call took and no other did, so one occurrence is never run twice, from here or from a second copy of the
    /// app. Only the latest due occurrence is claimed, so a missed run runs once, marked late.
    pub fn assistant_schedule_pass(&mut self, zone: &dyn Zone, now: i64, may_claim: bool) -> Result<Vec<Claim>> {
        let tx = self.write_tx()?;
        let claims = pass_in(&tx, zone, now, may_claim)?;
        tx.commit()?;
        Ok(claims)
    }

    /// A claimed run ended: its outcome goes on the run and in the audit trail, with who set the schedule and
    /// whether it ran late. No content. Written once: a second call changes nothing.
    pub fn assistant_run_end(&mut self, claim: &Claim, outcome: &str, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        let changed = tx.execute(
            "UPDATE schedule_runs SET outcome = ?3 WHERE schedule = ?1 AND occurrence = ?2 AND outcome IS NULL",
            params![claim.schedule, claim.occurrence, outcome],
        )?;
        if changed == 1 {
            let set_by: String = tx.query_row(
                "SELECT set_by FROM schedule_runs WHERE schedule = ?1 AND occurrence = ?2",
                params![claim.schedule, claim.occurrence],
                |r| r.get(0),
            )?;
            audit(
                &tx,
                now,
                "schedule_run_ended",
                Some(claim.item),
                serde_json::json!({ "schedule": claim.schedule, "occurrence": claim.occurrence, "set_by": set_by, "late": claim.late, "outcome": outcome }),
            )?;
        }
        tx.commit()?;
        Ok(())
    }
}
