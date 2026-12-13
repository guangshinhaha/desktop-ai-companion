//! The spending cap and the stop switch (#175, decision 0017 section 2 item 6, TD 2E and 2F "Limits").
//! Prototype build only. No model, no network, no real account: a model call here is a closure that counts
//! how often it ran. Days are Singapore days, so a test names its seconds against UTC+8.
#![cfg(feature = "prototype")]

use companion_shell::background::{Gate, Refused};
use companion_shell::store::{Fixed, Spend, Store, DAILY_SYNC_CAP};
use rusqlite::Connection;
use serde_json::json;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const DAY: i64 = 86_400;
/// Singapore midnight is 16:00 UTC the day before. This is 00:00 SGT on a day that is `n` days after
/// 1970-01-01 SGT.
fn sgt_midnight(n: i64) -> i64 {
    n * DAY - 8 * 3600
}

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-background-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open(dir: &Path) -> Store {
    Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap()
}

fn side(dir: &Path) -> Connection {
    let c = Connection::open(dir.join("store.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "03".repeat(32))).unwrap();
    c
}

fn used(s: &Store, now: i64) -> u32 {
    s.background_view_json(now, 100).unwrap()["used"].as_u64().unwrap() as u32
}

#[test]
fn cap_holds_after_the_limit_and_a_refusal_spends_nothing() {
    let d = tmp("cap");
    let mut s = open(&d);
    let now = sgt_midnight(20_000) + 3600;
    for n in 1..=3 {
        assert_eq!(s.spend_sync_call(now, 3).unwrap(), Spend::Allowed { used: n });
    }
    for _ in 0..5 {
        assert_eq!(s.spend_sync_call(now + 10, 3).unwrap(), Spend::Capped { resumes_at: sgt_midnight(20_001) });
    }
    assert_eq!(used(&s, now), 3, "refused calls are not counted, and nothing goes above the cap");
}

#[test]
fn cap_of_zero_allows_nothing() {
    let d = tmp("zero");
    let mut s = open(&d);
    assert!(matches!(s.spend_sync_call(sgt_midnight(20_000), 0).unwrap(), Spend::Capped { .. }));
}

#[test]
fn cap_starts_again_at_singapore_midnight_not_utc_midnight() {
    let d = tmp("midnight");
    let mut s = open(&d);
    let last_second = sgt_midnight(20_001) - 1;
    assert_eq!(s.spend_sync_call(last_second, 1).unwrap(), Spend::Allowed { used: 1 });
    // 15:59:59 UTC: UTC midnight is hours away, Singapore's has not come yet.
    assert!(matches!(s.spend_sync_call(last_second, 1).unwrap(), Spend::Capped { .. }));
    assert_eq!(s.spend_sync_call(last_second + 1, 1).unwrap(), Spend::Allowed { used: 1 });
}

#[test]
fn cap_cannot_be_dodged_by_a_clock_that_runs_backwards_within_the_day() {
    let d = tmp("backwards");
    let mut s = open(&d);
    let now = sgt_midnight(20_000) + 5 * 3600;
    assert_eq!(s.spend_sync_call(now, 1).unwrap(), Spend::Allowed { used: 1 });
    assert!(matches!(s.spend_sync_call(now - 4 * 3600, 1).unwrap(), Spend::Capped { .. }));
}

#[test]
fn cap_holds_across_a_restart_and_a_second_handle() {
    let d = tmp("restart");
    let now = sgt_midnight(20_000) + 60;
    {
        let mut s = open(&d);
        assert_eq!(s.spend_sync_call(now, 2).unwrap(), Spend::Allowed { used: 1 });
        assert_eq!(s.spend_sync_call(now, 2).unwrap(), Spend::Allowed { used: 2 });
    }
    let mut again = open(&d);
    assert!(matches!(again.spend_sync_call(now, 2).unwrap(), Spend::Capped { .. }));
}

#[test]
fn cap_holds_when_many_handles_race() {
    let d = Arc::new(tmp("race"));
    let now = sgt_midnight(20_000) + 60;
    let allowed: u32 = (0..6)
        .map(|_| {
            let d = d.clone();
            std::thread::spawn(move || {
                let mut s = open(&d);
                (0..10).filter(|_| matches!(s.spend_sync_call(now, 7).unwrap(), Spend::Allowed { .. })).count() as u32
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|h| h.join().unwrap())
        .sum();
    assert_eq!(allowed, 7);
    assert_eq!(used(&open(&d), now), 7);
}

#[test]
fn stop_refuses_before_the_cap_is_looked_at_and_spends_nothing() {
    let d = tmp("stop");
    let mut s = open(&d);
    let now = sgt_midnight(20_000) + 60;
    s.set_paused(true, now).unwrap();
    for _ in 0..3 {
        assert_eq!(s.spend_sync_call(now, 5).unwrap(), Spend::Stopped);
    }
    assert_eq!(used(&s, now), 0);
    s.set_paused(false, now + 1).unwrap();
    assert_eq!(s.spend_sync_call(now + 2, 5).unwrap(), Spend::Allowed { used: 1 });
}

#[test]
fn stop_and_resume_keep_the_day_s_count() {
    let d = tmp("keep");
    let mut s = open(&d);
    let now = sgt_midnight(20_000) + 60;
    assert_eq!(s.spend_sync_call(now, 2).unwrap(), Spend::Allowed { used: 1 });
    s.set_paused(true, now + 1).unwrap();
    s.set_paused(false, now + 2).unwrap();
    assert_eq!(s.spend_sync_call(now + 3, 2).unwrap(), Spend::Allowed { used: 2 });
    assert!(matches!(s.spend_sync_call(now + 4, 2).unwrap(), Spend::Capped { .. }), "resuming does not reset the cap");
}

#[test]
fn the_ledger_holds_a_day_and_a_count_and_nothing_else() {
    let d = tmp("ledger");
    let mut s = open(&d);
    s.spend_sync_call(sgt_midnight(20_000) + 1, 5).unwrap();
    let c = side(&d);
    let cols: Vec<String> = c
        .prepare("SELECT name FROM pragma_table_info('sync_model_calls') ORDER BY cid")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(cols, ["day", "used"]);
    // A raw write cannot make the count negative or fractional.
    assert!(c.execute("INSERT INTO sync_model_calls (day, used) VALUES (1, -1)", []).is_err());
}

#[test]
fn old_days_are_forgotten() {
    let d = tmp("prune");
    let mut s = open(&d);
    s.spend_sync_call(sgt_midnight(20_000) + 1, 5).unwrap();
    s.spend_sync_call(sgt_midnight(20_100) + 1, 5).unwrap();
    let n: i64 = side(&d).query_row("SELECT count(*) FROM sync_model_calls", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1);
}

#[test]
fn the_view_says_how_many_are_used_and_when_extraction_waits_until() {
    let d = tmp("view");
    let mut s = open(&d);
    let now = sgt_midnight(20_000) + 3600;
    s.spend_sync_call(now, 2).unwrap();
    assert_eq!(
        s.background_view_json(now, 2).unwrap(),
        json!({ "stopped": false, "cap": 2, "used": 1, "waiting": false, "resumes_at": null })
    );
    s.spend_sync_call(now, 2).unwrap();
    assert_eq!(
        s.background_view_json(now, 2).unwrap(),
        json!({ "stopped": false, "cap": 2, "used": 2, "waiting": true, "resumes_at": sgt_midnight(20_001) })
    );
    // Tomorrow it is not waiting any more.
    assert_eq!(s.background_view_json(sgt_midnight(20_001) + 5, 2).unwrap()["waiting"], false);
    s.set_paused(true, now).unwrap();
    assert_eq!(s.background_view_json(now, 2).unwrap()["stopped"], true);
}

#[test]
fn the_default_cap_is_a_small_fixed_number() {
    assert!((1..=200).contains(&DAILY_SYNC_CAP));
}

// MARK: the gate every background model call goes through

fn gate(d: &Path) -> Gate {
    let p = d.join("store.db");
    Gate::new(move || Store::open(&p, &Fixed([3u8; 32])).map_err(|_| ()), 2)
}

#[test]
fn gate_runs_the_call_once_and_counts_it() {
    let d = tmp("gate-run");
    let g = gate(&d);
    let ran = Cell::new(0);
    let out = g.model_call(sgt_midnight(20_000) + 1, |_| {
        ran.set(ran.get() + 1);
        "reply"
    });
    assert_eq!(out, Ok("reply"));
    assert_eq!(ran.get(), 1);
    assert_eq!(used(&open(&d), sgt_midnight(20_000) + 1), 1);
}

#[test]
fn gate_never_runs_a_call_over_the_cap() {
    let d = tmp("gate-cap");
    let g = gate(&d);
    let now = sgt_midnight(20_000) + 1;
    let ran = Cell::new(0);
    for _ in 0..5 {
        let _ = g.model_call(now, |_| ran.set(ran.get() + 1));
    }
    assert_eq!(ran.get(), 2);
    assert_eq!(g.model_call(now, |_| ran.set(99)), Err(Refused::Capped { resumes_at: sgt_midnight(20_001) }));
    assert_eq!(ran.get(), 2);
}

#[test]
fn gate_never_runs_a_call_while_stopped() {
    let d = tmp("gate-stop");
    let g = gate(&d);
    let now = sgt_midnight(20_000) + 1;
    open(&d).set_paused(true, now).unwrap();
    let ran = Cell::new(false);
    assert_eq!(g.model_call(now, |_| ran.set(true)), Err(Refused::Stopped));
    assert!(!ran.get());
    assert_eq!(used(&open(&d), now), 0);
}

#[test]
fn gate_throws_away_the_reply_of_a_call_that_was_running_when_the_switch_went_off() {
    let d = tmp("gate-mid");
    let g = gate(&d);
    let now = sgt_midnight(20_000) + 1;
    let seen_before = Cell::new(true);
    let seen_after = Cell::new(false);
    let out = g.model_call(now, |stopped| {
        seen_before.set(stopped());
        open(&d).set_paused(true, now + 1).unwrap();
        seen_after.set(stopped());
        "a reply that must not be used"
    });
    assert_eq!(out, Err(Refused::Stopped));
    assert!(!seen_before.get(), "the probe says go until the switch is thrown");
    assert!(seen_after.get(), "and says stop at once after, so a long call can end early");
}

#[test]
fn gate_fails_closed_when_the_store_cannot_be_opened() {
    let g = Gate::new(|| Err(()), 5);
    let ran = Cell::new(false);
    assert_eq!(g.model_call(1, |_| ran.set(true)), Err(Refused::Store));
    assert!(!ran.get());
}

#[test]
fn gate_throws_away_the_reply_even_when_the_switch_went_on_and_off_again_during_the_call() {
    // #312 item 2: pause, then resume, while a call runs. The switch is off again when the call ends, but it
    // was thrown, so the reply is dropped, as TD 2E says.
    let d = tmp("gate-blink");
    let g = gate(&d);
    let now = sgt_midnight(20_000) + 1;
    let probe = Cell::new(false);
    let out = g.model_call(now, |stopped| {
        let mut s = open(&d);
        s.set_paused(true, now + 1).unwrap();
        s.set_paused(false, now + 2).unwrap();
        assert!(!s.paused().unwrap(), "the switch is off again");
        probe.set(stopped());
        "a reply that must not be used"
    });
    assert_eq!(out, Err(Refused::Stopped));
    assert!(probe.get(), "the probe says stop too, so the call ends early");
    // A call after the blink starts a new epoch and is kept.
    assert_eq!(g.model_call(now + 10, |_| "next"), Ok("next"));
}
