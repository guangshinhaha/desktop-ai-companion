//! Scheduled assistant runs (#261, decision 0023): the pure part. A schedule the officer confirmed is a
//! standing instruction, so a run it makes counts as the officer starting the task. These functions read no
//! clock, do no I/O and start no timer: they say which occurrence of a schedule is due at a given time, and
//! which comes next (so a reminder can be held for it, decision 0010). The store side is `store/schedules.rs`.

use crate::rules::{current_occurrence, Date, Every, Schedule, Zone};

/// A run more than this long after its time is marked late (the Mac was asleep, or the app was closed).
pub const GRACE_SECS: i64 = 600;

pub const WEEKDAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

/// When a schedule recurs. `from_at` is when it was confirmed or last resumed: an occurrence before it never
/// runs, so setting "every Monday 8am" on a Tuesday does not run at once, and a pause skips what it covered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recurrence {
    pub every: Every,
    pub anchor: Date,
    /// Minutes after local midnight.
    pub minute: u32,
    pub from_at: i64,
}

/// One occurrence: its local date and the epoch second it falls at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Occurrence {
    pub date: Date,
    pub at: i64,
}

fn series(r: &Recurrence) -> Schedule {
    Schedule { every: r.every, anchor: r.anchor, minute: r.minute, title: String::new(), classification: String::new() }
}

/// The latest occurrence at or before `now` that is not before `from_at`, or None. Only the latest: after a
/// stretch asleep, one run is due, not one per missed time.
pub fn latest_due(r: &Recurrence, zone: &dyn Zone, now: i64) -> Option<Occurrence> {
    let s = series(r);
    let mut date = current_occurrence(&s, zone.date_of(now));
    let mut at = zone.at(date, r.minute);
    if at > now {
        // Today's time has not come yet, or the first occurrence is still ahead: the one before it, if any.
        if date <= r.anchor {
            return None;
        }
        date = current_occurrence(&s, Date::from_days(date.days() - 1));
        at = zone.at(date, r.minute);
    }
    (date >= r.anchor && at >= r.from_at && at <= now).then_some(Occurrence { date, at })
}

/// The first occurrence after `now` that is not before `from_at`. Looks ahead a bounded number of
/// occurrences, so a bad row cannot loop for ever.
pub fn next_after(r: &Recurrence, zone: &dyn Zone, now: i64) -> Option<Occurrence> {
    let s = series(r);
    let mut date = current_occurrence(&s, zone.date_of(now));
    for _ in 0..120 {
        let at = zone.at(date, r.minute);
        if date >= r.anchor && at > now && at >= r.from_at {
            return Some(Occurrence { date, at });
        }
        // The next occurrence is the first later date the series lands on.
        date = (1..=31).map(|k| Date::from_days(date.days() + k)).find(|c| current_occurrence(&s, *c) == *c)?;
    }
    None
}

/// The first date after `now` that falls on `weekday` (Monday is 0) with its time still ahead. The anchor of a
/// new weekly schedule.
pub fn first_anchor(weekday: u32, minute: u32, zone: &dyn Zone, now: i64) -> Option<Date> {
    let today = zone.date_of(now);
    (0..8).map(|k| Date::from_days(today.days() + k)).find(|d| d.weekday() == weekday && zone.at(*d, minute) > now)
}

/// "8am", "8:30pm", "12am".
pub fn clock(minute: u32) -> String {
    let (h, m) = (minute / 60, minute % 60);
    let suffix = if h < 12 { "am" } else { "pm" };
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    if m == 0 { format!("{h12}{suffix}") } else { format!("{h12}:{m:02}{suffix}") }
}

/// What the schedule says about itself, for Settings and an item's reason: "Every Monday at 8am".
pub fn describe(every: Every, anchor: Date, minute: u32) -> String {
    match every {
        Every::Weekly => format!("Every {} at {}", WEEKDAYS[anchor.weekday() as usize], clock(minute)),
        Every::Monthly => format!("Every month on day {} at {}", anchor.d, clock(minute)),
    }
}
