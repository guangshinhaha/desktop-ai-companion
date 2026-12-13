//! Idea cards from rules (#182, TD 2D). `idea_repeat` is a pure function from a snapshot of the list
//! and the current time to the ideas that should exist: it reads no clock, does no I/O and takes no
//! lock. `Store::idea_pass` reads the snapshot and writes the result in one transaction.
//! The action is chosen here, from the closed set, and never comes from item text. Item text is
//! personal data: nothing here logs or returns it in an error.

use crate::store::{same_title, State};
use std::collections::{HashMap, HashSet};

/// The rule name stored on every idea this module makes.
pub const RULE: &str = "idea_repeat";
/// An idea needs this many typed to-dos with the same title.
pub const TYPED_TIMES: usize = 3;
/// At most this many ideas are open at once.
pub const MAX_OPEN: usize = 3;
/// How far back a typed to-do counts. Done to-dos are purged after 90 days, so the count cannot
/// reach further than what the store still holds.
pub const WINDOW_DAYS: i64 = 90;

/// A to-do the officer typed, in any state, that still has its text.
#[derive(Debug, Clone)]
pub struct Typed {
    pub id: i64,
    pub title: String,
    pub state: State,
    pub created_at: i64,
    pub classification: String,
}

/// An idea this rule made earlier, in any state. A purged one keeps its key, so a dismissed idea
/// stays dismissed. Only an expired idea can be offered again.
#[derive(Debug, Clone)]
pub struct Existing {
    pub id: i64,
    pub key: String,
    pub state: State,
    /// The row's text is gone, so it cannot be offered again.
    pub purged: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub typed: Vec<Typed>,
    /// `same_title` of every to-do series, muted or not.
    pub scheduled: Vec<String>,
    pub ideas: Vec<Existing>,
    /// Open model-written ideas (#183). They hold slots under the same cap of [`MAX_OPEN`], so this rule
    /// fills only what they leave.
    pub model_open: usize,
}

/// An idea to write once per key. Its action is always `set_schedule` on `target`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub key: String,
    pub title: String,
    pub why: String,
    pub classification: String,
    /// The latest open to-do with this title, the one a schedule would be made from.
    pub target: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Desired {
    pub upserts: Vec<Wanted>,
    /// Open ideas to move to `expired`: ones that no longer apply, and ones over the cap.
    pub expire: Vec<i64>,
    /// The part of `expire` that is only over the cap. The title still applies, so the history says so.
    pub displaced: Vec<i64>,
    /// Expired cards to offer again: the to-do was done before the officer acted, which is not a decline.
    pub reopen: Vec<i64>,
}

/// FNV-1a, so the key is the same on every build and machine (`DefaultHasher` promises neither).
fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// `idea:repeat:<title hash>` for a title (TD 2A).
pub fn key_for(title: &str) -> String {
    format!("idea:repeat:{:016x}", hash(&same_title(title)))
}

fn live(state: State) -> bool {
    matches!(state, State::Proposed | State::Open | State::Snoozed)
}

struct Group<'a> {
    key: String,
    count: usize,
    first: i64,
    target: Option<&'a Typed>,
}

/// TD 2D "Make it repeat": the same to-do title typed three times. The cap, the order and the key make
/// the result a function of the snapshot alone, so running it again, or after a crash, changes nothing.
pub fn idea_repeat(snapshot: &Snapshot, now: i64) -> Desired {
    let from = now - WINDOW_DAYS * 86_400;
    let scheduled: HashSet<String> = snapshot.scheduled.iter().map(|t| same_title(t)).collect();
    let mut groups: HashMap<String, Group> = HashMap::new();
    for t in snapshot.typed.iter().filter(|t| t.created_at >= from && !same_title(&t.title).is_empty()) {
        let norm = same_title(&t.title);
        let g = groups.entry(norm.clone()).or_insert(Group { key: key_for(&norm), count: 0, first: t.created_at, target: None });
        g.count += 1;
        g.first = g.first.min(t.created_at);
        if matches!(t.state, State::Open | State::Snoozed) && g.target.is_none_or(|b| t.id > b.id) {
            g.target = Some(t);
        }
    }
    // Oldest qualifying title first, then by key, so which ones fit under the cap never varies.
    let mut qualifying: Vec<(String, Group)> = groups
        .into_iter()
        .filter(|(norm, g)| g.count >= TYPED_TIMES && g.target.is_some() && !scheduled.contains(norm))
        .collect();
    qualifying.sort_by(|a, b| (a.1.first, &a.1.key).cmp(&(b.1.first, &b.1.key)));

    let room = MAX_OPEN.saturating_sub(snapshot.model_open);
    let known: HashMap<&str, &Existing> = snapshot.ideas.iter().map(|i| (i.key.as_str(), i)).collect();
    let mut desired = Desired::default();
    let mut kept: HashSet<&str> = HashSet::new();
    let want = |g: &Group, desired: &mut Desired| {
        let target = g.target.expect("filtered above");
        desired.upserts.push(Wanted {
            key: g.key.clone(),
            title: format!("Repeat: {}", target.title.trim()),
            why: format!("You've added this {} times", g.count),
            classification: target.classification.clone(),
            target: target.id,
        });
    };
    // Cards already live keep their slots first, oldest title first. Whatever is over the cap expires,
    // so the cap holds even when an Undo has brought a closed card back.
    for (_, g) in &qualifying {
        if known.get(g.key.as_str()).is_some_and(|i| live(i.state)) && kept.len() < room {
            kept.insert(g.key.as_str());
            want(g, &mut desired);
        }
    }
    // Then new titles, and expired cards (the officer never declined those), fill what is left.
    // Dismissed and done cards stay closed.
    for (_, g) in &qualifying {
        if kept.len() >= room {
            break;
        }
        let open_to_offer = match known.get(g.key.as_str()) {
            None => true,
            Some(i) => i.state == State::Expired && !i.purged,
        };
        if open_to_offer {
            if let Some(i) = known.get(g.key.as_str()) {
                desired.reopen.push(i.id);
            }
            kept.insert(g.key.as_str());
            want(g, &mut desired);
        }
    }
    let applies: HashSet<&str> = qualifying.iter().map(|(_, g)| g.key.as_str()).collect();
    for idea in snapshot.ideas.iter().filter(|i| live(i.state) && !kept.contains(i.key.as_str())) {
        desired.expire.push(idea.id);
        if applies.contains(idea.key.as_str()) {
            desired.displaced.push(idea.id);
        }
    }
    desired.reopen.sort_unstable();
    desired.expire.sort_unstable();
    desired.displaced.sort_unstable();
    desired
}
