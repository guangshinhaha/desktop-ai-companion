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
    /// An occurrence of a schedule the officer confirmed (#261): the item's rule is `assistant_schedule`.
    pub scheduled: bool,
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
    (item.owner == Owner::Me && matches!(item.kind, Kind::Todo | Kind::TaskDue)) || scheduled_run(item)
}

/// An occurrence of a schedule the officer confirmed (#261): the time is theirs, so quiet hours and the daily
/// cap on the assistant's own nudges leave it alone.
fn scheduled_run(item: &PlanItem) -> bool {
    item.owner == Owner::Assistant && item.scheduled
}

/// An update (#181) never notifies, however it is dated or snoozed: the feed is read, not chased.
fn notifiable(item: &PlanItem) -> bool {
    item.kind != Kind::Update && matches!(item.state, State::Open | State::Snoozed)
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

/// Live items split into groups by subject (TD 2B "one per task") and the items that stand alone.
fn grouped<'a>(live: &[&'a PlanItem]) -> (std::collections::BTreeMap<&'a str, Vec<&'a PlanItem>>, Vec<&'a PlanItem>) {
    let mut groups: std::collections::BTreeMap<&str, Vec<&PlanItem>> = std::collections::BTreeMap::new();
    let mut singles: Vec<&PlanItem> = Vec::new();
    for item in live {
        match group_of(item) {
            Some(subject) => groups.entry(subject).or_default().push(item),
            None => singles.push(item),
        }
    }
    (groups, singles)
}

/// The one member of a group that is shown; the rest only lend it a due time.
fn head_of<'a>(members: &[&'a PlanItem]) -> &'a PlanItem {
    members
        .iter()
        .min_by_key(|m| (rank(m.kind).unwrap_or(u8::MAX), m.due_at.unwrap_or(i64::MAX), m.id))
        .copied()
        .expect("a group has a member")
}

/// What the officer sees as separate things: one item per group, plus every item that stands alone.
fn shown(items: &[PlanItem]) -> Vec<&PlanItem> {
    let live: Vec<&PlanItem> = items.iter().filter(|i| notifiable(i)).collect();
    let (groups, singles) = grouped(&live);
    let mut out: Vec<&PlanItem> = groups.values().map(|m| head_of(m)).collect();
    out.extend(singles);
    out
}

/// What is due on `day`, one item per group. The morning summary counts this and the briefing lists it, so
/// the two cannot disagree on what is due.
pub fn due_on<'a>(items: &'a [PlanItem], zone: &dyn Zone, day: Date) -> Vec<&'a PlanItem> {
    shown(items).into_iter().filter(|i| i.due_at.is_some_and(|t| zone.date_of(t) == day)).collect()
}

/// What the briefing says when nothing is due.
pub const NOTHING_DUE: &str = "Nothing due today";

/// One line of the briefing: an item and why it is listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BriefingLine {
    pub item: i64,
    pub title: String,
    pub reason: String,
}

/// The morning briefing (#260): what is due today and what slipped, each with its reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Briefing {
    pub due_today: Vec<BriefingLine>,
    pub overdue: Vec<BriefingLine>,
}

impl Briefing {
    pub fn is_empty(&self) -> bool {
        self.due_today.is_empty() && self.overdue.is_empty()
    }
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn clock_text(minute: u32) -> String {
    let (h, m) = (minute / 60, minute % 60);
    let suffix = if h < 12 { "am" } else { "pm" };
    let h12 = if h % 12 == 0 { 12 } else { h % 12 };
    if m == 0 { format!("{h12}{suffix}") } else { format!("{h12}:{m:02}{suffix}") }
}

fn snooze_text(n: u32) -> Option<String> {
    match n {
        0 | 1 => None,
        2 => Some("snoozed twice".to_string()),
        n => Some(format!("snoozed {n} times")),
    }
}

/// The briefing for the day `now` falls on. Pure: `snoozes` is how many times each item was snoozed, read by
/// the store. An item due earlier today stays under "due today", so the count matches the morning summary.
pub fn briefing(items: &[PlanItem], snoozes: &std::collections::BTreeMap<i64, u32>, zone: &dyn Zone, now: i64) -> Briefing {
    let today = zone.date_of(now);
    let start = zone.at(today, 0);
    let line = |i: &PlanItem, when: String| {
        let reason = match snooze_text(snoozes.get(&i.id).copied().unwrap_or(0)) {
            Some(s) => format!("{when}, {s}"),
            None => when,
        };
        BriefingLine { item: i.id, title: i.title.trim().to_string(), reason }
    };
    let mut due: Vec<&PlanItem> = due_on(items, zone, today);
    due.sort_by_key(|i| (i.due_at, i.id));
    let due_today = due
        .iter()
        .map(|i| line(i, format!("due today {}", clock_text(minute_of(zone, i.due_at.unwrap_or(start)).1))))
        .collect();
    let mut late: Vec<&PlanItem> = shown(items).into_iter().filter(|i| i.due_at.is_some_and(|t| t < start)).collect();
    late.sort_by_key(|i| (i.due_at, i.id));
    let overdue = late
        .iter()
        .map(|i| {
            let d = zone.date_of(i.due_at.unwrap_or(start));
            line(i, format!("due {} {}", d.d, MONTHS[(d.m as usize - 1) % 12]))
        })
        .collect();
    Briefing { due_today, overdue }
}

/// What should be pending now, soonest first and at most [`MAX_PENDING`]. Order of work: item
/// notifications, quiet-hour moves, the daily cap, summaries, the cut.
pub fn plan(items: &[PlanItem], settings: &NotifySettings, zone: &dyn Zone, now: i64) -> Vec<Planned> {
    let live: Vec<&PlanItem> = items.iter().filter(|i| notifiable(i)).collect();
    let item_body = |i: &PlanItem| {
        if settings.hide_names {
            HIDDEN_BODY.to_string()
        } else if scheduled_run(i) {
            // No timer runs it: the officer opens the app, which is what starts it (decision 0023).
            format!("{}: open to run", i.title.trim())
        } else {
            i.title.trim().to_string()
        }
    };

    // One shown item per group; the rest of the group only lends it a due time.
    let (groups, singles) = grouped(&live);
    // (item, fire_at, set by officer)
    let mut entries: Vec<(&PlanItem, i64, bool)> = Vec::new();
    for members in groups.values() {
        let head = head_of(members);
        // A quiet member contributes no time, so a quiet item never hides a new due period.
        let best = members.iter().filter(|m| !m.quiet).filter_map(|m| own_time(m, now)).min_by_key(|(t, _)| *t);
        if let Some((t, officer)) = best {
            entries.push((head, t, officer));
        }
    }
    for item in &singles {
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
        let due_that_day = due_on(items, zone, day).len();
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

// MARK: reconcile

use crate::store::Store;
use crate::usage::{Event, Tally};
use std::sync::{Mutex, OnceLock};

/// A request the OS holds that has not fired yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub id: String,
    pub fire_at: i64,
    pub body: String,
}

/// The operating system's notification centre, as far as the app uses it. Errors are short reasons and
/// never carry item text.
pub trait Notifier: Send + Sync {
    /// `false` when there is no centre to talk to (tests, `cargo run`): reconcile then does nothing at all.
    fn active(&self) -> bool {
        true
    }
    fn pending(&self) -> Result<Vec<Pending>, String>;
    /// Identifiers of banners that fired and are still in Notification Centre.
    fn delivered(&self) -> Result<Vec<String>, String>;
    /// Adds the request, replacing one with the same id.
    fn add(&self, p: &Planned) -> Result<(), String>;
    fn remove_pending(&self, ids: &[String]);
    fn remove_delivered(&self, ids: &[String]);
}

/// Used when the process has no app bundle: touching the centre there crashes (decision 0010 point 1).
pub struct NoNotifier;

impl Notifier for NoNotifier {
    fn active(&self) -> bool {
        false
    }
    fn pending(&self) -> Result<Vec<Pending>, String> {
        Ok(Vec::new())
    }
    fn delivered(&self) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }
    fn add(&self, _: &Planned) -> Result<(), String> {
        Err("notifications are off".into())
    }
    fn remove_pending(&self, _: &[String]) {}
    fn remove_delivered(&self, _: &[String]) {}
}

static NOTIFIER: OnceLock<Box<dyn Notifier>> = OnceLock::new();
static NO_NOTIFIER: NoNotifier = NoNotifier;

/// Sets the app's notifier, once, at launch. A second call is ignored.
pub fn set_notifier(n: Box<dyn Notifier>) {
    let _ = NOTIFIER.set(n);
}

/// The notifier the app set at launch, or [`NoNotifier`].
pub fn notifier() -> &'static dyn Notifier {
    match NOTIFIER.get() {
        Some(n) => n.as_ref(),
        None => &NO_NOTIFIER,
    }
}

/// Requests this module manages. Anything else the centre holds (such as the `--probe` request) is left
/// alone.
fn managed(id: &str) -> bool {
    id.starts_with("item:") || id.starts_with("summary:")
}

/// One reconcile at a time in this process, so two events on two threads never interleave: without it a
/// run that planned an item before it was marked done could add its request after the run that removed it.
static RECONCILE: Mutex<()> = Mutex::new(());

/// Makes the OS hold exactly what [`plan`] says, and the ledger match. Safe to run again: a second run
/// with nothing changed does nothing. A crash between `add` and the ledger write is repaired by the next
/// run, which finds the request pending and writes its row.
pub fn reconcile(
    store: &mut Store,
    notifier: &dyn Notifier,
    zone: &dyn Zone,
    now: i64,
    tally: &Tally,
) -> Result<(), String> {
    if !notifier.active() {
        return Ok(());
    }
    let _one_at_a_time = RECONCILE.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let run = store.notify_plan(zone, now).map_err(|e| e.to_string())?;
    // The count is final once the ledger says so, whatever the OS calls below do.
    let result = apply(store, notifier, &run);
    tally.note_n(Event::ReminderDelivered, run.delivered);
    result
}

fn apply(store: &mut Store, notifier: &dyn Notifier, run: &crate::store::NotifyRun) -> Result<(), String> {
    let wanted = |p: &Pending| run.planned.iter().any(|w| w.id == p.id && w.fire_at == p.fire_at && w.body == p.body);
    let pending: Vec<Pending> = notifier.pending()?.into_iter().filter(|p| managed(&p.id)).collect();
    let stale: Vec<String> = pending.iter().filter(|p| !wanted(p)).map(|p| p.id.clone()).collect();
    if !stale.is_empty() {
        notifier.remove_pending(&stale);
    }
    let mut failed = None;
    for want in &run.planned {
        let held = pending.iter().any(|p| p.id == want.id && p.fire_at == want.fire_at && p.body == want.body);
        if !held {
            if let Err(e) = notifier.add(want) {
                failed = Some(e);
                break;
            }
        }
    }
    // The banners of closed items go; an open item's banner stays.
    if let Ok(delivered) = notifier.delivered() {
        let gone: Vec<String> = delivered
            .into_iter()
            .filter(|id| item_of_request_id(id).is_some_and(|item| run.closed.contains(&item)))
            .collect();
        if !gone.is_empty() {
            notifier.remove_delivered(&gone);
        }
    }
    // Record what the OS holds now, including what an earlier crashed run added.
    if let Ok(now_pending) = notifier.pending() {
        let held: Vec<Planned> = run
            .planned
            .iter()
            .filter(|w| now_pending.iter().any(|p| p.id == w.id && p.fire_at == w.fire_at && p.body == w.body))
            .cloned()
            .collect();
        store.notify_record(&held).map_err(|e| e.to_string())?;
    }
    match failed {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// What the rules pass calls after `task_due_pass`: the app's notifier, the local zone, the device's usage
/// log. Failures are dropped without text; the next event tries again.
pub fn reconcile_now(store: &mut Store, now: i64) {
    let n = notifier();
    if n.active() {
        let _ = reconcile(store, n, &crate::rules::LocalZone, now, &Tally::device());
    }
}

// MARK: a click

type Click = std::sync::Arc<dyn Fn(i64) + Send + Sync>;

static CLICK: Mutex<Option<Click>> = Mutex::new(None);
/// A click that arrived before the app could act on it (the app was launched by the click).
static WAITING: Mutex<Option<i64>> = Mutex::new(None);

fn locked<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A notification was clicked. It opens the item once the app has said how (`set_click_handler`); until then
/// the click waits.
pub fn clicked(item: i64) {
    let handler = locked(&CLICK).clone();
    match handler {
        Some(h) => h(item),
        None => *locked(&WAITING) = Some(item),
    }
}

/// Says what a click does, and does any click that came first.
pub fn set_click_handler(f: impl Fn(i64) + Send + Sync + 'static) {
    let handler: Click = std::sync::Arc::new(f);
    *locked(&CLICK) = Some(handler.clone());
    let waiting = locked(&WAITING).take();
    if let Some(item) = waiting {
        handler(item);
    }
}

// MARK: --notify-check

/// `companion-shell --notify-check [--probe | --probe-remove]`: what the OS says, through the real calls.
/// Prints the bundle id, the permission and the pending count. `--probe` adds a made-up request an hour
/// ahead and reads it back, checking its time and text, and leaves it pending. Returns the exit code.
#[cfg(target_os = "macos")]
pub fn notify_check(args: &[String]) -> i32 {
    use crate::notify_macos::{bundle_id, in_bundle, permission, SystemNotifier};
    if !in_bundle() {
        println!("no app bundle: notifications off");
        return 0;
    }
    println!("bundle {}", bundle_id().unwrap_or_else(|| "none".into()));
    match permission() {
        Ok(word) => println!("permission {word}"),
        Err(e) => {
            eprintln!("permission unknown: {e}");
            return 1;
        }
    }
    let centre = SystemNotifier;
    let mut code = 0;
    if args.iter().any(|a| a == "--probe-remove") {
        centre.remove_pending(&["probe:1".to_string()]);
    }
    if args.iter().any(|a| a == "--probe") {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
            + 3600;
        let want = Planned { id: "probe:1".into(), item: None, fire_at: at, body: "Made-up reminder".into() };
        let result = centre.add(&want).and_then(|()| centre.pending()).and_then(|held| {
            match held.iter().find(|p| p.id == "probe:1") {
                None => Err("the request was not held".to_string()),
                Some(p) if p.fire_at != at => Err(format!("the time differs by {} s", p.fire_at - at)),
                Some(p) if p.body != want.body => Err("the text differs".to_string()),
                Some(_) => Ok(()),
            }
        });
        match result {
            Ok(()) => println!("probe ok"),
            Err(e) => {
                println!("probe failed: {e}");
                code = 1;
            }
        }
    }
    match centre.pending() {
        Ok(held) => println!("pending {}", held.len()),
        Err(e) => {
            eprintln!("pending unknown: {e}");
            code = 1;
        }
    }
    code
}

#[cfg(not(target_os = "macos"))]
pub fn notify_check(_args: &[String]) -> i32 {
    println!("no app bundle: notifications off");
    0
}

/// `on`, `off`, `not asked`, or `no bundle` when the process is not an app bundle.
pub fn status() -> String {
    #[cfg(target_os = "macos")]
    {
        if !crate::notify_macos::in_bundle() {
            return "no bundle".into();
        }
        crate::notify_macos::permission().unwrap_or("not asked").to_string()
    }
    #[cfg(not(target_os = "macos"))]
    {
        "no bundle".into()
    }
}
