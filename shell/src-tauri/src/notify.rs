//! Reminders and notifications (#166, TD 2B, 2C and 10). [`plan`] is a pure function from a snapshot of
//! the list, the officer's settings and the current time to the notifications that should exist. It reads
//! no clock, does no I/O and takes no lock, in the same style as `rules::task_due`. [`reconcile`] (further
//! down) then makes the operating system hold exactly that plan.
//!
//! Item text is personal data. What reaches the OS is small: the item's title, or "1 thing due" with names
//! hidden, and an opaque item id (decision 0010 point 9). No error here carries item text.

use crate::rules::{Date, Zone};
use crate::store::{Kind, Owner, State};

/// Where the morning summary is planned, in minutes after local midnight (09:00).
pub const SUMMARY_MINUTE: u32 = 540;
/// How many days ahead summaries are planned, counting today.
pub const SUMMARY_DAYS: i64 = 14;
/// Notifications the assistant chose, per local day. Times the officer set are outside the cap.
pub const NUDGE_CAP: usize = 2;
/// The most requests the OS is given. macOS silently drops past about 99 (decision 0010 point 3).
pub const MAX_PENDING: usize = 64;

/// One item as the planner reads it. The store builds these from the items that still have their text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanItem {
    pub id: i64,
    pub kind: Kind,
    pub state: State,
    pub owner: Owner,
    pub subject: Option<String>,
    pub title: String,
    pub due_at: Option<i64>,
    pub snooze_until: Option<i64>,
    /// An item the officer stopped on purpose (TD 2B). Always `false` from the store in M1, because only
    /// the run rules make one and TD 12 defers them.
    pub quiet: bool,
}

/// A span of the day, in minutes after local midnight. `start` greater than `end` runs past midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QuietHours {
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotifySettings {
    pub hide_names: bool,
    pub quiet_hours: Option<QuietHours>,
}

impl Default for NotifySettings {
    fn default() -> Self {
        NotifySettings { hide_names: false, quiet_hours: Some(QuietHours { start: 22 * 60, end: 8 * 60 }) }
    }
}

/// A notification the OS should hold. `id` is `item:42` or `summary:2026-12-11`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub id: String,
    pub item: Option<i64>,
    pub fire_at: i64,
    pub body: String,
}

/// The identifier of an item's request.
pub fn item_request_id(item: i64) -> String {
    format!("item:{item}")
}

/// The item id inside a request identifier made by [`item_request_id`].
pub fn item_of_request_id(id: &str) -> Option<i64> {
    id.strip_prefix("item:")?.parse().ok().filter(|n: &i64| *n > 0)
}

const HIDDEN_BODY: &str = "1 thing due";

/// A time is the officer's when they typed the to-do, scheduled the series or chose the snooze. Anything
/// else is the assistant's. In M1 every real item is the officer's (the issue's "Decided").
fn set_by_officer(item: &PlanItem) -> bool {
    item.owner == Owner::Me && matches!(item.kind, Kind::Todo | Kind::TaskDue)
}

fn notifiable(item: &PlanItem) -> bool {
    matches!(item.state, State::Open | State::Snoozed)
}

/// When this item alone would notify, and whether the officer set that time. Never a time at or before
/// `now` (decision 0010 point 4): a woken snooze falls back to its due time.
fn own_time(item: &PlanItem, now: i64) -> Option<(i64, bool)> {
    let due = item.due_at.filter(|t| *t > now).map(|t| (t, set_by_officer(item)));
    match item.state {
        State::Open => due,
        State::Snoozed => item.snooze_until.filter(|t| *t > now).map(|t| (t, true)).or(due),
        _ => None,
    }
}

/// TD 2B "one per task": items sharing a subject whose kind is one of these form one group.
fn rank(kind: Kind) -> Option<u8> {
    match kind {
        Kind::Unfinished => Some(0),
        Kind::NeedsCheck => Some(1),
        Kind::TaskDue => Some(2),
        _ => None,
    }
}

fn group_of(item: &PlanItem) -> Option<&str> {
    rank(item.kind)?;
    item.subject.as_deref()
}

/// Whether `minute` of the day is inside quiet hours.
fn in_quiet(q: QuietHours, minute: u32) -> bool {
    if q.start == q.end {
        false
    } else if q.start < q.end {
        (q.start..q.end).contains(&minute)
    } else {
        minute >= q.start || minute < q.end
    }
}

fn minute_of(zone: &dyn Zone, t: i64) -> (Date, u32) {
    let day = zone.date_of(t);
    let minute = ((t - zone.at(day, 0)).div_euclid(60)).clamp(0, 24 * 60 - 1) as u32;
    (day, minute)
}

/// `t`, or the end of quiet hours if `t` falls inside them.
fn out_of_quiet(zone: &dyn Zone, q: Option<QuietHours>, t: i64) -> i64 {
    let Some(q) = q else { return t };
    let (day, minute) = minute_of(zone, t);
    if !in_quiet(q, minute) {
        return t;
    }
    let after_midnight_part = q.start > q.end && minute >= q.start;
    let target = if after_midnight_part { Date::from_days(day.days() + 1) } else { day };
    zone.at(target, q.end)
}

/// What should be pending now, soonest first and at most [`MAX_PENDING`]. Order of work: item
/// notifications, quiet-hour moves, the daily cap, summaries, the cut.
pub fn plan(items: &[PlanItem], settings: &NotifySettings, zone: &dyn Zone, now: i64) -> Vec<Planned> {
    let live: Vec<&PlanItem> = items.iter().filter(|i| notifiable(i)).collect();
    let item_body = |i: &PlanItem| {
        if settings.hide_names {
            HIDDEN_BODY.to_string()
        } else {
            i.title.trim().to_string()
        }
    };

    // One shown item per group; the rest of the group only lends it a due time.
    let mut groups: std::collections::BTreeMap<&str, Vec<&PlanItem>> = std::collections::BTreeMap::new();
    let mut singles: Vec<&PlanItem> = Vec::new();
    for item in &live {
        match group_of(item) {
            Some(subject) => groups.entry(subject).or_default().push(item),
            None => singles.push(item),
        }
    }
    // (item, fire_at, set by officer)
    let mut entries: Vec<(&PlanItem, i64, bool)> = Vec::new();
    let mut shown: Vec<&PlanItem> = Vec::new();
    for members in groups.values() {
        let head = members
            .iter()
            .min_by_key(|m| (rank(m.kind).unwrap_or(u8::MAX), m.due_at.unwrap_or(i64::MAX), m.id))
            .copied()
            .expect("a group has a member");
        shown.push(head);
        // A quiet member contributes no time, so a quiet item never hides a new due period.
        let best = members.iter().filter(|m| !m.quiet).filter_map(|m| own_time(m, now)).min_by_key(|(t, _)| *t);
        if let Some((t, officer)) = best {
            entries.push((head, t, officer));
        }
    }
    for item in &singles {
        shown.push(item);
        if !item.quiet {
            if let Some((t, officer)) = own_time(item, now) {
                entries.push((item, t, officer));
            }
        }
    }

    // Quiet hours move what the assistant chose, never what the officer set.
    for (_, t, officer) in entries.iter_mut() {
        if !*officer {
            *t = out_of_quiet(zone, settings.quiet_hours, *t);
        }
    }

    // The cap keeps the earliest assistant-chosen few of each local day.
    entries.sort_by_key(|(i, t, _)| (*t, i.id));
    let mut per_day: std::collections::BTreeMap<i64, usize> = std::collections::BTreeMap::new();
    entries.retain(|(_, t, officer)| {
        if *officer {
            return true;
        }
        let n = per_day.entry(zone.date_of(*t).days()).or_default();
        *n += 1;
        *n <= NUDGE_CAP
    });

    let mut planned: Vec<Planned> = entries
        .iter()
        .map(|(i, t, _)| Planned { id: item_request_id(i.id), item: Some(i.id), fire_at: *t, body: item_body(i) })
        .collect();

    // The morning summary: Monday to Friday, when something is due that day.
    let today = zone.date_of(now);
    for offset in 0..=SUMMARY_DAYS {
        let day = Date::from_days(today.days() + offset);
        if day.weekday() >= 5 {
            continue;
        }
        let due_that_day = shown
            .iter()
            .filter(|i| notifiable(i))
            .filter(|i| i.due_at.is_some_and(|t| zone.date_of(t) == day))
            .count();
        if due_that_day == 0 {
            continue;
        }
        let at = zone.at(day, SUMMARY_MINUTE);
        if at <= now {
            continue;
        }
        let body = if due_that_day == 1 { "1 thing due today".to_string() } else { format!("{due_that_day} things due today") };
        planned.push(Planned {
            id: format!("summary:{}", day.key()),
            item: None,
            fire_at: out_of_quiet(zone, settings.quiet_hours, at),
            body,
        });
    }

    planned.sort_by(|a, b| (a.fire_at, &a.id).cmp(&(b.fire_at, &b.id)));
    planned.truncate(MAX_PENDING);
    planned
}

/// The item a notification click names. The payload holds the item id and nothing else, so anything with
/// another key, a non-integer or a non-positive id is refused.
pub fn item_from_payload(payload: &serde_json::Value) -> Option<i64> {
    let map = payload.as_object().filter(|m| m.len() == 1)?;
    map.get("item")?.as_i64().filter(|n| *n > 0)
}

/// Where the canvas opens for a clicked notification. The canvas reads `#item=ID` on load.
pub fn canvas_url_for_item(id: i64) -> String {
    format!("index.html#item={id}")
}
