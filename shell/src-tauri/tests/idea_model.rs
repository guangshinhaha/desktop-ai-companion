//! Idea cards from the model (#183, TD 2D and 2I): the code's check of what a model said, and what the store
//! does with the ideas that pass. Made-up to-dos and a fake clock; no model, no process. Build-agnostic: the
//! to-dos are written straight to the store at the prototype's levels.

use companion_shell::idea_model::{check, key_for, Candidate, ALLOWED, MAX_PER_ASK, RULE};
use companion_shell::ideas::{idea_repeat, Existing, Snapshot, MAX_OPEN};
use companion_shell::rules::{Every, FixedZone};
use companion_shell::store::*;
use companion_shell::today::act;
use serde_json::{json, Value};
use std::path::PathBuf;

const ZONE: FixedZone = FixedZone(8 * 3600);
const NOW: i64 = 1_800_000_000;

fn open(name: &str) -> Store {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let dir: PathBuf = std::env::temp_dir().join(format!("companion-idea-model-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Store::open(&dir.join("s.db"), &Fixed([2u8; 32])).unwrap()
}

fn todo_as(s: &mut Store, title: &str, classification: &str, owner: Owner, n: usize) -> i64 {
    let key = format!("k:{n}");
    let draft = ItemDraft {
        kind: Kind::Todo, title, why: "You added this", rule: "typed", owner, account: None, external: None, subject: None,
        dedupe_key: &key, due_at: None, action: Action::None, classification, origin: Origin::Typed,
    };
    s.upsert_item(&draft, Via::Shell, NOW + n as i64).unwrap()
}

fn todo(s: &mut Store, title: &str, n: usize) -> i64 {
    todo_as(s, title, "synthetic", Owner::Me, n)
}

fn cands(s: &Store) -> Vec<Candidate> {
    s.model_idea_candidates().unwrap()
}

fn idea_of(target: i64) -> companion_shell::ideas::Wanted {
    companion_shell::ideas::Wanted {
        key: key_for("set_schedule", target), title: format!("Repeat: to-do {target}"), why: "Looks like a habit".into(),
        classification: "synthetic".into(), target,
    }
}

fn cards(s: &Store) -> Vec<ItemView> {
    s.list_items().unwrap().into_iter().filter(|i| i.kind == Kind::Idea).collect()
}

fn sent(ids: &[i64]) -> Vec<Candidate> {
    ids.iter().map(|&id| Candidate { id, title: format!("t{id}"), classification: "synthetic".into() }).collect()
}

fn one(entry: Value) -> Value {
    json!({ "ideas": [entry] })
}

fn good(id: i64) -> Value {
    json!({ "action": "set_schedule", "ref": id, "title": "Repeat: made-up note", "why": "You do this often" })
}

// MARK: the check

#[test]
fn check_a_good_idea_passes_with_the_action_chosen_by_code() {
    let c = check(&one(good(5)), &sent(&[5, 6]));
    assert_eq!(c.dropped, 0);
    assert_eq!(c.ideas.len(), 1);
    assert_eq!(c.ideas[0].target, 5);
    assert_eq!(c.ideas[0].key, "idea:model:set_schedule:5");
    assert_eq!(c.ideas[0].classification, "synthetic", "the class is the to-do's, not the model's");
}

#[test]
fn check_only_the_allowed_actions_pass() {
    assert_eq!(ALLOWED, ["set_schedule"]);
    for action in ["open_link", "open_task", "open_list_run", "draft", "build_dashboard", "record_task", "none", "run_task", "send_mail", "SET_SCHEDULE", " set_schedule", ""] {
        let mut e = good(5);
        e["action"] = json!(action);
        let c = check(&one(e), &sent(&[5]));
        assert!(c.ideas.is_empty(), "{action:?}");
        assert_eq!(c.dropped, 1);
    }
}

#[test]
fn check_a_reference_that_was_not_sent_or_is_not_a_whole_number_is_dropped() {
    for r in [json!(99), json!("5"), json!(5.0), json!(5.5), json!(null), json!([5]), json!({"id": 5}), json!(-5), json!(true)] {
        let mut e = good(5);
        e["ref"] = r.clone();
        assert!(check(&one(e), &sent(&[5])).ideas.is_empty(), "{r}");
    }
}

#[test]
fn check_a_reference_must_be_in_the_list_sent_not_just_any_to_do() {
    let c = check(&one(good(6)), &sent(&[5]));
    assert!(c.ideas.is_empty(), "6 exists in the store but was not shown to the model");
}

#[test]
fn check_extra_missing_or_odd_fields_are_dropped_not_repaired() {
    let mut extra = good(5);
    extra["url"] = json!("http://evil.example.com");
    let mut missing = good(5);
    missing.as_object_mut().unwrap().remove("why");
    let long_title = json!({ "action": "set_schedule", "ref": 5, "title": "x".repeat(81), "why": "ok" });
    let long_why = json!({ "action": "set_schedule", "ref": 5, "title": "ok", "why": "x".repeat(121) });
    let empty = json!({ "action": "set_schedule", "ref": 5, "title": "  ", "why": "ok" });
    let newline = json!({ "action": "set_schedule", "ref": 5, "title": "a\nb", "why": "ok" });
    let bidi = json!({ "action": "set_schedule", "ref": 5, "title": "ok", "why": "a\u{202e}b" });
    let zero = json!({ "action": "set_schedule", "ref": 5, "title": "a\u{200b}b", "why": "ok" });
    let number = json!({ "action": "set_schedule", "ref": 5, "title": 7, "why": "ok" });
    for e in [extra, missing, long_title, long_why, empty, newline, bidi, zero, number, json!("set_schedule"), json!(null), json!([])] {
        let c = check(&one(e.clone()), &sent(&[5]));
        assert!(c.ideas.is_empty(), "{e}");
        assert_eq!(c.dropped, 1);
    }
}

#[test]
fn check_drops_every_unicode_format_character_in_a_title_or_a_reason() {
    // Category Cf: Arabic letter mark, soft hyphen, tag characters, bidi isolates and embeddings, zero-width,
    // word joiner, byte order mark, Mongolian vowel separator, and the line and paragraph separators.
    for ch in ['\u{61c}', '\u{ad}', '\u{e0041}', '\u{e007f}', '\u{e0001}', '\u{2066}', '\u{2069}', '\u{206a}', '\u{202a}', '\u{200d}', '\u{2060}', '\u{feff}', '\u{180e}', '\u{2028}', '\u{2029}', '\u{85}', '\u{7}'] {
        let in_title = json!({ "action": "set_schedule", "ref": 5, "title": format!("a{ch}b"), "why": "ok" });
        let in_why = json!({ "action": "set_schedule", "ref": 5, "title": "ok", "why": format!("a{ch}b") });
        for e in [in_title, in_why] {
            let c = check(&one(e.clone()), &sent(&[5]));
            assert!(c.ideas.is_empty(), "U+{:04X} got through: {e}", ch as u32);
            assert_eq!(c.dropped, 1);
        }
    }
    // Plain words, accents and other scripts still pass.
    let fine = json!({ "action": "set_schedule", "ref": 5, "title": "Café 週報 naïve", "why": "Every week" });
    assert_eq!(check(&one(fine), &sent(&[5])).ideas.len(), 1);
}

#[test]
fn check_the_reply_must_be_exactly_an_object_with_a_list_of_ideas() {
    for reply in [json!([good(5)]), json!({ "ideas": good(5) }), json!({ "ideas": [good(5)], "run": "t1" }), json!({}), json!("ideas"), json!(null), json!({ "idea": [good(5)] })] {
        let c = check(&reply, &sent(&[5]));
        assert!(c.ideas.is_empty(), "{reply}");
        assert_eq!(c.dropped, 1);
    }
    assert_eq!(check(&json!({ "ideas": [] }), &sent(&[5])), Default::default());
}

#[test]
fn check_at_most_three_and_one_per_to_do_and_whitespace_is_squeezed() {
    let list: Vec<Value> = [1, 1, 2, 3, 4].iter().map(|&i| good(i)).collect();
    let c = check(&json!({ "ideas": list }), &sent(&[1, 2, 3, 4]));
    assert_eq!(c.ideas.iter().map(|i| i.target).collect::<Vec<_>>(), vec![1, 2, 3]);
    assert_eq!(MAX_PER_ASK, 3);
    assert_eq!(c.dropped, 2);
    let mut e = good(1);
    e["title"] = json!("  Repeat:   the   note ");
    assert_eq!(check(&one(e), &sent(&[1])).ideas[0].title, "Repeat: the note");
}

// MARK: what may be sent

#[test]
fn candidates_are_the_officers_open_to_dos_at_the_prototype_levels_newest_first() {
    let mut s = open("cands");
    let a = todo(&mut s, "Made-up note", 1);
    let b = todo_as(&mut s, "Personal errand", "personal", Owner::Me, 2);
    let _officer = todo_as(&mut s, "Official thing", "restricted", Owner::Me, 3);
    let _unknown = todo_as(&mut s, "Unlabelled", "unknown", Owner::Me, 4);
    let _assistants = todo_as(&mut s, "The assistant's own", "synthetic", Owner::Assistant, 5);
    let done = todo(&mut s, "Finished one", 6);
    act(&mut s, done, "done", None, NOW + 50).unwrap();
    let c = cands(&s);
    assert_eq!(c.iter().map(|x| x.id).collect::<Vec<_>>(), vec![b, a]);
    assert_eq!(c[1].classification, "synthetic");
}

#[test]
fn candidates_leave_out_a_series_a_to_do_with_a_card_and_a_title_too_long_to_send() {
    let mut s = open("cands2");
    let repeats = todo(&mut s, "Weekly note", 1);
    s.set_schedule(repeats, Every::Weekly, &ZONE, NOW + 5).unwrap();
    let series = todo(&mut s, "Weekly note", 2); // same title as a series: the series covers it
    let carded = todo(&mut s, "Carded", 3);
    s.apply_model_ideas(&[idea_of(carded)], NOW + 6).unwrap();
    let long = todo(&mut s, &"x".repeat(201), 4);
    let fine = todo(&mut s, "Fine", 5);
    let ids: Vec<i64> = cands(&s).iter().map(|c| c.id).collect();
    assert_eq!(ids, vec![fine]);
    assert!(![repeats, series, carded, long].iter().any(|i| ids.contains(i)));
}

#[test]
fn candidates_are_at_most_twenty() {
    let mut s = open("twenty");
    for n in 0..25 {
        todo(&mut s, &format!("To-do {n}"), n);
    }
    assert_eq!(cands(&s).len(), 20);
}

// MARK: writing

#[test]
fn apply_writes_a_proposed_card_with_the_closed_action_and_it_never_notifies() {
    let mut s = open("write");
    let t = todo(&mut s, "Made-up note", 1);
    assert_eq!(s.apply_model_ideas(&[idea_of(t)], NOW + 10).unwrap(), 1);
    let c = &cards(&s)[0];
    assert_eq!(c.state, State::Proposed);
    assert_eq!(c.rule, RULE);
    assert_eq!(c.action, Action::SetSchedule(t.to_string()));
    assert_eq!(c.owner, Owner::Me);
    assert!(s.schedule_notification(c.id, NOW + 60).is_err(), "a proposal has no notification");
    assert_eq!(s.apply_model_ideas(&[idea_of(t)], NOW + 11).unwrap(), 0, "asking again makes no second card");
    assert_eq!(cards(&s).len(), 1);
}

#[test]
fn apply_a_to_do_that_is_done_or_scheduled_meanwhile_gets_no_card() {
    let mut s = open("race");
    let done = todo(&mut s, "Finished meanwhile", 1);
    let series = todo(&mut s, "Became a series", 2);
    let gone = 9999;
    act(&mut s, done, "done", None, NOW + 5).unwrap();
    s.set_schedule(series, Every::Weekly, &ZONE, NOW + 6).unwrap();
    assert_eq!(s.apply_model_ideas(&[idea_of(done), idea_of(series), idea_of(gone)], NOW + 10).unwrap(), 0);
    assert!(cards(&s).is_empty());
}

#[test]
fn apply_a_dismissed_card_stays_dismissed_and_is_not_made_again() {
    let mut s = open("dismissed");
    let t = todo(&mut s, "Made-up note", 1);
    s.apply_model_ideas(&[idea_of(t)], NOW + 10).unwrap();
    let card = cards(&s)[0].id;
    act(&mut s, card, "dismiss", None, NOW + 11).unwrap();
    assert_eq!(s.apply_model_ideas(&[idea_of(t)], NOW + 12).unwrap(), 0);
    assert_eq!(cards(&s)[0].state, State::Dismissed);
    assert!(cands(&s).is_empty(), "and the to-do is not sent again");
}

#[test]
fn apply_the_cap_of_three_open_ideas_holds_across_both_makers() {
    let mut s = open("cap");
    let ids: Vec<i64> = (0..5).map(|n| todo(&mut s, &format!("Note {n}"), n)).collect();
    let wanted: Vec<_> = ids.iter().map(|&i| idea_of(i)).collect();
    assert_eq!(s.apply_model_ideas(&wanted, NOW + 10).unwrap(), MAX_OPEN, "five proposed, three written");
    assert_eq!(s.apply_model_ideas(&wanted, NOW + 11).unwrap(), 0);
    // A rule card takes a slot too: with two model cards open, only one more fits.
    let mut s = open("cap2");
    let a = todo(&mut s, "Note a", 1);
    let b = todo(&mut s, "Note b", 2);
    s.apply_model_ideas(&[idea_of(a), idea_of(b)], NOW + 10).unwrap();
    for n in 0..3 {
        todo(&mut s, "Send Return", 10 + n);
    }
    s.idea_pass(NOW + 20).unwrap();
    let live = |s: &Store| cards(s).iter().filter(|i| i.state == State::Proposed).count();
    assert_eq!(live(&s), 3, "the rule's card fits in the one slot left");
    let c = todo(&mut s, "Note c", 20);
    assert_eq!(s.apply_model_ideas(&[idea_of(c)], NOW + 21).unwrap(), 0, "and the model has none left");
    s.idea_pass(NOW + 22).unwrap();
    assert_eq!(live(&s), 3, "the pass never takes a model card's slot away");
}

#[test]
fn rule_the_pure_rule_fills_only_what_model_cards_leave() {
    let t = |id: i64, title: &str| companion_shell::ideas::Typed { id, title: title.into(), state: State::Open, created_at: NOW - 10 + id, classification: "unknown".into() };
    let typed: Vec<_> = (0..4).flat_map(|k| (0..3).map(move |n| (k * 3 + n, format!("Title {k}")))).map(|(id, title)| t(id as i64 + 1, &title)).collect();
    let free = Snapshot { typed: typed.clone(), ..Snapshot::default() };
    assert_eq!(idea_repeat(&free, NOW).upserts.len(), 3);
    let two = Snapshot { typed: typed.clone(), model_open: 2, ..Snapshot::default() };
    assert_eq!(idea_repeat(&two, NOW).upserts.len(), 1);
    let three = Snapshot { typed, model_open: 3, ..Snapshot::default() };
    assert_eq!(idea_repeat(&three, NOW).upserts.len(), 0);
    let _ = Existing { id: 0, key: String::new(), state: State::Open, purged: false };
}

// MARK: after the card

#[test]
fn stale_a_card_whose_to_do_was_done_or_now_repeats_expires_with_a_reason() {
    let mut s = open("stale");
    let done = todo(&mut s, "Will be done", 1);
    let series = todo(&mut s, "Will repeat", 2);
    let kept = todo(&mut s, "Stays", 3);
    s.apply_model_ideas(&[idea_of(done), idea_of(series), idea_of(kept)], NOW + 10).unwrap();
    act(&mut s, done, "done", None, NOW + 11).unwrap();
    s.set_schedule(series, Every::Weekly, &ZONE, NOW + 12).unwrap();
    s.idea_pass(NOW + 13).unwrap();
    let by = |t: i64| cards(&s).into_iter().find(|c| c.action == Action::SetSchedule(t.to_string())).unwrap();
    assert_eq!(by(done).state, State::Expired);
    assert_eq!(by(done).close_reason.as_deref(), Some("This to-do no longer needs a schedule"));
    assert_eq!(by(series).state, State::Expired);
    assert_eq!(by(kept).state, State::Proposed);
    s.idea_pass(NOW + 14).unwrap();
    assert_eq!(cards(&s).len(), 3, "running it again changes nothing");
}

#[test]
fn accept_a_model_card_makes_the_series_closes_the_card_and_has_no_undo() {
    let mut s = open("accept");
    let t = todo(&mut s, "Made-up note", 1);
    s.apply_model_ideas(&[idea_of(t)], NOW + 10).unwrap();
    let id = cards(&s)[0].id;
    s.accept_repeat_idea(id, Every::Weekly, &ZONE, NOW + 20).unwrap();
    let all = s.list_items().unwrap();
    assert_eq!(all.iter().find(|i| i.id == id).unwrap().state, State::Done);
    assert_eq!(all.iter().find(|i| i.id == t).unwrap().state, State::Expired, "the to-do became the series");
    assert!(all.iter().any(|i| i.kind == Kind::TaskDue && i.state == State::Open));
    // #311: Undo would reopen the card and leave the series running, so it is refused.
    let err = act(&mut s, id, "undo", None, NOW + 21).unwrap_err();
    assert!(err.contains("already made the to-do repeat"), "{err}");
    assert!(!err.contains("Made-up"), "no item text in an error");
    assert_eq!(s.list_items().unwrap().iter().find(|i| i.id == id).unwrap().state, State::Done);
}

#[test]
fn accept_a_rule_card_that_is_done_has_no_undo_either_but_a_dismissed_one_does() {
    let mut s = open("undo-rule");
    for n in 0..3 {
        todo(&mut s, "Send Return", n);
    }
    s.idea_pass(NOW + 10).unwrap();
    let id = cards(&s)[0].id;
    act(&mut s, id, "dismiss", None, NOW + 11).unwrap();
    act(&mut s, id, "undo", None, NOW + 12).unwrap();
    assert_eq!(cards(&s)[0].state, State::Proposed);
    s.accept_repeat_idea(id, Every::Weekly, &ZONE, NOW + 13).unwrap();
    assert!(act(&mut s, id, "undo", None, NOW + 14).is_err());
}

#[test]
fn accept_only_a_set_schedule_idea_of_the_two_makers_can_be_accepted() {
    let mut s = open("only");
    let t = todo(&mut s, "A plain to-do", 1);
    assert!(s.accept_repeat_idea(t, Every::Weekly, &ZONE, NOW + 5).is_err(), "a to-do is not an idea");
}

// MARK: the wording of the history (#311)

#[test]
fn history_a_card_over_the_cap_says_so_not_that_the_to_do_stopped_needing_it() {
    let mut s = open("words");
    for k in 0..4 {
        for n in 0..3 {
            todo(&mut s, &format!("Title {k}"), k * 3 + n);
        }
    }
    s.idea_pass(NOW + 100).unwrap();
    assert_eq!(cards(&s).len(), 3);
    let first = cards(&s)[0].id;
    act(&mut s, first, "dismiss", None, NOW + 101).unwrap();
    s.idea_pass(NOW + 102).unwrap();
    act(&mut s, first, "undo", None, NOW + 103).unwrap();
    s.idea_pass(NOW + 104).unwrap();
    let displaced: Vec<_> = cards(&s).into_iter().filter(|c| c.state == State::Expired).collect();
    assert_eq!(displaced.len(), 1);
    assert_eq!(displaced[0].close_reason.as_deref(), Some("Only three ideas are open at once"));
}
