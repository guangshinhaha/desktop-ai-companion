//! The one list (TD 2A): to-dos, reminders, follow-ups, ideas and updates are all items. Item text is
//! personal data, so it lives only in this encrypted file and no error or log line carries it.

use super::{Result, Store, StoreError};
use rusqlite::{params, OptionalExtension, Row, Transaction};

/// An enum stored as one of a closed set of words.
macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($variant:ident => $word:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $word),+ }
            }

            #[allow(dead_code)] // not every set of words is read back
            pub(super) fn parse(word: &str) -> Result<Self> {
                match word { $($word => Ok(Self::$variant),)+ _ => Err(unreadable()) }
            }
        }
    };
}

words!(Kind {
    Todo => "todo", TaskDue => "task_due", Unfinished => "unfinished", NeedsCheck => "needs_check",
    FollowUp => "follow_up", Idea => "idea", Update => "update",
});
words!(State {
    Proposed => "proposed", Open => "open", Snoozed => "snoozed", Done => "done",
    Dismissed => "dismissed", Expired => "expired",
});
words!(Owner { Me => "me", Assistant => "assistant" });
words!(
    /// Where the assistant is with its own item.
    Work {
        NotStarted => "not_started", Working => "working", WaitingApproval => "waiting_approval",
        Ready => "ready", Failed => "failed",
    }
);
words!(
    /// Who made a change.
    Via { Shell => "shell", Rule => "rule", Assistant => "assistant", Channel => "channel", Sync => "sync" }
);

/// What an item offers to do, with what it acts on (TD 2A, a closed set).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    OpenTask(String),
    OpenListRun(String),
    Draft(String),
    OpenLink(String),
    BuildDashboard(String),
    RecordTask(String),
    SetSchedule(String),
}

impl Action {
    /// The stored `action` and `action_ref`.
    fn columns(&self) -> (&'static str, Option<&str>) {
        match self {
            Action::None => ("none", Option::None),
            Action::OpenTask(r) => ("open_task", Some(r)),
            Action::OpenListRun(r) => ("open_list_run", Some(r)),
            Action::Draft(r) => ("draft", Some(r)),
            Action::OpenLink(r) => ("open_link", Some(r)),
            Action::BuildDashboard(r) => ("build_dashboard", Some(r)),
            Action::RecordTask(r) => ("record_task", Some(r)),
            Action::SetSchedule(r) => ("set_schedule", Some(r)),
        }
    }

    fn parse(action: &str, reference: Option<String>) -> Result<Self> {
        let with = |make: fn(String) -> Action| reference.map(make).ok_or_else(unreadable);
        match action {
            "none" => Ok(Action::None),
            "open_task" => with(Action::OpenTask),
            "open_list_run" => with(Action::OpenListRun),
            "draft" => with(Action::Draft),
            "open_link" => with(Action::OpenLink),
            "build_dashboard" => with(Action::BuildDashboard),
            "record_task" => with(Action::RecordTask),
            "set_schedule" => with(Action::SetSchedule),
            _ => Err(unreadable()),
        }
    }
}

/// How an item came about. It decides the starting state; no caller sets a state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The officer typed it.
    Typed,
    /// A reminder about work the officer started or scheduled.
    UserScheduled,
    /// The assistant or a rule suggests it.
    Proposed,
    /// It comes from outside content, such as mail.
    Outside,
}

/// TD 2A: typed items and reminders about the officer's own work start open. Everything else, and
/// every follow-up, idea and update, waits for the officer to accept it.
fn start_state(kind: Kind, origin: Origin) -> State {
    let own = matches!(origin, Origin::Typed | Origin::UserScheduled);
    if own && !matches!(kind, Kind::FollowUp | Kind::Idea | Kind::Update) {
        State::Open
    } else {
        State::Proposed
    }
}

/// Something that happens to an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemEvent {
    Accept,
    Dismiss,
    Expire,
    Snooze { until: i64 },
    Wake,
    Done,
    Undo,
}

impl ItemEvent {
    /// The `event` word in `item_events`.
    fn recorded(self) -> &'static str {
        match self {
            ItemEvent::Accept => "accepted",
            ItemEvent::Dismiss => "dismissed",
            ItemEvent::Expire => "expired",
            ItemEvent::Snooze { .. } => "snoozed",
            ItemEvent::Wake => "woken",
            ItemEvent::Done => "done",
            ItemEvent::Undo => "undone",
        }
    }
}

/// The TD 2A state table. `Undo` is not here: where it goes depends on the item's history
/// (see [`Store::apply`]).
pub fn next_state(from: State, event: &ItemEvent) -> Option<State> {
    use ItemEvent as E;
    use State::*;
    match (from, event) {
        (Proposed, E::Accept) => Some(Open),
        (Open, E::Snooze { .. }) => Some(Snoozed),
        (Snoozed, E::Wake) => Some(Open),
        (Open | Snoozed, E::Done) => Some(Done),
        (Proposed | Open | Snoozed, E::Dismiss) => Some(Dismissed),
        (Proposed | Open | Snoozed, E::Expire) => Some(Expired),
        _ => Option::None,
    }
}

fn is_closed(state: State) -> bool {
    matches!(state, State::Done | State::Dismissed | State::Expired)
}

/// The closed table of an assistant item's `work` (#171). One move per line, and nothing else is allowed:
/// a task is never set back to `not_started`, and a `ready` or `failed` one is final (a second try is a
/// new task). `waiting_approval` is in the table and in the list, but nothing in M1 produces it, because
/// nothing in M1 sends or changes anything outside the app.
pub fn next_work(from: Work, to: Work) -> bool {
    use Work::*;
    matches!(
        (from, to),
        (NotStarted, Working)
            | (Working, Ready | Failed | WaitingApproval)
            | (WaitingApproval, Working | Failed)
    )
}

/// A confirmed schedule's turn to run, minted by the store when it inserts the run's row (#261). Its fields are
/// private and only `store/schedules.rs` builds one, so a `Claim` exists only for an occurrence of a schedule the
/// officer confirmed, that has not run, and that nobody else claimed first. It is not `Clone`.
#[derive(Debug, PartialEq, Eq)]
pub struct Claim {
    pub(super) schedule: i64,
    pub(super) occurrence: i64,
    pub(super) item: i64,
    pub(super) late: bool,
}

impl Claim {
    pub fn schedule(&self) -> i64 {
        self.schedule
    }

    pub fn occurrence(&self) -> i64 {
        self.occurrence
    }

    pub fn item(&self) -> i64 {
        self.item
    }

    pub fn late(&self) -> bool {
        self.late
    }
}

/// What started a task. Both count as the officer starting it (decision 0022 for the button, decision 0023 for a
/// schedule the officer confirmed). Naming it takes the officer's button or a [`Claim`].
#[derive(Debug, Clone, Copy)]
pub enum StartedBy<'a> {
    Button,
    Schedule(&'a Claim),
}

#[derive(Debug, Clone, Copy)]
enum How {
    Button,
    Schedule { late: bool },
}

/// The officer starting a task: pressing Start, or a schedule they confirmed coming due. It is the only way into
/// `working`: [`Store::start_work`] takes one, and [`UserStart::confirmed`] is called in one place, the
/// `assistant::begin` function both paths go through (a test reads the source to check that, and that
/// `StartedBy::Button` is named in one place too, the Start command). This is a text check, not a seal: it
/// catches a plain second call. A rule, a notification, a sync, an accepted proposal, a launch or a wake has no
/// `Claim` and no button to give.
#[derive(Debug)]
pub struct UserStart(How);

impl UserStart {
    /// Called only by `assistant::begin`.
    pub fn confirmed(by: StartedBy<'_>) -> UserStart {
        UserStart(match by {
            StartedBy::Button => How::Button,
            StartedBy::Schedule(c) => How::Schedule { late: c.late },
        })
    }
}

/// How a working task ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkEnd {
    Ready,
    Failed,
    WaitingApproval,
}

impl WorkEnd {
    fn work(self) -> Work {
        match self {
            WorkEnd::Ready => Work::Ready,
            WorkEnd::Failed => Work::Failed,
            WorkEnd::WaitingApproval => Work::WaitingApproval,
        }
    }

    fn recorded(self) -> &'static str {
        match self {
            WorkEnd::Ready => "work_ready",
            WorkEnd::Failed => "work_failed",
            WorkEnd::WaitingApproval => "work_waiting_approval",
        }
    }
}

/// An assistant item's `work` and `state`, read in a transaction.
fn work_of(tx: &Transaction<'_>, id: i64) -> Result<(State, Work)> {
    let (state, work): (String, Option<String>) = tx
        .query_row(
            "SELECT state, work FROM items WHERE id = ?1 AND owner = 'assistant' AND purged_at IS NULL",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| refused("no such assistant task"))?;
    Ok((State::parse(&state)?, Work::parse(&work.ok_or_else(unreadable)?)?))
}

/// One `work` move and its history row, inside the caller's transaction. The move must be in [`next_work`].
fn move_work(tx: &Transaction<'_>, id: i64, to: Work, event: &str, via: Via, reason: Option<&str>, now: i64) -> Result<()> {
    let (state, from) = work_of(tx, id)?;
    if !next_work(from, to) {
        return Err(refused("the task cannot move that way from where it is"));
    }
    // A closed item keeps the time it was closed (the purge counts from it), even if its run ends later.
    tx.execute(
        "UPDATE items SET work = ?2, updated_at = CASE WHEN state IN ('done', 'dismissed', 'expired') THEN updated_at ELSE ?3 END
         WHERE id = ?1",
        params![id, to.as_str(), now],
    )?;
    // `from_state` and `to_state` hold the item's state, which a work move does not change; the move itself is the reason.
    tx.execute(
        "INSERT INTO item_events (item, at, event, via, from_state, to_state, reason) VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
        params![id, now, event, via.as_str(), state.as_str(), reason],
    )?;
    Ok(())
}

/// An item as a rule or the officer writes it. It has no state or work status: the store sets both.
#[derive(Debug, Clone)]
pub struct ItemDraft<'a> {
    pub kind: Kind,
    pub title: &'a str,
    pub why: &'a str,
    /// The rule, or entry path, that made it.
    pub rule: &'a str,
    pub owner: Owner,
    pub account: Option<&'a str>,
    /// The provider's id, for synced items.
    pub external: Option<&'a str>,
    /// A task, task version, run or message id.
    pub subject: Option<&'a str>,
    /// One key per real thing, so writing it again updates the same item.
    pub dedupe_key: &'a str,
    pub due_at: Option<i64>,
    pub action: Action,
    pub classification: &'a str,
    pub origin: Origin,
}

/// An item as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemView {
    pub id: i64,
    pub kind: Kind,
    pub title: String,
    pub why: String,
    pub rule: String,
    pub account: Option<String>,
    pub owner: Owner,
    pub work: Option<Work>,
    pub state: State,
    pub due_at: Option<i64>,
    pub snooze_until: Option<i64>,
    pub action: Action,
    pub classification: String,
    /// Why a done, dismissed or expired item was closed. Always present when a rule or the
    /// assistant closed it.
    pub close_reason: Option<String>,
}

fn unreadable() -> StoreError {
    StoreError::Db("the item list holds a value this build does not know".into())
}

fn refused(why: &str) -> StoreError {
    StoreError::Db(why.into())
}

fn known_classification(level: &str) -> bool {
    crate::chat::OFFICER_LEVELS.contains(&level) || ["personal", "synthetic", "unknown"].contains(&level)
}

fn read_item(row: &Row<'_>) -> Result<ItemView> {
    let word = |i: usize| row.get::<_, String>(i);
    Ok(ItemView {
        id: row.get(0)?,
        kind: Kind::parse(&word(1)?)?,
        title: row.get(2)?,
        why: row.get(3)?,
        rule: row.get(4)?,
        account: row.get(5)?,
        owner: Owner::parse(&word(6)?)?,
        work: row.get::<_, Option<String>>(7)?.map(|w| Work::parse(&w)).transpose()?,
        state: State::parse(&word(8)?)?,
        due_at: row.get(9)?,
        snooze_until: row.get(10)?,
        action: Action::parse(&word(11)?, row.get(12)?)?,
        classification: row.get(13)?,
        close_reason: row.get(14)?,
    })
}

/// Whether the officer made this item: typed here, on the phone channel, or in Google Tasks. Read from
/// who wrote its `created` event, since the store keeps no origin.
fn typed_by_officer(tx: &Transaction<'_>, id: i64) -> Result<bool> {
    let via: Option<String> = tx
        .query_row("SELECT via FROM item_events WHERE item = ?1 AND event = 'created'", [id], |r| r.get(0))
        .optional()?;
    Ok(matches!(via.as_deref(), Some("shell" | "channel" | "sync")))
}

/// The body of [`Store::upsert_item`], inside a transaction the caller holds, so a rule can write several
/// items and close others in one commit.
pub(super) fn upsert_in(tx: &Transaction<'_>, draft: &ItemDraft<'_>, via: Via, now: i64) -> Result<i64> {
    let (action, action_ref) = draft.action.columns();
    if [draft.title, draft.why, draft.rule, draft.dedupe_key].iter().any(|v| v.trim().is_empty())
        || action_ref.is_some_and(|r| r.trim().is_empty())
    {
        return Err(refused("an item needs a title, a reason, a rule, a key and what its action acts on"));
    }
    if !known_classification(draft.classification) {
        return Err(refused("unknown classification"));
    }
    // TD 2A: the assistant proposes. An item it makes never starts `open`.
    if via == Via::Assistant && start_state(draft.kind, draft.origin) != State::Proposed {
        return Err(refused("the assistant cannot make an item that starts open, only propose one"));
    }
    let existing: Option<(i64, String, Option<i64>)> = tx
        .query_row(
            "SELECT id, state, purged_at FROM items WHERE dedupe_key = ?1",
            [draft.dedupe_key],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let id = match existing {
        Some((id, state, purged_at)) => {
            // An assistant upsert never rewrites an item the officer typed (TD 2A): it is a no-op.
            if purged_at.is_none()
                && !is_closed(State::parse(&state)?)
                && !(via == Via::Assistant && typed_by_officer(tx, id)?)
            {
                tx.execute(
                    "UPDATE items SET title = ?2, why = ?3, due_at = ?4, action = ?5, action_ref = ?6,
                       classification = ?7, updated_at = ?8 WHERE id = ?1",
                    params![id, draft.title, draft.why, draft.due_at, action, action_ref,
                        draft.classification, now],
                )?;
            }
            id
        }
        Option::None => {
            let state = start_state(draft.kind, draft.origin);
            let work = (draft.owner == Owner::Assistant).then(|| Work::NotStarted.as_str());
            tx.execute(
                "INSERT INTO items (kind, title, why, rule, owner, work, account, external, subject,
                   dedupe_key, state, due_at, action, action_ref, classification, created_at, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?16)",
                params![draft.kind.as_str(), draft.title, draft.why, draft.rule, draft.owner.as_str(),
                    work, draft.account, draft.external, draft.subject, draft.dedupe_key,
                    state.as_str(), draft.due_at, action, action_ref, draft.classification, now],
            )?;
            let id = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO item_events (item, at, event, via, to_state) VALUES (?1, ?2, 'created', ?3, ?4)",
                params![id, now, via.as_str(), state.as_str()],
            )?;
            id
        }
    };
    Ok(id)
}

/// The body of [`Store::apply`], inside a transaction the caller holds.
pub(super) fn apply_in(
    tx: &Transaction<'_>,
    id: i64,
    event: ItemEvent,
    via: Via,
    reason: Option<&str>,
    now: i64,
) -> Result<State> {
    let automatic = matches!(via, Via::Rule | Via::Assistant);
    let reason = reason.map(str::trim).filter(|r| !r.is_empty());
    let word: String = tx
        .query_row("SELECT state FROM items WHERE id = ?1 AND purged_at IS NULL", [id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| refused("no such item"))?;
    let from = State::parse(&word)?;
    if event == ItemEvent::Accept && !matches!(via, Via::Shell | Via::Channel) {
        return Err(refused("only the officer can accept a proposal"));
    }
    let officer = matches!(via, Via::Shell | Via::Channel);
    // The assistant only proposes: it cannot move an item the officer typed, except to mark it done.
    if via == Via::Assistant
        && matches!(event, ItemEvent::Snooze { .. } | ItemEvent::Dismiss | ItemEvent::Expire)
        && typed_by_officer(tx, id)?
    {
        return Err(refused("the assistant cannot snooze, dismiss or expire an item the officer typed"));
    }
    match event {
        ItemEvent::Snooze { until } if until <= now => {
            return Err(refused("a snooze needs a time ahead"));
        }
        // Only the officer, undoing their own snooze, can wake an item early.
        ItemEvent::Wake if !officer && from == State::Snoozed => {
            let until: Option<i64> =
                tx.query_row("SELECT snooze_until FROM items WHERE id = ?1", [id], |r| r.get(0))?;
            if until.is_some_and(|t| now < t) {
                return Err(refused("the snooze time has not passed"));
            }
        }
        _ => {}
    }
    let to = if event == ItemEvent::Undo {
        // Sync may only reopen a done item, when Google Tasks un-completes it. A dismissal stays.
        let sync_reopens = via == Via::Sync && from == State::Done;
        if automatic || (via == Via::Sync && !sync_reopens) {
            return Err(refused("only the officer can undo"));
        }
        if !matches!(from, State::Done | State::Dismissed) {
            return Err(refused("only a done or dismissed item can be undone"));
        }
        // A "make it repeat" card that was accepted has already made its series. Undo would only reopen the
        // card and leave the series running, so it is not offered (#311).
        let made_series: bool = tx.query_row(
            "SELECT kind = 'idea' AND action = 'set_schedule' FROM items WHERE id = ?1",
            [id],
            |r| r.get(0),
        )?;
        if made_series && from == State::Done {
            return Err(refused("this idea already made the to-do repeat"));
        }
        let earlier: String = tx.query_row(
            "SELECT from_state FROM item_events WHERE item = ?1 AND to_state = ?2 AND substr(event, 1, 5) <> 'work_' ORDER BY id DESC LIMIT 1",
            params![id, word],
            |r| r.get(0),
        )?;
        State::parse(&earlier)?
    } else {
        next_state(from, &event).ok_or_else(|| refused("the item cannot move that way from its state"))?
    };
    if is_closed(to) && automatic && reason.is_none() {
        return Err(refused("a rule or the assistant must say why it closes an item"));
    }
    // A closed item keeps its snooze time, so an undo back to snoozed can still wake.
    tx.execute(
        "UPDATE items SET state = ?2, updated_at = ?3, snooze_until = CASE
           WHEN ?4 IS NOT NULL THEN ?4 WHEN ?2 = 'open' THEN NULL ELSE snooze_until END
         WHERE id = ?1",
        params![id, to.as_str(), now, match event {
            ItemEvent::Snooze { until } => Some(until),
            _ => Option::None,
        }],
    )?;
    tx.execute(
        "INSERT INTO item_events (item, at, event, via, from_state, to_state, reason)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, now, event.recorded(), via.as_str(), from.as_str(), to.as_str(), reason],
    )?;
    if is_closed(to) {
        // Only the requests still ahead. One whose time has passed has fired, and reconcile counts it
        // (`reminder_delivered`) the next time it runs, so closing the item must not hide it from that count.
        tx.execute("UPDATE notifications SET state = 'cancelled' WHERE item = ?1 AND fire_at > ?2", params![id, now])?;
    }
    if !automatic {
        count_dismissals(tx, id, &event, from, to)?;
    }
    Ok(to)
}

/// How long an update stays on the list (TD 2A and 2D).
pub const UPDATE_DAYS: i64 = 14;

/// The body of [`Store::expire_updates`], inside a transaction the caller holds.
pub(super) fn expire_updates_in(tx: &Transaction<'_>, now: i64) -> Result<usize> {
    let cutoff = now - UPDATE_DAYS * super::SECONDS_PER_DAY;
    let due: Vec<i64> = {
        let mut statement = tx.prepare(
            "SELECT id FROM items WHERE kind = 'update' AND purged_at IS NULL
               AND state IN ('proposed', 'open', 'snoozed') AND created_at <= ?1",
        )?;
        let ids = statement.query_map([cutoff], |r| r.get(0))?;
        ids.collect::<std::result::Result<_, _>>()?
    };
    for id in &due {
        apply_in(tx, *id, ItemEvent::Expire, Via::Rule, Some("Added more than 14 days ago"), now)?;
    }
    // The excerpt goes at 14 days, whatever state the card is in.
    #[cfg(feature = "prototype")]
    super::feed::drop_old_texts(tx, cutoff)?;
    Ok(due.len())
}

/// Whether the item's `task_due` series is muted right now. False for any other item.
fn series_muted(tx: &Transaction<'_>, id: i64) -> Result<bool> {
    Ok(tx.query_row(
        "SELECT COALESCE(MAX(muted), 0) FROM rule_state
         WHERE rule = 'task_due' AND subject = (SELECT subject FROM items WHERE id = ?1 AND rule = 'task_due')",
        [id],
        |r| r.get::<_, i64>(0),
    )? != 0)
}

/// TD 2B mute, kept in the same transaction as the move. Only a `task_due` item counts, so no other rule
/// can be muted from here. A dismissal adds one and two in a row mute the series; done resets the count;
/// undoing a dismissal takes one off. An expiry is neither, so it leaves the count alone.
fn count_dismissals(tx: &Transaction<'_>, id: i64, event: &ItemEvent, from: State, to: State) -> Result<()> {
    let sql = match (event, from, to) {
        (ItemEvent::Dismiss, _, _) => {
            "UPDATE rule_state SET dismiss_streak = dismiss_streak + 1, muted = (dismiss_streak + 1 >= 2)"
        }
        (ItemEvent::Done, _, _) => "UPDATE rule_state SET dismiss_streak = 0, muted = 0",
        (ItemEvent::Undo, State::Dismissed, _) => {
            "UPDATE rule_state SET dismiss_streak = MAX(dismiss_streak - 1, 0), muted = (MAX(dismiss_streak - 1, 0) >= 2)"
        }
        _ => return Ok(()),
    };
    tx.execute(
        &format!(
            "{sql} WHERE rule = 'task_due' AND subject = (SELECT subject FROM items WHERE id = ?1 AND rule = 'task_due')"
        ),
        [id],
    )?;
    Ok(())
}

impl Store {
    /// The item tables. Additive and idempotent (`IF NOT EXISTS`), kept apart from `migrate` and
    /// `user_version`. The triggers hold three rules for any writer: the event history is append-only
    /// until its item is purged, and only an open or snoozed item has a future scheduled notification.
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
             -- What an assistant task made, kept in the app and linked to its item (#171). Purged with the item.
             CREATE TABLE IF NOT EXISTS assistant_output (
               item INTEGER PRIMARY KEY REFERENCES items(id), at INTEGER NOT NULL, body TEXT NOT NULL);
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
             -- An update never notifies (#181), whatever writes the row.
             CREATE TRIGGER IF NOT EXISTS notifications_no_update_insert BEFORE INSERT ON notifications
               WHEN NEW.state = 'scheduled'
                 AND (SELECT kind FROM items WHERE id = NEW.item) = 'update'
               BEGIN SELECT RAISE(ABORT, 'an update never notifies'); END;
             CREATE TRIGGER IF NOT EXISTS notifications_no_update_update BEFORE UPDATE OF state, item ON notifications
               WHEN NEW.state = 'scheduled'
                 AND (SELECT kind FROM items WHERE id = NEW.item) = 'update'
               BEGIN SELECT RAISE(ABORT, 'an update never notifies'); END;
             CREATE TRIGGER IF NOT EXISTS notifications_update_guard BEFORE UPDATE OF state, item ON notifications
               WHEN NEW.state = 'scheduled' AND COALESCE(
                 (SELECT state FROM items WHERE id = NEW.item AND purged_at IS NULL), 'missing')
                 NOT IN ('open', 'snoozed')
               BEGIN SELECT RAISE(ABORT, 'only an open or snoozed item has a notification'); END;",
        )?;
        Ok(())
    }

    /// Writes an item once per `dedupe_key` and returns its id. A new key starts in the state its
    /// origin gives it. A proposed, open or snoozed item takes the new text, due time, action and
    /// classification, and keeps its state. A done, dismissed, expired or purged item is left
    /// alone, so a dismissed key comes back only if the officer undoes it.
    pub fn upsert_item(&mut self, draft: &ItemDraft<'_>, via: Via, now: i64) -> Result<i64> {
        let tx = self.write_tx()?;
        let id = upsert_in(&tx, draft, via, now)?;
        tx.commit()?;
        Ok(id)
    }

    /// The officer changes the words or the time of a to-do they own (#177). A title and a due time, both optional;
    /// a to-do that is open, snoozed or proposed and is the officer's (`owner me`, kind `todo`). Recorded as an
    /// `edited` event with the officer's `via`, so the history shows who changed it. Nothing else may use this: a
    /// rule, the assistant and a sync change items through their own paths.
    pub fn edit_todo(&mut self, id: i64, title: Option<&str>, due_at: Option<i64>, via: Via, now: i64) -> Result<()> {
        if !matches!(via, Via::Shell | Via::Channel) {
            return Err(refused("only the officer edits a to-do"));
        }
        let title = title.map(str::trim);
        if title.is_some_and(str::is_empty) {
            return Err(refused("a to-do needs a title"));
        }
        if title.is_none() && due_at.is_none() {
            return Err(refused("nothing to change"));
        }
        let tx = self.write_tx()?;
        let (kind, owner, state): (String, String, String) = tx
            .query_row("SELECT kind, owner, state FROM items WHERE id = ?1 AND purged_at IS NULL", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .optional()?
            .ok_or_else(|| refused("no such item"))?;
        if kind != Kind::Todo.as_str() || owner != Owner::Me.as_str() || !matches!(State::parse(&state)?, State::Proposed | State::Open | State::Snoozed) {
            return Err(refused("only an open to-do of the officer's can be edited"));
        }
        tx.execute(
            "UPDATE items SET title = COALESCE(?2, title), due_at = COALESCE(?3, due_at), updated_at = ?4 WHERE id = ?1",
            params![id, title, due_at, now],
        )?;
        // What the officer set themselves, so a Google Tasks sync can tell their edit from a rule's or the assistant's (#178).
        #[cfg(feature = "prototype")]
        Store::note_user_edit_in(&tx, id, title, due_at)?;
        tx.execute(
            "INSERT INTO item_events (item, at, event, via, from_state, to_state) VALUES (?1, ?2, 'edited', ?3, ?4, ?4)",
            params![id, now, via.as_str(), state],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Moves an item and records the move; returns the new state. A move the TD 2A table does not
    /// allow changes nothing. Only the officer, in the app or on the phone channel, can accept a
    /// proposal. A rule or the assistant must say why it closes an item, and cannot undo. Undo takes a done or dismissed item back to the state it was closed from.
    pub fn apply(
        &mut self,
        id: i64,
        event: ItemEvent,
        via: Via,
        reason: Option<&str>,
        now: i64,
    ) -> Result<State> {
        self.apply_muting(id, event, via, reason, now).map(|(to, _)| to)
    }

    /// [`Store::apply`], also saying whether this move is the one that muted the item's series. Read in
    /// the same write transaction, so a mute another writer commits is never counted as this one's.
    pub fn apply_muting(
        &mut self,
        id: i64,
        event: ItemEvent,
        via: Via,
        reason: Option<&str>,
        now: i64,
    ) -> Result<(State, bool)> {
        let tx = self.write_tx()?;
        let before = series_muted(&tx, id)?;
        let to = apply_in(&tx, id, event, via, reason, now)?;
        let muted_now = !before && series_muted(&tx, id)?;
        tx.commit()?;
        Ok((to, muted_now))
    }

    /// Records a notification to fire at `fire_at` and returns its id. Refused for any item that is
    /// not open or snoozed, so a proposal never notifies.
    pub fn schedule_notification(&mut self, item: i64, fire_at: i64) -> Result<i64> {
        let tx = self.write_tx()?;
        tx.execute(
            "INSERT INTO notifications (item, fire_at, state) VALUES (?1, ?2, 'scheduled')",
            params![item, fire_at],
        )?;
        let id = tx.last_insert_rowid();
        tx.commit()?;
        Ok(id)
    }

    /// Every item that still has its text, oldest first.
    pub fn list_items(&self) -> Result<Vec<ItemView>> {
        let mut statement = self.conn.prepare(
            "SELECT id, kind, title, why, rule, account, owner, work, state, due_at, snooze_until,
               action, action_ref, classification,
               CASE WHEN state IN ('done', 'dismissed', 'expired') THEN
                 (SELECT reason FROM item_events e WHERE e.item = items.id AND e.to_state = items.state AND substr(e.event, 1, 5) <> 'work_'
                  ORDER BY e.id DESC LIMIT 1) END
             FROM items WHERE purged_at IS NULL ORDER BY id",
        )?;
        let mut rows = statement.query([])?;
        let mut items = Vec::new();
        while let Some(row) = rows.next()? {
            items.push(read_item(row)?);
        }
        Ok(items)
    }

    /// Moves every proposed, open or snoozed `update` added 14 days or more before `now` to `expired`,
    /// through the same state table as any other move, and returns how many. TD 2A: the 14 days count
    /// from when the card was added. A closed update is left alone.
    pub fn expire_updates(&mut self, now: i64) -> Result<usize> {
        let tx = self.write_tx()?;
        let n = expire_updates_in(&tx, now)?;
        tx.commit()?;
        Ok(n)
    }

    /// The officer presses Start on an open assistant task that has not started (#171). The token is the
    /// officer's press, so no other caller can reach `working`. Records `started` with `via = shell`.
    pub fn start_work(&mut self, id: i64, press: UserStart, now: i64) -> Result<()> {
        let tx = self.write_tx()?;
        let (state, work) = work_of(&tx, id)?;
        // Only a task that has not started: a task waiting for an approval is answered by the officer, never by a
        // press or a schedule starting it again.
        if state != State::Open || work != Work::NotStarted {
            return Err(refused("only an open task that has not started can be started"));
        }
        // A scheduled start is recorded as the rule's, with the reason, so the history shows who started it.
        let (via, reason) = match press.0 {
            How::Button => (Via::Shell, None),
            How::Schedule { late: false } => (Via::Rule, Some("scheduled")),
            How::Schedule { late: true } => (Via::Rule, Some("scheduled, ran late")),
        };
        move_work(&tx, id, Work::Working, "work_started", via, reason, now)?;
        tx.commit()?;
        Ok(())
    }

    /// A working task ends. `output` is the draft: required for `Ready`, kept in the app and linked to the
    /// item. `note` is a short plain reason for a failure or a wait, never item text.
    pub fn finish_work(&mut self, id: i64, end: WorkEnd, output: Option<&str>, note: Option<&str>, now: i64) -> Result<()> {
        let output = output.filter(|o| !o.trim().is_empty());
        if (end == WorkEnd::Ready) != output.is_some() {
            return Err(refused("a ready task has its draft and no other ending has one"));
        }
        let tx = self.write_tx()?;
        move_work(&tx, id, end.work(), end.recorded(), Via::Assistant, note, now)?;
        if let Some(body) = output {
            tx.execute("INSERT INTO assistant_output (item, at, body) VALUES (?1, ?2, ?3)", params![id, now, body])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Launch: every task still `working` died with the last run, so it is `failed` with an `interrupted`
    /// note. Never back to `not_started` and never resumed, which is what #113 taught (a task that ran twice).
    pub fn fail_interrupted(&mut self, now: i64) -> Result<usize> {
        let tx = self.write_tx()?;
        let ids: Vec<i64> = {
            let mut st = tx.prepare("SELECT id FROM items WHERE owner = 'assistant' AND work = 'working' AND purged_at IS NULL")?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        for id in &ids {
            move_work(&tx, *id, Work::Failed, "work_interrupted", Via::Rule, Some("interrupted"), now)?;
        }
        tx.commit()?;
        Ok(ids.len())
    }

    /// The draft an assistant task made, if it has one.
    pub fn task_output(&self, id: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT body FROM assistant_output WHERE item = ?1 AND (SELECT purged_at FROM items WHERE id = ?1) IS NULL",
                [id],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Why a task is failed or waiting: the note on its latest work move.
    pub fn work_note(&self, id: i64) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row(
                "SELECT reason FROM item_events WHERE item = ?1 AND substr(event, 1, 5) = 'work_' ORDER BY id DESC LIMIT 1",
                [id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    }

    /// Removes the text of items closed more than `retention_days` ago, with their history and
    /// notifications, and returns how many. Each row stays as a blank holding its `dedupe_key`, so
    /// the item does not return. There is no undo after this.
    pub fn purge_items(&mut self, now: i64, retention_days: u32) -> Result<usize> {
        if retention_days == 0 {
            return Err(refused("retention must be at least 1 day"));
        }
        // A closed item is never updated again, so `updated_at` is when it was closed.
        let cutoff = now - i64::from(retention_days) * super::SECONDS_PER_DAY;
        let tx = self.write_tx()?;
        let due: Vec<i64> = {
            let mut statement = tx.prepare(
                "SELECT id FROM items WHERE state IN ('done', 'dismissed', 'expired')
                   AND purged_at IS NULL AND updated_at < ?1",
            )?;
            let ids = statement.query_map([cutoff], |r| r.get(0))?;
            ids.collect::<std::result::Result<_, _>>()?
        };
        for id in &due {
            // `purged_at` goes first: the history can be deleted only once it is set.
            tx.execute(
                "UPDATE items SET purged_at = ?2, title = '', why = '', account = NULL, external = NULL,
                   subject = NULL, action = 'none', action_ref = NULL WHERE id = ?1",
                params![id, now],
            )?;
            tx.execute("DELETE FROM item_events WHERE item = ?1", [id])?;
            tx.execute("DELETE FROM notifications WHERE item = ?1", [id])?;
            tx.execute("DELETE FROM assistant_output WHERE item = ?1", [id])?;
            // A purged item is unlinked, never deleted in Google (decision 0017 section 6.7).
            #[cfg(feature = "prototype")]
            Store::forget_task_link_in(&tx, *id)?;
        }
        #[cfg(feature = "prototype")]
        super::feed::drop_purged_texts(&tx)?;
        tx.commit()?;
        Ok(due.len())
    }
}
