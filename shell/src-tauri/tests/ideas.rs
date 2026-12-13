//! Idea cards from rules (#182, TD 2D). Made-up titles and a fake clock.

use companion_shell::ideas::{idea_repeat, key_for, Existing, Snapshot, Typed};
use companion_shell::rules::{Every, FixedZone};
use companion_shell::store::*;
use companion_shell::today::{act, add_todo};
use std::path::PathBuf;

const ZONE: FixedZone = FixedZone(8 * 3600);
const DAY: i64 = 86_400;
const NOW: i64 = 1_800_000_000;

fn typed(id: i64, title: &str, state: State, created_at: i64) -> Typed {
    Typed { id, title: title.into(), state, created_at, classification: "unknown".into() }
}

fn three(title: &str, first_id: i64, at: i64) -> Vec<Typed> {
    (0..3).map(|n| typed(first_id + n, title, State::Open, at + n)).collect()
}

fn snap(typed: Vec<Typed>) -> Snapshot {
    Snapshot { typed, ..Snapshot::default() }
}

// MARK: the pure rule

#[test]
fn rule_three_spellings_of_one_title_give_one_idea() {
    let s = snap(vec![
        typed(1, "Send Return", State::Open, NOW - 3 * DAY),
        typed(2, "send  return", State::Open, NOW - 2 * DAY),
        typed(3, " send return ", State::Open, NOW - DAY),
    ]);
    let d = idea_repeat(&s, NOW);
    assert_eq!(d.upserts.len(), 1);
    let w = &d.upserts[0];
    assert_eq!(w.key, key_for("send return"));
    assert_eq!(w.target, 3, "the latest to-do is the one a schedule is made from");
    assert_eq!(w.why, "You've added this 3 times");
}

#[test]
fn rule_two_times_gives_none() {
    let s = snap(vec![typed(1, "Send Return", State::Open, NOW - DAY), typed(2, "send return", State::Open, NOW)]);
    assert_eq!(idea_repeat(&s, NOW).upserts.len(), 0);
}

#[test]
fn rule_done_and_dismissed_to_dos_still_count_but_one_must_be_open_to_schedule() {
    let s = snap(vec![
        typed(1, "Send Return", State::Done, NOW - 3 * DAY),
        typed(2, "Send Return", State::Dismissed, NOW - 2 * DAY),
        typed(3, "Send Return", State::Open, NOW - DAY),
    ]);
    assert_eq!(idea_repeat(&s, NOW).upserts[0].target, 3);
    let none_open = snap(vec![
        typed(1, "Send Return", State::Done, NOW - 3 * DAY),
        typed(2, "Send Return", State::Done, NOW - 2 * DAY),
        typed(3, "Send Return", State::Done, NOW - DAY),
    ]);
    assert!(idea_repeat(&none_open, NOW).upserts.is_empty(), "nothing open to make repeat");
}

#[test]
fn rule_a_title_typed_over_ninety_days_ago_does_not_count() {
    let s = snap(vec![
        typed(1, "Send Return", State::Done, NOW - 91 * DAY),
        typed(2, "Send Return", State::Open, NOW - DAY),
        typed(3, "Send Return", State::Open, NOW),
    ]);
    assert!(idea_repeat(&s, NOW).upserts.is_empty());
}

#[test]
fn rule_the_cap_is_three_open_ideas_and_the_oldest_title_goes_first() {
    let mut s = snap([three("Dd", 10, NOW - 40 * DAY), three("Bb", 20, NOW - 20 * DAY), three("Cc", 30, NOW - 30 * DAY), three("Aa", 40, NOW - 10 * DAY)].concat());
    let d = idea_repeat(&s, NOW);
    let keys: Vec<_> = d.upserts.iter().map(|w| w.key.clone()).collect();
    assert_eq!(keys, vec![key_for("dd"), key_for("cc"), key_for("bb")], "three of four, oldest first");
    // With one already open, only two new ones fit.
    s.ideas.push(Existing { id: 99, key: key_for("aa"), state: State::Proposed, purged: false });
    let keys: Vec<_> = idea_repeat(&s, NOW).upserts.iter().map(|w| w.key.clone()).collect();
    assert_eq!(keys.len(), 3, "the open one is refreshed and two new fit");
    assert!(keys.contains(&key_for("aa")) && keys.contains(&key_for("dd")) && keys.contains(&key_for("cc")));
}

#[test]
fn rule_three_open_ideas_leave_no_room_for_a_fourth() {
    let mut s = snap([three("Aa", 10, NOW - 40 * DAY), three("Bb", 20, NOW - 30 * DAY), three("Cc", 30, NOW - 20 * DAY), three("Dd", 40, NOW - 10 * DAY)].concat());
    for (n, t) in ["aa", "bb", "cc"].iter().enumerate() {
        s.ideas.push(Existing { id: 100 + n as i64, key: key_for(t), state: State::Proposed, purged: false });
    }
    let keys: Vec<_> = idea_repeat(&s, NOW).upserts.iter().map(|w| w.key.clone()).collect();
    assert!(!keys.contains(&key_for("dd")), "a fourth candidate gets no card while three are open");
    assert_eq!(keys.len(), 3);
}

#[test]
fn rule_a_dismissed_idea_stays_dismissed() {
    let mut s = snap(three("Aa", 10, NOW - 5 * DAY));
    for state in [State::Dismissed, State::Done] {
        s.ideas = vec![Existing { id: 1, key: key_for("aa"), state, purged: false }];
        assert!(idea_repeat(&s, NOW).upserts.is_empty(), "{state:?}");
    }
}

#[test]
fn rule_an_expired_idea_is_not_a_decline_and_comes_back_unless_purged() {
    let mut s = snap(three("Aa", 10, NOW - 5 * DAY));
    s.ideas = vec![Existing { id: 1, key: key_for("aa"), state: State::Expired, purged: false }];
    let d = idea_repeat(&s, NOW);
    assert_eq!(d.upserts.len(), 1);
    assert_eq!(d.reopen, vec![1]);
    s.ideas[0].purged = true;
    assert!(idea_repeat(&s, NOW).upserts.is_empty(), "a purged row has no text to offer");
}

#[test]
fn rule_more_than_three_live_ideas_expire_the_newest_titles() {
    let mut s = snap([("Aa", 10, 0), ("Bb", 20, 10), ("Cc", 30, 20), ("Dd", 40, 30)].iter().flat_map(|(t, id, off)| three(t, *id, NOW - 50 * DAY + off * 100)).collect());
    s.ideas = (0..4).map(|n| Existing { id: 100 + n, key: key_for(["aa", "bb", "cc", "dd"][n as usize]), state: State::Proposed, purged: false }).collect();
    let d = idea_repeat(&s, NOW);
    assert_eq!(d.upserts.len(), 3);
    assert_eq!(d.expire, vec![103], "the newest title loses its slot");
}

#[test]
fn rule_a_to_do_that_already_repeats_gets_no_idea_and_an_open_one_expires() {
    let mut s = snap(three("Aa", 10, NOW - 5 * DAY));
    s.scheduled = vec!["AA".into()];
    assert!(idea_repeat(&s, NOW).upserts.is_empty());
    s.ideas = vec![Existing { id: 7, key: key_for("aa"), state: State::Proposed, purged: false }];
    assert_eq!(idea_repeat(&s, NOW).expire, vec![7]);
}

#[test]
fn rule_it_is_a_function_of_the_snapshot_alone() {
    let s = snap([three("Bb", 20, NOW - 20 * DAY), three("Aa", 10, NOW - 30 * DAY)].concat());
    assert_eq!(idea_repeat(&s, NOW), idea_repeat(&s, NOW));
    let mut shuffled = s.clone();
    shuffled.typed.reverse();
    assert_eq!(idea_repeat(&s, NOW), idea_repeat(&shuffled, NOW), "row order changes nothing");
}

#[test]
fn rule_the_key_is_stable_across_builds() {
    assert_eq!(key_for("Send  Return"), "idea:repeat:93e7452a50ffa3c7");
}

// MARK: the store pass, on a temp store with a fixed key

fn open(name: &str) -> Store {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir: PathBuf = std::env::temp_dir().join(format!("companion-ideas-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Store::open(&dir.join("s.db"), &Fixed([1u8; 32])).unwrap()
}

fn type_in(s: &mut Store, title: &str, n: usize, now: i64) -> i64 {
    add_todo(s, title, None, "restricted", true, &format!("k:{title}:{n}"), now).unwrap()["added"].as_i64().unwrap()
}

fn ideas(s: &Store) -> Vec<ItemView> {
    s.list_items().unwrap().into_iter().filter(|i| i.kind == Kind::Idea).collect()
}

#[test]
fn pass_typing_the_same_to_do_three_times_offers_one_proposed_set_schedule_idea() {
    let mut s = open("offer");
    let ids: Vec<i64> = (0..3).map(|n| type_in(&mut s, if n == 1 { "send  RETURN" } else { "Send Return" }, n, NOW + n as i64)).collect();
    s.idea_pass(NOW + 10).unwrap();
    let found = ideas(&s);
    assert_eq!(found.len(), 1);
    let idea = &found[0];
    assert_eq!((idea.state, idea.owner, idea.rule.as_str()), (State::Proposed, Owner::Me, "idea_repeat"));
    assert_eq!(idea.action, Action::SetSchedule(ids[2].to_string()));
    assert_eq!(idea.classification, "restricted");
    assert_eq!(idea.why, "You've added this 3 times");
}

#[test]
fn pass_twice_and_two_to_dos_change_nothing_or_offer_nothing() {
    let mut s = open("idem");
    type_in(&mut s, "Send Return", 0, NOW);
    type_in(&mut s, "Send Return", 1, NOW + 1);
    s.idea_pass(NOW + 5).unwrap();
    assert!(ideas(&s).is_empty(), "two times offers nothing");
    type_in(&mut s, "Send Return", 2, NOW + 2);
    s.idea_pass(NOW + 6).unwrap();
    let first = ideas(&s);
    s.idea_pass(NOW + 7).unwrap();
    s.idea_pass(NOW + 7).unwrap();
    assert_eq!(ideas(&s), first, "the same list after a rerun");
}

#[test]
fn pass_a_dismissed_idea_stays_gone_and_four_candidates_open_three_cards() {
    let mut s = open("cap");
    for (t, title) in ["Aa", "Bb", "Cc", "Dd"].iter().enumerate() {
        for n in 0..3 {
            type_in(&mut s, title, t * 3 + n, NOW + (t * 3 + n) as i64);
        }
    }
    s.idea_pass(NOW + 100).unwrap();
    assert_eq!(ideas(&s).len(), 3);
    let first = ideas(&s)[0].clone();
    act(&mut s, first.id, "dismiss", None, NOW + 101).unwrap();
    s.idea_pass(NOW + 102).unwrap();
    let all = ideas(&s);
    assert_eq!(all.len(), 4, "the dismissed one frees a slot for the fourth");
    assert_eq!(all.iter().find(|i| i.id == first.id).unwrap().state, State::Dismissed);
    s.idea_pass(NOW + 103).unwrap();
    assert_eq!(ideas(&s).len(), 4, "and the dismissed one does not return");
    assert_eq!(all.iter().filter(|i| i.state == State::Proposed).count(), 3);
}

#[test]
fn pass_no_idea_for_a_to_do_that_repeats_and_a_stale_one_expires() {
    let mut s = open("repeats");
    let ids: Vec<i64> = (0..3).map(|n| type_in(&mut s, "Send Return", n, NOW + n as i64)).collect();
    s.idea_pass(NOW + 10).unwrap();
    assert_eq!(ideas(&s).len(), 1);
    // The officer makes it repeat by hand, not through the card.
    s.set_schedule(ids[2], Every::Weekly, &ZONE, NOW + 11).unwrap();
    s.idea_pass(NOW + 12).unwrap();
    let idea = &ideas(&s)[0];
    assert_eq!(idea.state, State::Expired);
    s.idea_pass(NOW + 13).unwrap();
    assert_eq!(ideas(&s).len(), 1, "and nothing new is offered");
}

#[test]
fn pass_an_idea_never_notifies() {
    let mut s = open("quiet");
    for n in 0..3 {
        type_in(&mut s, "Send Return", n, NOW + n as i64);
    }
    s.idea_pass(NOW + 10).unwrap();
    let id = ideas(&s)[0].id;
    assert!(s.schedule_notification(id, NOW + 60).is_err(), "a proposal has no notification");
}

#[test]
fn accept_confirming_a_repeat_makes_the_series_and_closes_the_idea() {
    let mut s = open("accept");
    let ids: Vec<i64> = (0..3).map(|n| type_in(&mut s, "Send Return", n, NOW + n as i64)).collect();
    s.idea_pass(NOW + 10).unwrap();
    let idea = ideas(&s)[0].id;
    s.accept_repeat_idea(idea, Every::Monthly, &ZONE, NOW + 20).unwrap();
    let all = s.list_items().unwrap();
    assert_eq!(all.iter().find(|i| i.id == idea).unwrap().state, State::Done);
    assert_eq!(all.iter().find(|i| i.id == ids[2]).unwrap().state, State::Expired, "the to-do became the series");
    assert!(all.iter().any(|i| i.kind == Kind::TaskDue && i.state == State::Open));
    let again = s.accept_repeat_idea(idea, Every::Monthly, &ZONE, NOW + 21).unwrap_err().to_string();
    assert!(!again.contains("Send"), "no item text in an error: {again}");
    s.idea_pass(NOW + 22).unwrap();
    assert_eq!(ideas(&s).len(), 1, "no new idea after the series started");
}

#[test]
fn accept_nothing_gets_a_schedule_until_the_officer_confirms() {
    let mut s = open("unconfirmed");
    for n in 0..3 {
        type_in(&mut s, "Send Return", n, NOW + n as i64);
    }
    s.idea_pass(NOW + 10).unwrap();
    assert!(s.list_items().unwrap().iter().all(|i| i.kind != Kind::TaskDue), "the card alone schedules nothing");
}

#[test]
fn accept_an_idea_whose_to_do_is_gone_changes_nothing() {
    let mut s = open("gone");
    let ids: Vec<i64> = (0..3).map(|n| type_in(&mut s, "Send Return", n, NOW + n as i64)).collect();
    s.idea_pass(NOW + 10).unwrap();
    let idea = ideas(&s)[0].id;
    act(&mut s, ids[2], "done", None, NOW + 11).unwrap();
    assert!(s.accept_repeat_idea(idea, Every::Weekly, &ZONE, NOW + 12).is_err());
    assert_eq!(ideas(&s)[0].state, State::Proposed, "the idea is left as it was");
}

#[test]
fn list_an_idea_reaches_the_canvas_with_its_closed_action_and_target() {
    let mut s = open("list");
    let ids: Vec<i64> = (0..3).map(|n| type_in(&mut s, "Send Return", n, NOW + n as i64)).collect();
    s.idea_pass(NOW + 10).unwrap();
    let rows = companion_shell::today::list(&s, NOW + 11).unwrap();
    let idea = rows.iter().find(|r| r["kind"] == "idea").unwrap();
    assert_eq!((idea["action"].as_str(), idea["action_ref"].as_str()), (Some("set_schedule"), Some(ids[2].to_string().as_str())));
    let todo = rows.iter().find(|r| r["kind"] == "todo").unwrap();
    assert_eq!(todo["action"], "none");
    assert!(todo["action_ref"].is_null());
}

fn four_titles(name: &str) -> Store {
    let mut s = open(name);
    for (t, title) in ["Aa", "Bb", "Cc", "Dd"].iter().enumerate() {
        for n in 0..3 {
            type_in(&mut s, title, t * 3 + n, NOW + (t * 3 + n) as i64);
        }
    }
    s
}

fn open_count(s: &Store) -> usize {
    ideas(s).iter().filter(|i| matches!(i.state, State::Proposed | State::Open | State::Snoozed)).count()
}

#[test]
fn pass_undoing_a_dismissed_card_never_leaves_more_than_three_open() {
    let mut s = four_titles("undo-cap");
    s.idea_pass(NOW + 100).unwrap();
    let a = ideas(&s)[0].clone();
    act(&mut s, a.id, "dismiss", None, NOW + 101).unwrap();
    s.idea_pass(NOW + 102).unwrap();
    assert_eq!(open_count(&s), 3, "the fourth title took the freed slot");
    act(&mut s, a.id, "undo", None, NOW + 103).unwrap();
    s.idea_pass(NOW + 104).unwrap();
    let all = ideas(&s);
    assert_eq!(open_count(&s), 3);
    assert_eq!(all.iter().find(|i| i.id == a.id).unwrap().state, State::Proposed, "the undone card keeps its place");
    s.idea_pass(NOW + 105).unwrap();
    assert_eq!(open_count(&s), 3, "and it stays at three");
}

#[test]
fn pass_an_expired_card_comes_back_when_the_title_is_typed_again() {
    let mut s = open("expired-returns");
    let ids: Vec<i64> = (0..3).map(|n| type_in(&mut s, "Submit Claims", n, NOW + n as i64)).collect();
    s.idea_pass(NOW + 10).unwrap();
    let card = ideas(&s)[0].id;
    for id in &ids {
        act(&mut s, *id, "done", None, NOW + 11).unwrap();
    }
    s.idea_pass(NOW + 12).unwrap();
    assert_eq!(ideas(&s)[0].state, State::Expired, "no open to-do, so the card expires");
    type_in(&mut s, "Submit Claims", 3, NOW + 7 * DAY);
    s.idea_pass(NOW + 7 * DAY + 1).unwrap();
    let all = ideas(&s);
    assert_eq!(all.len(), 1, "the same card, not a second one");
    assert_eq!(all[0].id, card);
    assert_eq!(all[0].state, State::Proposed);
}
