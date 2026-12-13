//! The notification planner (#166, TD 2B and 2C). Pure: made-up items, a fixed zone (Singapore, UTC+8)
//! and a fake clock.

use companion_shell::notify::*;
use companion_shell::rules::{Date, FixedZone, Zone};
use companion_shell::store::{Kind, Owner, State};

const ZONE: FixedZone = FixedZone(8 * 3600);

/// Local `hour:minute` on 2026-12-`day`. 7 Dec 2026 is a Monday.
fn at(day: u32, hour: u32, minute: u32) -> i64 {
    ZONE.at(Date { y: 2026, m: 12, d: day }, hour * 60 + minute)
}

fn todo(id: i64, title: &str, due: Option<i64>) -> PlanItem {
    PlanItem {
        id,
        kind: Kind::Todo,
        state: State::Open,
        owner: Owner::Me,
        subject: None,
        title: title.into(),
        due_at: due,
        snooze_until: None,
        quiet: false,
        scheduled: false,
    }
}

/// An item the assistant chose a time for.
fn nudge(id: i64, due: i64) -> PlanItem {
    PlanItem { kind: Kind::FollowUp, owner: Owner::Assistant, ..todo(id, "Reply to the made-up note", Some(due)) }
}

fn run(items: &[PlanItem], now: i64) -> Vec<Planned> {
    plan(items, &NotifySettings::default(), &ZONE, now)
}

fn ids(planned: &[Planned]) -> Vec<String> {
    planned.iter().map(|p| p.id.clone()).collect()
}

#[test]
fn an_open_item_fires_at_its_due_time_with_its_title() {
    let p = run(&[todo(1, "Water the plants", Some(at(8, 14, 30)))], at(7, 8, 0));
    let item = p.iter().find(|p| p.id == "item:1").unwrap();
    assert_eq!((item.fire_at, item.body.as_str(), item.item), (at(8, 14, 30), "Water the plants", Some(1)));
}

#[test]
fn summary_weekday_only() {
    let now = at(7, 8, 0);
    let sat = run(&[todo(1, "Water the plants", Some(at(12, 10, 0)))], now);
    assert!(sat.iter().all(|p| !p.id.starts_with("summary:")), "{:?}", ids(&sat));
    let fri = run(&[todo(1, "Water the plants", Some(at(11, 10, 0)))], now);
    let summary = fri.iter().find(|p| p.id == "summary:2026-12-11").expect("a Friday summary");
    assert_eq!((summary.fire_at, summary.item, summary.body.as_str()), (at(11, 9, 0), None, "1 thing due today"));
}

#[test]
fn summary_counts_items_due_that_day() {
    let items = [
        todo(1, "One", Some(at(9, 10, 0))),
        todo(2, "Two", Some(at(9, 15, 0))),
        todo(3, "Three", Some(at(9, 23, 59))),
        todo(4, "Another day", Some(at(10, 10, 0))),
    ];
    let p = run(&items, at(7, 8, 0));
    let nine = p.iter().find(|p| p.id == "summary:2026-12-09").unwrap();
    assert_eq!(nine.body, "3 things due today");
    let ten = p.iter().find(|p| p.id == "summary:2026-12-10").unwrap();
    assert_eq!(ten.body, "1 thing due today");
}

#[test]
fn summary_skipped_once_past() {
    let items = [todo(1, "Water the plants", Some(at(7, 17, 0)))];
    assert!(run(&items, at(7, 8, 59)).iter().any(|p| p.id == "summary:2026-12-07"));
    assert!(run(&items, at(7, 9, 0)).iter().all(|p| !p.id.starts_with("summary:")));
}

#[test]
fn summary_covers_fourteen_days_and_no_more() {
    let now = at(7, 8, 0);
    let p = run(&[todo(1, "Near", Some(at(21, 10, 0))), todo(2, "Far", Some(at(22, 10, 0)))], now);
    assert!(p.iter().any(|p| p.id == "summary:2026-12-21"));
    assert!(p.iter().all(|p| p.id != "summary:2026-12-22"));
}

#[test]
fn summary_is_moved_out_of_quiet_hours() {
    let settings = NotifySettings { hide_names: false, quiet_hours: Some(QuietHours { start: 8 * 60, end: 10 * 60 }) };
    let p = plan(&[todo(1, "Water the plants", Some(at(9, 13, 0)))], &settings, &ZONE, at(7, 8, 0));
    let s = p.iter().find(|p| p.id == "summary:2026-12-09").unwrap();
    assert_eq!(s.fire_at, at(9, 10, 0));
}

#[test]
fn cap_keeps_two_earliest_assistant_nudges() {
    let items = [nudge(1, at(9, 15, 0)), nudge(2, at(9, 10, 0)), nudge(3, at(9, 12, 0)), nudge(4, at(10, 10, 0))];
    let p = run(&items, at(7, 8, 0));
    let nudges: Vec<&str> = p.iter().filter(|p| p.item.is_some()).map(|p| p.id.as_str()).collect();
    assert_eq!(nudges, ["item:2", "item:3", "item:4"], "the 15:00 one is over the cap and stays in the list only");
}

#[test]
fn officer_times_ignore_cap() {
    let items: Vec<PlanItem> = (1..=5).map(|i| todo(i, "Water the plants", Some(at(9, 10 + i as u32, 0)))).collect();
    let p = run(&items, at(7, 8, 0));
    assert_eq!(p.iter().filter(|p| p.item.is_some()).count(), 5);
}

#[test]
fn officer_times_do_not_use_up_the_cap() {
    let mut items: Vec<PlanItem> = (1..=3).map(|i| todo(i, "Mine", Some(at(9, 10 + i as u32, 0)))).collect();
    items.push(nudge(10, at(9, 16, 0)));
    items.push(nudge(11, at(9, 17, 0)));
    let p = run(&items, at(7, 8, 0));
    assert_eq!(p.iter().filter(|p| p.item.is_some()).count(), 5);
}

#[test]
fn quiet_hours_move_assistant_time() {
    // 23:00 on Tuesday 8 Dec moves to 08:00 on Wednesday 9 Dec; 02:00 moves to 08:00 the same day.
    let p = run(&[nudge(1, at(8, 23, 0)), nudge(2, at(10, 2, 0))], at(7, 8, 0));
    assert_eq!(p.iter().find(|p| p.id == "item:1").unwrap().fire_at, at(9, 8, 0));
    assert_eq!(p.iter().find(|p| p.id == "item:2").unwrap().fire_at, at(10, 8, 0));
}

#[test]
fn quiet_hours_keep_officer_time() {
    let p = run(&[todo(1, "Water the plants", Some(at(8, 23, 0)))], at(7, 8, 0));
    assert_eq!(p.iter().find(|p| p.id == "item:1").unwrap().fire_at, at(8, 23, 0));
}

#[test]
fn a_time_from_now_fires_at_that_second_even_in_quiet_hours() {
    // "remind me to test in 2 minutes" at 23:30 (#288): a whole-second due 120 s ahead, set by the officer.
    let now = at(7, 23, 30) + 17;
    let p = run(&[todo(1, "test", Some(now + 120))], now);
    let item = p.iter().find(|p| p.id == "item:1").expect("planned");
    assert_eq!((item.fire_at, item.body.as_str()), (now + 120, "test"));
}

#[test]
fn quiet_hours_can_be_turned_off() {
    let settings = NotifySettings { hide_names: false, quiet_hours: None };
    let p = plan(&[nudge(1, at(8, 23, 0))], &settings, &ZONE, at(7, 8, 0));
    assert_eq!(p.iter().find(|p| p.id == "item:1").unwrap().fire_at, at(8, 23, 0));
}

#[test]
fn never_plans_past_time() {
    let now = at(8, 12, 0);
    let items = [
        todo(1, "Past", Some(at(8, 11, 0))),
        todo(2, "Now", Some(now)),
        todo(3, "Overdue yesterday", Some(at(7, 9, 0))),
        todo(4, "Later", Some(now + 1)),
    ];
    let p = run(&items, now);
    assert_eq!(p.iter().filter(|p| p.item.is_some()).map(|p| p.id.as_str()).collect::<Vec<_>>(), ["item:4"]);
    assert!(p.iter().all(|p| p.fire_at > now));
}

#[test]
fn snoozed_fires_at_its_wake_time() {
    let item = PlanItem { state: State::Snoozed, snooze_until: Some(at(8, 9, 0)), ..todo(1, "Water", Some(at(9, 9, 0))) };
    let p = run(&[item], at(7, 12, 0));
    assert_eq!(p.iter().find(|p| p.id == "item:1").unwrap().fire_at, at(8, 9, 0));
}

#[test]
fn snoozed_falls_back_to_due_time() {
    // Snoozed until Monday 09:00, due Wednesday 09:00, now Tuesday.
    let item = PlanItem { state: State::Snoozed, snooze_until: Some(at(7, 9, 0)), ..todo(1, "Water", Some(at(9, 9, 0))) };
    let p = run(&[item], at(8, 10, 0));
    assert_eq!(p.iter().find(|p| p.id == "item:1").unwrap().fire_at, at(9, 9, 0));
}

#[test]
fn keeps_soonest_64() {
    let items: Vec<PlanItem> = (1..=70).map(|i| todo(i, "Made-up item", Some(at(8, 10, 0) + i * 3600))).collect();
    let p = run(&items, at(7, 8, 0));
    assert_eq!(p.len(), MAX_PENDING);
    assert!(p.windows(2).all(|w| w[0].fire_at <= w[1].fire_at));
    // Item 70 is the latest, and a summary comes before several items, so the cut is by time.
    assert!(p.iter().all(|p| p.id != "item:70"));
    assert!(p.iter().any(|p| p.id == "item:1"));
}

#[test]
fn proposed_item_not_planned() {
    let proposed = PlanItem { state: State::Proposed, ..todo(1, "Maybe", Some(at(9, 10, 0))) };
    let p = run(&[proposed, todo(2, "Real", Some(at(9, 11, 0)))], at(7, 8, 0));
    assert_eq!(ids(&p), ["summary:2026-12-09", "item:2"]);
    let summary = p.iter().find(|p| p.id == "summary:2026-12-09").unwrap();
    assert_eq!(summary.body, "1 thing due today", "a proposal adds nothing to a count");
}

#[test]
fn closed_items_are_not_planned() {
    let items: Vec<PlanItem> = [State::Done, State::Dismissed, State::Expired]
        .into_iter()
        .enumerate()
        .map(|(n, state)| PlanItem { state, ..todo(n as i64 + 1, "Closed", Some(at(9, 10, 0))) })
        .collect();
    assert!(run(&items, at(7, 8, 0)).is_empty());
}

fn group_item(id: i64, kind: Kind, due: Option<i64>) -> PlanItem {
    PlanItem { kind, owner: Owner::Me, subject: Some("task:made-up".into()), ..todo(id, "Run the made-up task", due) }
}

#[test]
fn quiet_item_keeps_due_period() {
    // A quiet `unfinished` item and a `task_due` item due tomorrow 09:00, one subject: one request, under
    // the `unfinished` item's id, at the `task_due` time.
    let quiet = PlanItem { quiet: true, ..group_item(1, Kind::Unfinished, Some(at(7, 20, 0))) };
    let due = group_item(2, Kind::TaskDue, Some(at(8, 9, 0)));
    let p = run(&[quiet, due], at(7, 12, 0));
    let items: Vec<&Planned> = p.iter().filter(|p| p.item.is_some()).collect();
    assert_eq!(items.len(), 1);
    assert_eq!((items[0].id.as_str(), items[0].fire_at), ("item:1", at(8, 9, 0)));
}

#[test]
fn one_per_task_shows_the_highest_rank_with_the_earliest_future_time() {
    let items = [
        group_item(3, Kind::TaskDue, Some(at(8, 9, 0))),
        group_item(2, Kind::NeedsCheck, Some(at(9, 9, 0))),
        group_item(1, Kind::Unfinished, Some(at(10, 9, 0))),
    ];
    let p = run(&items, at(7, 12, 0));
    let shown: Vec<&Planned> = p.iter().filter(|p| p.item.is_some()).collect();
    assert_eq!(shown.len(), 1);
    assert_eq!((shown[0].id.as_str(), shown[0].fire_at), ("item:1", at(8, 9, 0)));
    // Ties inside a rank go to the earliest due time, then the lowest id.
    let tie = [group_item(5, Kind::TaskDue, Some(at(9, 9, 0))), group_item(4, Kind::TaskDue, Some(at(9, 9, 0)))];
    let p = run(&tie, at(7, 12, 0));
    assert_eq!(p.iter().filter(|p| p.item.is_some()).map(|p| p.id.as_str()).collect::<Vec<_>>(), ["item:4"]);
}

#[test]
fn a_fully_quiet_group_plans_nothing() {
    let quiet = PlanItem { quiet: true, ..group_item(1, Kind::Unfinished, Some(at(8, 9, 0))) };
    assert!(run(&[quiet], at(7, 12, 0)).iter().all(|p| p.item.is_none()));
}

#[test]
fn hide_names_body() {
    let settings = NotifySettings { hide_names: true, ..NotifySettings::default() };
    let items = [todo(1, "Aisha's made-up appraisal", Some(at(9, 10, 0))), todo(2, "Second", Some(at(9, 11, 0)))];
    let p = plan(&items, &settings, &ZONE, at(7, 8, 0));
    for n in p.iter().filter(|p| p.item.is_some()) {
        assert_eq!(n.body, "1 thing due");
    }
    assert_eq!(p.iter().find(|p| p.id == "summary:2026-12-09").unwrap().body, "2 things due today");
    assert!(p.iter().all(|p| !p.body.contains("Aisha")));
}

#[test]
fn plan_is_stable_and_never_returns_text_in_ids() {
    let items = [todo(1, "Secret made-up title", Some(at(9, 10, 0)))];
    let (a, b) = (run(&items, at(7, 8, 0)), run(&items, at(7, 8, 0)));
    assert_eq!(a, b);
    assert!(a.iter().all(|p| !p.id.contains("Secret")));
}

#[test]
fn click_payload_is_item_id() {
    use serde_json::json;
    assert_eq!(item_from_payload(&json!({ "item": 42 })), Some(42));
    for bad in [json!({}), json!({ "item": "42" }), json!({ "item": 4.5 }), json!({ "item": 0 }), json!({ "item": -3 }),
        json!({ "item": 42, "body": "text" }), json!({ "other": 42 }), json!(42), json!(null)] {
        assert_eq!(item_from_payload(&bad), None, "{bad}");
    }
    assert_eq!(item_of_request_id(&item_request_id(42)), Some(42));
    assert_eq!(item_of_request_id("summary:2026-12-09"), None);
    assert_eq!(item_of_request_id("item:x"), None);
}

#[test]
fn canvas_url_for_item() {
    assert_eq!(companion_shell::notify::canvas_url_for_item(42), "index.html#item=42");
}

// MARK: the morning briefing (#260)

use std::collections::BTreeMap;

fn brief(items: &[PlanItem], snoozes: &[(i64, u32)], now: i64) -> Briefing {
    briefing(items, &snoozes.iter().copied().collect::<BTreeMap<_, _>>(), &ZONE, now)
}

fn reasons(lines: &[BriefingLine]) -> Vec<(String, String)> {
    lines.iter().map(|l| (l.title.clone(), l.reason.clone())).collect()
}

#[test]
fn the_briefing_lists_due_and_overdue_items_each_with_its_reason() {
    let items = [
        todo(1, "Send the made-up report", Some(at(9, 15, 0))),
        todo(2, "Book the made-up room", Some(at(9, 9, 30))),
        todo(3, "Renew the made-up pass", Some(at(8, 8, 0))),
        todo(4, "Called back twice", Some(at(9, 12, 0))),
        todo(5, "Next week", Some(at(16, 12, 0))),
        todo(6, "No date", None),
    ];
    let b = brief(&items, &[(4, 2), (3, 3), (1, 1)], at(9, 8, 0));
    assert_eq!(
        reasons(&b.due_today),
        [
            ("Book the made-up room".to_string(), "due today 9:30am".to_string()),
            ("Called back twice".to_string(), "due today 12pm, snoozed twice".to_string()),
            ("Send the made-up report".to_string(), "due today 3pm".to_string()),
        ]
    );
    assert_eq!(reasons(&b.overdue), [("Renew the made-up pass".to_string(), "due 8 Dec, snoozed 3 times".to_string())]);
}

#[test]
fn an_item_due_earlier_today_stays_under_due_today() {
    let b = brief(&[todo(1, "Already past", Some(at(9, 7, 0)))], &[], at(9, 8, 0));
    assert_eq!(b.due_today.len(), 1);
    assert!(b.overdue.is_empty());
}

#[test]
fn done_snoozed_proposed_and_closed_items_follow_the_planner() {
    let snoozed = PlanItem { state: State::Snoozed, snooze_until: Some(at(10, 9, 0)), ..todo(1, "Snoozed", Some(at(9, 14, 0))) };
    let proposed = PlanItem { state: State::Proposed, ..todo(2, "Proposed", Some(at(9, 14, 0))) };
    let done = PlanItem { state: State::Done, ..todo(3, "Done", Some(at(9, 14, 0))) };
    let b = brief(&[snoozed, proposed, done], &[], at(9, 8, 0));
    assert_eq!(b.due_today.iter().map(|l| l.item).collect::<Vec<_>>(), [1]);
}

#[test]
fn an_empty_day_is_exactly_nothing_due_today() {
    let b = brief(&[todo(1, "Later", Some(at(10, 9, 0))), todo(2, "No date", None)], &[], at(9, 8, 0));
    assert!(b.is_empty());
    assert_eq!(NOTHING_DUE, "Nothing due today");
}

/// The summary body the planner would send for `day`, as the count it states.
fn summary_count(items: &[PlanItem], day: u32, now: i64) -> usize {
    let p = run(items, now);
    match p.iter().find(|p| p.id == format!("summary:2026-12-{day:02}")) {
        None => 0,
        Some(s) if s.body == "1 thing due today" => 1,
        Some(s) => s.body.split(' ').next().unwrap().parse().unwrap(),
    }
}

#[test]
fn the_briefing_and_the_morning_summary_never_disagree_on_what_is_due() {
    // A made-up generator, fixed seed, so a failure repeats. Mixes singles with grouped subjects.
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move |n: u64| {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 33) % n
    };
    for round in 0..200 {
        let count = next(9) as i64;
        let items: Vec<PlanItem> = (1..=count)
            .map(|id| {
                let due = match next(4) {
                    0 => None,
                    _ => Some(at(7 + next(5) as u32, next(24) as u32, next(60) as u32)),
                };
                match next(3) {
                    0 => group_item(id, [Kind::Unfinished, Kind::NeedsCheck, Kind::TaskDue][next(3) as usize], due),
                    _ => todo(id, "Made-up item", due),
                }
            })
            .collect();
        // Monday to Friday, before the 09:00 summary, so the planner has a summary to compare.
        let day = 7 + next(5) as u32;
        let now = at(day, 6, 0);
        let b = brief(&items, &[], now);
        assert_eq!(b.due_today.len(), summary_count(&items, day, now), "round {round}: {items:?}");
    }
}

#[test]
fn the_briefing_code_reaches_no_model_no_network_and_no_timer() {
    // The functions are pure (above) and the store method reads rows. Pin that nothing else gets in.
    let notify = include_str!("../src/notify.rs");
    let store = include_str!("../src/store/notify.rs");
    let span = |src: &'static str, from: &str, to: &str| -> &'static str {
        let a = src.find(from).expect(from);
        &src[a..a + src[a..].find(to).expect(to)]
    };
    let spans = [
        span(notify, "/// What the briefing says when nothing is due.", "/// What should be pending now"),
        span(store, "pub fn briefing_take", "/// One write transaction: counts"),
    ];
    for src in spans {
        assert!(src.contains("fn briefing"), "the span moved; fix this test");
        for banned in ["chat::", "model", "ureq", "reqwest", "TcpStream", "thread", "sleep", "Instant", "SystemTime", "interval", "now_secs"] {
            assert!(!src.contains(banned), "the briefing code mentions {banned}");
        }
    }
}

// ---- An update never notifies (#181) ----

fn update(id: i64, state: State) -> PlanItem {
    PlanItem { kind: Kind::Update, state, ..todo(id, "A made-up article", Some(at(8, 14, 30))) }
}

#[test]
fn an_open_due_update_plans_nothing() {
    let p = run(&[update(1, State::Open)], at(7, 8, 0));
    assert!(p.iter().all(|p| p.item != Some(1)), "{:?}", ids(&p));
}

#[test]
fn a_snoozed_update_plans_nothing() {
    // `own_time` alone would give a snoozed item its wake-up time.
    let item = PlanItem { snooze_until: Some(at(9, 9, 0)), ..update(1, State::Snoozed) };
    let p = run(&[item], at(7, 8, 0));
    assert!(p.iter().all(|p| p.item != Some(1)), "{:?}", ids(&p));
}

#[test]
fn an_update_is_not_counted_in_the_morning_summary() {
    let p = run(&[update(1, State::Open)], at(7, 8, 0));
    assert!(p.iter().all(|p| !p.id.starts_with("summary:")), "{:?}", ids(&p));
}
