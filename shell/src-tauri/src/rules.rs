//! Reminder rules (#164, TD 2B). `task_due` is a pure function from a snapshot of the list and the
//! current time to the items that should exist. It reads no clock, does no I/O and takes no lock;
//! `Store::task_due_pass` reads the snapshot and writes the result in one transaction.
//! Item text is personal data: nothing here logs or returns it in an error.

use crate::store::{State, Store};
use serde_json::{json, Value};

/// A calendar date in the officer's local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    pub y: i32,
    pub m: u32,
    pub d: u32,
}

impl Date {
    /// Days since 1970-01-01 (Hinnant's `days_from_civil`).
    pub fn days(self) -> i64 {
        let y = i64::from(self.y) - i64::from(self.m <= 2);
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let mp = (i64::from(self.m) + 9) % 12;
        let doy = (153 * mp + 2) / 5 + i64::from(self.d) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// The date `days` days after 1970-01-01 (Hinnant's `civil_from_days`).
    pub fn from_days(days: i64) -> Date {
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        let y = yoe + era * 400 + i64::from(m <= 2);
        Date { y: y as i32, m, d }
    }

    /// Monday is 0, Sunday is 6.
    pub fn weekday(self) -> u32 {
        (self.days() + 3).rem_euclid(7) as u32
    }

    /// `YYYY-MM-DD`, the form used in dedupe keys and stored schedules.
    pub fn key(self) -> String {
        format!("{:04}-{:02}-{:02}", self.y, self.m, self.d)
    }

    /// `YYYY-MM-DD` read back, or None for anything that is not a real calendar date.
    pub fn parse(text: &str) -> Option<Date> {
        let mut parts = text.split('-');
        let y: i32 = parts.next()?.parse().ok()?;
        let m: u32 = parts.next()?.parse().ok()?;
        let d: u32 = parts.next()?.parse().ok()?;
        if parts.next().is_some() || !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
            return None;
        }
        Some(Date { y, m, d })
    }
}

fn is_leap(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// How local dates and times map to epoch seconds. The rule never reads the system zone itself.
pub trait Zone {
    /// The local date at epoch second `t`.
    fn date_of(&self, t: i64) -> Date;
    /// Epoch second of local `minute` (minutes after midnight) on `d`.
    fn at(&self, d: Date, minute: u32) -> i64;
}

/// The system's local zone, through `localtime_r` and `mktime`.
pub struct LocalZone;

impl Zone for LocalZone {
    fn date_of(&self, t: i64) -> Date {
        let t = t as libc::time_t;
        // SAFETY: `tm` is a plain struct of integers (and a pointer on some targets), zeroed is a valid
        // value; `localtime_r` fills it from `t` and does not keep either pointer.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        let filled = unsafe { libc::localtime_r(&t, &mut tm) };
        if filled.is_null() {
            return Date::from_days(t.div_euclid(86_400));
        }
        Date { y: tm.tm_year + 1900, m: (tm.tm_mon + 1) as u32, d: tm.tm_mday as u32 }
    }

    fn at(&self, d: Date, minute: u32) -> i64 {
        // SAFETY: as above; `mktime` reads and normalises the struct it is given.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = d.y - 1900;
        tm.tm_mon = d.m as i32 - 1;
        tm.tm_mday = d.d as i32;
        tm.tm_hour = (minute / 60) as i32;
        tm.tm_min = (minute % 60) as i32;
        tm.tm_isdst = -1;
        unsafe { libc::mktime(&mut tm) as i64 }
    }
}

/// A fixed offset from UTC, for tests.
pub struct FixedZone(pub i64);

impl Zone for FixedZone {
    fn date_of(&self, t: i64) -> Date {
        Date::from_days((t + self.0).div_euclid(86_400))
    }

    fn at(&self, d: Date, minute: u32) -> i64 {
        d.days() * 86_400 + i64::from(minute) * 60 - self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Every {
    Weekly,
    Monthly,
}

impl Every {
    pub fn as_str(self) -> &'static str {
        match self {
            Every::Weekly => "weekly",
            Every::Monthly => "monthly",
        }
    }

    pub fn parse(word: &str) -> Option<Every> {
        match word {
            "weekly" => Some(Every::Weekly),
            "monthly" => Some(Every::Monthly),
            _ => None,
        }
    }

    /// What an item says about itself.
    pub fn why(self) -> &'static str {
        match self {
            Every::Weekly => "Repeats every week",
            Every::Monthly => "Repeats every month",
        }
    }

    /// Why the source to-do closes when it becomes a series.
    pub fn now_repeats(self) -> &'static str {
        match self {
            Every::Weekly => "Now repeats every week",
            Every::Monthly => "Now repeats every month",
        }
    }
}

/// A series, as stored in `rule_state.schedule` (JSON). The title and classification live here because
/// the source to-do closes when the series starts and is purged later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Schedule {
    pub every: Every,
    pub anchor: Date,
    /// Minutes after local midnight.
    pub minute: u32,
    pub title: String,
    pub classification: String,
}

impl Schedule {
    pub fn to_json(&self) -> String {
        json!({
            "every": self.every.as_str(), "anchor": self.anchor.key(), "minute": self.minute,
            "title": self.title, "classification": self.classification,
        })
        .to_string()
    }

    /// `None` for anything this build does not read. The caller skips that series.
    pub fn from_json(text: &str) -> Option<Schedule> {
        let v: Value = serde_json::from_str(text).ok()?;
        let minute = u32::try_from(v["minute"].as_u64()?).ok().filter(|m| *m < 24 * 60)?;
        let title = v["title"].as_str()?.trim();
        if title.is_empty() {
            return None;
        }
        Some(Schedule {
            every: Every::parse(v["every"].as_str()?)?,
            anchor: Date::parse(v["anchor"].as_str()?)?,
            minute,
            title: title.to_string(),
            classification: v["classification"].as_str()?.to_string(),
        })
    }
}

/// The occurrence a series is on at local date `today`: the anchor if `today` is before it, otherwise
/// the latest occurrence on or before `today`. Weekly adds 7 days; monthly keeps the anchor's day of
/// the month, or the month's last day when it is shorter, so 31 Jan is 28 Feb and then 31 Mar.
pub fn current_occurrence(s: &Schedule, today: Date) -> Date {
    if today <= s.anchor {
        return s.anchor;
    }
    match s.every {
        Every::Weekly => Date::from_days(s.anchor.days() + (today.days() - s.anchor.days()).div_euclid(7) * 7),
        Every::Monthly => {
            let in_month = |months: i32| {
                let index = s.anchor.y * 12 + s.anchor.m as i32 - 1 + months;
                let (y, m) = (index.div_euclid(12), index.rem_euclid(12) as u32 + 1);
                Date { y, m, d: s.anchor.d.min(days_in_month(y, m)) }
            };
            let gap = (today.y * 12 + today.m as i32) - (s.anchor.y * 12 + s.anchor.m as i32);
            let this = in_month(gap);
            if this <= today { this } else { in_month(gap - 1) }
        }
    }
}

/// One series and whether it is muted.
#[derive(Debug, Clone)]
pub struct Series {
    /// `todo:42` for a series made from item 42.
    pub subject: String,
    pub schedule: Schedule,
    pub muted: bool,
}

/// A `task_due` item as it stands.
#[derive(Debug, Clone)]
pub struct Existing {
    pub id: i64,
    pub subject: String,
    pub state: State,
    pub due_at: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub series: Vec<Series>,
    pub items: Vec<Existing>,
}

/// The item a series should have for its current period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub subject: String,
    pub key: String,
    pub title: String,
    pub why: &'static str,
    pub classification: String,
    pub due_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Desired {
    /// Items to write once per key.
    pub upserts: Vec<Wanted>,
    /// Open or snoozed items from an earlier period, to move to `expired`.
    pub expire: Vec<i64>,
}

/// TD 2B `task_due`: one item per period for each series that is not muted. After a missed stretch only
/// the current period gets an item, and the older open one expires. The key is the series and the
/// period's date, never `now`, so running it again in the same period changes nothing.
pub fn task_due(snapshot: &Snapshot, zone: &dyn Zone, now: i64) -> Desired {
    let today = zone.date_of(now);
    let mut desired = Desired::default();
    for series in snapshot.series.iter().filter(|s| !s.muted) {
        let current = current_occurrence(&series.schedule, today);
        desired.upserts.push(Wanted {
            subject: series.subject.clone(),
            key: format!("due:{}:{}", series.subject, current.key()),
            title: series.schedule.title.clone(),
            why: series.schedule.every.why(),
            classification: series.schedule.classification.clone(),
            due_at: zone.at(current, series.schedule.minute),
        });
        for item in snapshot.items.iter().filter(|i| i.subject == series.subject) {
            let open = matches!(item.state, State::Open | State::Snoozed);
            if open && item.due_at.is_some_and(|t| zone.date_of(t) < current) {
                desired.expire.push(item.id);
            }
        }
    }
    desired
}

/// Every event that can change what is due calls this: launch, wake, the canvas opening, an item
/// change, a run end, a list-run row and a task saved. It opens the store, runs the pass and drops
/// any failure without logging item text; the next event tries again.
pub fn run_now() {
    let Some(path) = crate::store::default_path() else { return };
    let Ok(mut store) = Store::open(&path, &crate::store::app_key()) else { return };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    pass(&mut store, now);
}

/// What one event runs, on an open store. Split from `run_now` so a test can run it on a throwaway store:
/// the feed's 14-day expiry (#181) rides on this pass.
pub fn pass(store: &mut Store, now: i64) {
    let _ = store.task_due_pass(&LocalZone, now);
    let _ = store.idea_pass(now);
    let _ = store.expire_updates(now);
    // Scheduled assistant runs (#261): keeps each next occurrence's reminder in place, and claims and starts the
    // one that is due, if something is installed to make its draft. No timer: this is an event.
    #[cfg(feature = "prototype")]
    crate::scheduled::tick(store, &LocalZone, now);
    crate::notify::reconcile_now(store, now);
}
