//! The public feed (#181, TD 2D). Made-up sources and articles, a fixed key and a fake clock. The feed is a
//! prototype-build feature, so this file compiles only there.
#![cfg(feature = "prototype")]

use companion_shell::rules::{Date, FixedZone, Zone};
use companion_shell::store::*;
use std::path::{Path, PathBuf};

const ZONE: FixedZone = FixedZone(8 * 3600);
const DAY: i64 = 86_400;

/// Local `hour:minute` on 2026-12-`day`.
fn at(day: u32, hour: u32) -> i64 {
    ZONE.at(Date { y: 2026, m: 12, d: day }, hour * 60)
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-feed-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open(name: &str) -> (PathBuf, Store) {
    let d = tmp(name);
    let s = Store::open(&d.join("s.db"), &Fixed([1u8; 32])).unwrap();
    (d, s)
}

fn count(dir: &Path, sql: &str) -> i64 {
    let c = rusqlite::Connection::open(dir.join("s.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "01".repeat(32))).unwrap();
    c.query_row(sql, [], |r| r.get(0)).unwrap()
}

fn entry(n: u32, published: Option<i64>) -> Entry {
    Entry {
        url: format!("https://news.example/a/{n}"),
        title: format!("Made-up article {n}"),
        excerpt: format!("About made-up thing {n}"),
        published,
    }
}

fn source(s: &mut Store, url: &str) -> Source {
    let id = s.add_source(url, 1).unwrap();
    s.sources().unwrap().into_iter().find(|x| x.id == id).unwrap()
}

fn updates(s: &Store) -> Vec<ItemView> {
    s.list_items().unwrap().into_iter().filter(|i| i.kind == Kind::Update).collect()
}

// ---- store_: sources, repeats and the daily limit ----

#[test]
fn store_a_source_is_https_only_and_at_most_ten() {
    let (_d, mut s) = open("src");
    for bad in ["http://feed.example/rss", "file:///etc/passwd", "ftp://feed.example/x", "javascript:alert(1)", "not a url", "https://u:p@feed.example/rss"] {
        assert!(s.add_source(bad, 1).is_err(), "{bad}");
    }
    let a = s.add_source("https://feed.example/rss", 1).unwrap();
    assert_eq!(s.add_source("https://feed.example/rss", 2).unwrap(), a, "the same URL twice is one source");
    assert_eq!(s.sources().unwrap().len(), 1);
    for n in 1..10 {
        s.add_source(&format!("https://feed{n}.example/rss"), 1).unwrap();
    }
    assert!(s.add_source("https://eleven.example/rss", 1).is_err());
    // A repeat is still fine at the limit.
    assert_eq!(s.add_source("https://feed.example/rss", 3).unwrap(), a);
}

#[test]
fn store_a_blank_title_is_skipped_and_the_rest_go_in() {
    let (_d, mut s) = open("blank");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    let mut blank = entry(1, Some(now));
    blank.title = "   ".into();
    let n = s.add_updates(&[(src, vec![blank, entry(2, Some(now))])], &ZONE, now).unwrap();
    assert_eq!(n, 1);
    assert_eq!(updates(&s).len(), 1);
}

#[test]
fn store_a_new_update_is_a_proposed_silent_card_with_its_link() {
    let (_d, mut s) = open("shape");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    s.add_updates(&[(src, vec![entry(1, Some(now))])], &ZONE, now).unwrap();
    let u = &updates(&s)[0];
    assert_eq!((u.state, u.owner, u.classification.as_str()), (State::Proposed, Owner::Me, "personal"));
    assert_eq!(u.action, Action::OpenLink("https://news.example/a/1".into()));
    assert_eq!(u.why, "From feed.example");
    assert_eq!(u.rule, "feed");
}

#[test]
fn store_an_old_entry_is_not_added() {
    let (_d, mut s) = open("old");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    let n = s
        .add_updates(&[(src, vec![entry(1, Some(now - 14 * DAY - 1)), entry(2, Some(now - 13 * DAY)), entry(3, None)])], &ZONE, now)
        .unwrap();
    assert_eq!(n, 2);
}

#[test]
fn store_the_same_url_from_two_sources_is_one_card() {
    let (_d, mut s) = open("two");
    let a = source(&mut s, "https://a.example/rss");
    let b = source(&mut s, "https://b.example/rss");
    let now = at(10, 9);
    s.add_updates(&[(a, vec![entry(1, Some(now))]), (b, vec![entry(1, Some(now))])], &ZONE, now).unwrap();
    assert_eq!(updates(&s).len(), 1);
}

#[test]
fn store_a_utm_variant_and_a_fragment_are_the_same_article() {
    let (_d, mut s) = open("utm");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    let mut a = entry(1, Some(now));
    a.url = "https://news.example/a/1?id=7".into();
    let mut b = entry(1, Some(now));
    b.url = "https://news.example/a/1?utm_source=rss&id=7&utm_medium=x#top".into();
    s.add_updates(&[(src.clone(), vec![a])], &ZONE, now).unwrap();
    assert_eq!(s.add_updates(&[(src, vec![b])], &ZONE, now).unwrap(), 0);
    assert_eq!(updates(&s).len(), 1);
    assert_eq!(normalise_url("https://news.example/a?utm_x=1&k=v#f").as_deref(), Some("https://news.example/a?k=v"));
}

#[test]
fn store_a_dismissed_key_stays_gone_and_a_card_is_never_rewritten() {
    let (_d, mut s) = open("dismissed");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    s.add_updates(&[(src.clone(), vec![entry(1, Some(now))])], &ZONE, now).unwrap();
    let id = updates(&s)[0].id;
    s.apply(id, ItemEvent::Dismiss, Via::Shell, None, now).unwrap();
    let mut changed = entry(1, Some(now));
    changed.title = "A different title".into();
    assert_eq!(s.add_updates(&[(src, vec![changed])], &ZONE, now + 5).unwrap(), 0);
    let u = &updates(&s)[0];
    assert_eq!((u.state, u.title.as_str()), (State::Dismissed, "Made-up article 1"));
}

#[test]
fn store_a_purged_key_stays_gone() {
    let (_d, mut s) = open("purged");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    s.add_updates(&[(src.clone(), vec![entry(1, Some(now))])], &ZONE, now).unwrap();
    let id = updates(&s)[0].id;
    s.apply(id, ItemEvent::Dismiss, Via::Shell, None, now).unwrap();
    assert_eq!(s.purge_items(now + 100 * DAY, 90).unwrap(), 1);
    assert_eq!(s.add_updates(&[(src, vec![entry(1, Some(now + 100 * DAY))])], &ZONE, now + 100 * DAY).unwrap(), 0);
    assert_eq!(updates(&s).len(), 0, "a purged row has no text and is not listed");
}

#[test]
fn store_the_sixth_of_a_day_waits_and_the_next_day_takes_it() {
    let (_d, mut s) = open("limit");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    let all: Vec<Entry> = (1..=6).map(|n| entry(n, Some(now - i64::from(n) * 60))).collect();
    assert_eq!(s.add_updates(&[(src.clone(), all.clone())], &ZONE, now).unwrap(), 5);
    assert_eq!(s.add_updates(&[(src.clone(), all.clone())], &ZONE, now + 3600).unwrap(), 0, "still the same day");
    // Newest first: article 1 is the newest, so 6 is the one left over.
    assert!(updates(&s).iter().all(|u| u.title != "Made-up article 6"));
    assert_eq!(s.add_updates(&[(src, all)], &ZONE, at(11, 9)).unwrap(), 1);
    assert_eq!(updates(&s).len(), 6);
}

#[test]
fn store_two_sources_share_the_five() {
    let (_d, mut s) = open("share");
    let a = source(&mut s, "https://a.example/rss");
    let b = source(&mut s, "https://b.example/rss");
    let now = at(10, 9);
    let from_a: Vec<Entry> = (1..=5).map(|n| entry(n, Some(now - i64::from(n)))).collect();
    let from_b: Vec<Entry> = (11..=15).map(|n| entry(n, Some(now - i64::from(n)))).collect();
    assert_eq!(s.add_updates(&[(a, from_a), (b, from_b)], &ZONE, now).unwrap(), 5);
    let whys: Vec<String> = updates(&s).into_iter().map(|u| u.why).collect();
    assert!(whys.iter().any(|w| w.ends_with("a.example")) && whys.iter().any(|w| w.ends_with("b.example")), "{whys:?}");
}

#[test]
fn store_entries_with_no_date_come_last() {
    let (_d, mut s) = open("nodate");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    let mut list: Vec<Entry> = (1..=5).map(|n| entry(n, Some(now - i64::from(n) * 60))).collect();
    list.insert(0, entry(9, None));
    assert_eq!(s.add_updates(&[(src, list)], &ZONE, now).unwrap(), 5);
    assert!(updates(&s).iter().all(|u| u.title != "Made-up article 9"));
}

#[test]
fn store_running_it_twice_changes_nothing() {
    let (d, mut s) = open("twice");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    let batch = vec![(src, (1..=3).map(|n| entry(n, Some(now))).collect::<Vec<_>>())];
    assert_eq!(s.add_updates(&batch, &ZONE, now).unwrap(), 3);
    let before = (count(&d, "SELECT count(*) FROM items"), count(&d, "SELECT count(*) FROM item_events"));
    assert_eq!(s.add_updates(&batch, &ZONE, now).unwrap(), 0);
    assert_eq!(before, (count(&d, "SELECT count(*) FROM items"), count(&d, "SELECT count(*) FROM item_events")));
}

#[test]
fn store_a_repeat_uses_none_of_the_five() {
    let (_d, mut s) = open("repeat");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    s.add_updates(&[(src.clone(), vec![entry(1, Some(now))])], &ZONE, now).unwrap();
    // Article 1 again, then five new ones: all five new ones still fit.
    let list: Vec<Entry> = std::iter::once(entry(1, Some(now))).chain((2..=6).map(|n| entry(n, Some(now - i64::from(n))))).collect();
    assert_eq!(s.add_updates(&[(src, list)], &ZONE, now).unwrap(), 4, "5 a day in all, the repeat takes none");
    assert_eq!(updates(&s).len(), 5);
}

#[test]
fn store_the_excerpt_of_a_14_day_old_done_card_is_gone() {
    let (d, mut s) = open("excerpt");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    s.add_updates(&[(src, vec![entry(1, Some(now)), entry(2, Some(now - 60))])], &ZONE, now).unwrap();
    assert_eq!(count(&d, "SELECT count(*) FROM update_texts"), 2);
    let first = updates(&s)[0].id;
    s.apply(first, ItemEvent::Accept, Via::Shell, None, now).unwrap();
    s.apply(first, ItemEvent::Done, Via::Shell, None, now + 1).unwrap();
    // At 13 days both keep their text; at 14 both lose it, whatever their state.
    s.expire_updates(now + 13 * DAY).unwrap();
    assert_eq!(count(&d, "SELECT count(*) FROM update_texts"), 2);
    s.expire_updates(now + 14 * DAY).unwrap();
    assert_eq!(count(&d, "SELECT count(*) FROM update_texts"), 0);
}

#[test]
fn store_purge_removes_the_excerpt_and_removing_a_source_keeps_its_cards() {
    let (d, mut s) = open("purgetext");
    let src = source(&mut s, "https://feed.example/rss");
    let now = at(10, 9);
    s.add_updates(&[(src.clone(), vec![entry(1, Some(now))])], &ZONE, now).unwrap();
    s.remove_source(src.id).unwrap();
    assert_eq!(s.sources().unwrap().len(), 0);
    assert_eq!(updates(&s).len(), 1, "removing a source leaves its cards");
    let id = updates(&s)[0].id;
    s.apply(id, ItemEvent::Dismiss, Via::Shell, None, now).unwrap();
    s.purge_items(now + 100 * DAY, 90).unwrap();
    assert_eq!(count(&d, "SELECT count(*) FROM update_texts"), 0);
}

#[test]
fn store_a_fetch_result_is_recorded_on_the_source() {
    let (_d, mut s) = open("mark");
    let src = source(&mut s, "https://feed.example/rss");
    assert_eq!((src.name.as_str(), src.fetched_at, src.problem.clone()), ("feed.example", None, None));
    s.mark_problem(src.id, "That address did not answer.").unwrap();
    assert_eq!(s.sources().unwrap()[0].problem.as_deref(), Some("That address did not answer."));
    s.mark_fetched(src.id, Some("A Made-up Feed"), 77).unwrap();
    let got = &s.sources().unwrap()[0];
    assert_eq!((got.name.as_str(), got.fetched_at, got.problem.clone()), ("A Made-up Feed", Some(77), None));
}
