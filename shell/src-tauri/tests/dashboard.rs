//! Dashboards (#184, PRD F-4, TD 2D): the shell's check of a view description, the saved views and how they are
//! drawn from local data. No model, process or network is used: a saved view is drawn by code alone. The same
//! fixture the process's tests use (`service/test/fixtures/views.json`) is run here, so the two checks cannot
//! drift apart. Made-up data only. Prototype build only.
#![cfg(feature = "prototype")]

use companion_shell::dashboard::*;
use companion_shell::store::*;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const NOW: i64 = 1_800_000_000;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-dashboard-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open_at(dir: &Path) -> Store {
    Store::open(&dir.join("store.db"), &Fixed([6u8; 32])).unwrap()
}

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../service/test/fixtures/views.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn view(v: Value) -> std::result::Result<View, Unknown> {
    parse(&v)
}

// ---------------------------------------------------------------- the check

#[test]
fn every_valid_view_in_the_shared_fixture_is_read_whole_and_written_back_the_same() {
    let f = fixture();
    let valid = f["valid"].as_array().unwrap();
    assert!(valid.len() > 30);
    for v in valid {
        let got = parse(v).unwrap_or_else(|_| panic!("rejected a valid view: {}", v["title"]));
        assert_eq!(&got.to_json(), v, "the saved form is the one the process checked: {}", v["title"]);
        assert_eq!(parse(&got.to_json()).unwrap(), got);
    }
}

#[test]
fn every_invalid_view_in_the_shared_fixture_is_rejected() {
    let f = fixture();
    let invalid = f["invalid"].as_array().unwrap();
    assert!(invalid.len() > 40);
    for case in invalid {
        assert_eq!(parse(&case["view"]), Err(Unknown), "accepted: {}", case["why"]);
    }
}

#[test]
fn a_reply_with_a_lone_surrogate_cannot_reach_the_shell_at_all_and_a_title_counts_characters() {
    // The process refuses these (the service's fixture test). The shell cannot hold one in a string either: the
    // line that carried it does not parse, so it is never read as a view.
    let f = fixture();
    let raw = f["invalid_raw"].as_array().unwrap();
    assert!(raw.len() >= 2);
    for case in raw {
        assert!(serde_json::from_str::<Value>(case["text"].as_str().unwrap()).is_err(), "{}", case["why"]);
    }
    assert_eq!(clean_request("a\u{1F600}b").as_deref(), Some("a\u{1F600}b"));
    let eighty = "\u{1F600}".repeat(TITLE_MAX);
    assert!(view(json!({ "title": eighty, "widgets": [{ "kind": "count", "from": "items" }] })).is_ok(), "80 characters, 160 UTF-16 units");
    assert_eq!(view(json!({ "title": format!("{eighty}\u{1F600}"), "widgets": [{ "kind": "count", "from": "items" }] })), Err(Unknown));
}

#[test]
fn the_fixture_covers_every_part_the_shell_allows() {
    let f = fixture();
    let mut seen = std::collections::HashSet::new();
    for v in f["valid"].as_array().unwrap() {
        for w in v["widgets"].as_array().unwrap() {
            let (kind, from) = (w["kind"].as_str().unwrap(), w["from"].as_str().unwrap());
            seen.insert(format!("kind:{kind}"));
            seen.insert(format!("from:{from}"));
            if let Some(g) = w["group_by"].as_str() {
                seen.insert(format!("group:{from}:{g}"));
            }
            if let Some(o) = w["where"].as_object() {
                for (k, val) in o {
                    let text = if val == &json!(true) { "true".to_string() } else { val.as_str().unwrap().to_string() };
                    seen.insert(format!("where:{from}:{k}:{text}"));
                }
            }
        }
    }
    for k in KINDS {
        assert!(seen.contains(&format!("kind:{k}")), "{k}");
    }
    for s in SOURCES {
        assert!(seen.contains(&format!("from:{s}")), "{s}");
    }
    for g in ITEM_GROUPS {
        assert!(seen.contains(&format!("group:items:{g}")), "{g}");
    }
    for g in RUN_GROUPS {
        assert!(seen.contains(&format!("group:runs:{g}")), "{g}");
    }
    for (f, vals) in ITEM_FILTERS {
        for v in vals {
            assert!(seen.contains(&format!("where:items:{f}:{v}")), "{f}={v}");
        }
    }
    for (f, vals) in RUN_FILTERS {
        for v in vals {
            assert!(seen.contains(&format!("where:runs:{f}:{v}")), "{f}={v}");
        }
    }
}

#[test]
fn a_reply_with_one_part_more_than_the_tables_allow_is_rejected_whole() {
    let good = json!({ "title": "T", "widgets": [{ "kind": "count", "from": "items", "where": { "state": "open" } }] });
    assert!(parse(&good).is_ok());
    // Each of these is the good view plus one thing a hostile model might add.
    let with = |f: &dyn Fn(&mut Value)| {
        let mut v = good.clone();
        f(&mut v);
        assert_eq!(parse(&v), Err(Unknown), "{v}");
    };
    with(&|v| v["html"] = json!("<script>alert(1)</script>"));
    with(&|v| v["widgets"][0]["code"] = json!("fetch('http://evil.example.com')"));
    with(&|v| v["widgets"][0]["where"]["title"] = json!("anything"));
    with(&|v| v["widgets"][0]["where"]["state"] = json!("open or 1=1"));
    with(&|v| v["widgets"][0]["from"] = json!("audit"));
    with(&|v| v["widgets"][0]["from"] = json!("chat"));
    with(&|v| v["widgets"][0]["kind"] = json!("iframe"));
    with(&|v| v["widgets"][0]["limit"] = json!(100000));
    with(&|v| v["widgets"] = json!([good["widgets"][0], good["widgets"][0], good["widgets"][0], good["widgets"][0], good["widgets"][0]]));
}

#[test]
fn a_title_is_one_plain_line_and_a_request_the_same() {
    for bad in ["", "   ", "a\nb", "a\u{202e}b", "a\u{200b}b", "a\u{2028}b", "a\u{feff}b"] {
        assert_eq!(view(json!({ "title": bad, "widgets": [{ "kind": "count", "from": "items" }] })), Err(Unknown), "{bad:?}");
        assert_eq!(clean_request(bad), None, "{bad:?}");
    }
    let long = "x".repeat(TITLE_MAX + 1);
    assert_eq!(view(json!({ "title": long, "widgets": [{ "kind": "count", "from": "items" }] })), Err(Unknown));
    assert_eq!(clean_request(&"x".repeat(REQUEST_MAX + 1)), None);
    assert_eq!(clean_request("  what   is  overdue "), Some("what is overdue".into()));
    assert_eq!(clean_request(&"x".repeat(REQUEST_MAX)).map(|s| s.len()), Some(REQUEST_MAX));
    // Markup is text: it is kept as written and drawn with text nodes, never read as markup.
    assert_eq!(view(json!({ "title": "<b>x</b> & y", "widgets": [{ "kind": "count", "from": "items" }] })).unwrap().title, "<b>x</b> & y");
}

#[test]
fn what_is_saved_is_the_allowed_words_in_one_order_whatever_order_the_reply_wrote_them() {
    let a = view(json!({ "title": "T", "widgets": [{ "kind": "count", "from": "items", "where": { "state": "open", "overdue": true, "owner": "me" } }] })).unwrap();
    let b = view(json!({ "widgets": [{ "where": { "owner": "me", "overdue": true, "state": "open" }, "from": "items", "kind": "count" }], "title": "T" })).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.to_json().to_string(), b.to_json().to_string());
}

// ---------------------------------------------------------------- saved views

fn count_view(title: &str) -> View {
    view(json!({ "title": title, "widgets": [{ "kind": "count", "from": "items" }] })).unwrap()
}

#[test]
fn a_view_is_saved_listed_newest_first_and_deleted() {
    let dir = tmp("save");
    let mut s = open_at(&dir);
    let a = s.save_dashboard(&count_view("First"), NOW).unwrap().unwrap();
    let b = s.save_dashboard(&count_view("Second"), NOW + 1).unwrap().unwrap();
    let list = s.dashboards().unwrap();
    assert_eq!(list.iter().map(|v| (v.id, v.title.as_str())).collect::<Vec<_>>(), vec![(b, "Second"), (a, "First")]);
    // They survive closing the store: a saved view is on disk, not in memory.
    drop(s);
    let mut s = open_at(&dir);
    assert_eq!(s.dashboards().unwrap().len(), 2);
    assert!(s.delete_dashboard(a).unwrap());
    assert!(!s.delete_dashboard(a).unwrap());
    assert_eq!(s.dashboards().unwrap().len(), 1);
    assert_eq!(s.draw_dashboard(a, NOW).unwrap(), Drawn::Missing);
}

#[test]
fn only_so_many_views_are_kept_and_the_next_is_refused_not_dropped_silently() {
    let dir = tmp("full");
    let mut s = open_at(&dir);
    for n in 0..MAX_VIEWS {
        assert!(!s.dashboards_full().unwrap());
        assert!(s.save_dashboard(&count_view(&format!("View {n}")), NOW).unwrap().is_some());
    }
    assert!(s.dashboards_full().unwrap());
    assert_eq!(s.save_dashboard(&count_view("One too many"), NOW).unwrap(), None);
    assert_eq!(s.dashboards().unwrap().len(), MAX_VIEWS);
    let first = s.dashboards().unwrap().last().unwrap().id;
    s.delete_dashboard(first).unwrap();
    assert!(s.save_dashboard(&count_view("Room again"), NOW).unwrap().is_some());
}

// ---------------------------------------------------------------- drawn from local data, with no model

fn todo(s: &mut Store, key: &str, title: &str, due: Option<i64>, n: i64) -> i64 {
    let draft = ItemDraft {
        kind: Kind::Todo, title, why: "You added this", rule: "typed", owner: Owner::Me, account: None, external: None, subject: None,
        dedupe_key: key, due_at: due, action: Action::None, classification: "synthetic", origin: Origin::Typed,
    };
    s.upsert_item(&draft, Via::Shell, NOW - 10_000 + n).unwrap()
}

#[test]
fn a_saved_view_draws_counts_lists_tables_and_timelines_from_items_and_runs_and_asks_no_model() {
    let dir = tmp("draw");
    let mut s = open_at(&dir);
    let late = todo(&mut s, "k1", "Late made-up to-do", Some(NOW - 5000), 1);
    todo(&mut s, "k2", "Later made-up to-do", Some(NOW + 5000), 2);
    todo(&mut s, "k3", "Undated made-up to-do", None, 3);
    let done = todo(&mut s, "k4", "Finished made-up to-do", Some(NOW - 9000), 4);
    s.apply(done, ItemEvent::Done, Via::Shell, None, NOW).unwrap();
    // A task and three runs of it.
    s.save_task("task_a", "Made-up list task", "{}", NOW).unwrap();
    for (n, (i, st)) in [("run_1", "finished"), ("run_2", "stopped"), ("run_3", "finished")].into_iter().enumerate() {
        s.start_run(i, "task_a", 1, "{}", NOW - 300 + 100 * n as i64).unwrap();
        s.finish_run(i, st).unwrap();
    }
    let calls_before = s.background_view_json(NOW, 100).unwrap()["used"].as_u64().unwrap();
    let mut widgets = |spec: Value| -> Vec<Value> {
        let v = parse(&spec).unwrap();
        let id = s.save_dashboard(&v, NOW).unwrap().unwrap();
        match s.draw_dashboard(id, NOW).unwrap() {
            Drawn::Ready { widgets, .. } => widgets,
            other => panic!("{other:?}"),
        }
    };
    let _ = late;
    let w = widgets(json!({ "title": "T", "widgets": [
        { "kind": "count", "from": "items", "where": { "state": "open", "overdue": true } },
        { "kind": "count", "from": "items", "where": { "overdue": true } },
        { "kind": "count", "from": "items" },
        { "kind": "table", "from": "items", "group_by": "state" },
    ] }));
    assert_eq!(w[0]["n"], 1, "one open to-do is past due");
    assert_eq!(w[1]["n"], 1, "a done to-do is not overdue");
    assert_eq!(w[2]["n"], 4);
    assert_eq!(w[3]["rows"], json!([{ "label": "open", "n": 3 }, { "label": "done", "n": 1 }]));
    assert_eq!(w[3]["group_by"], "state");

    let w = widgets(json!({ "title": "T", "widgets": [
        { "kind": "list", "from": "items", "where": { "state": "open" } },
        { "kind": "timeline", "from": "items", "where": { "state": "open" } },
        { "kind": "table", "from": "items", "group_by": "work" },
        { "kind": "table", "from": "items", "group_by": "rule" },
    ] }));
    let titles = |v: &Value| v["rows"].as_array().unwrap().iter().map(|r| r["title"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(titles(&w[0]), ["Undated made-up to-do", "Later made-up to-do", "Late made-up to-do"], "a list is newest first");
    assert_eq!(titles(&w[1]), ["Late made-up to-do", "Later made-up to-do"], "a timeline holds dated items, soonest first");
    assert_eq!(w[1]["rows"][0]["at"], NOW - 5000);
    assert_eq!(w[2]["rows"], json!([{ "label": "none", "n": 4 }]));
    assert_eq!(w[3]["rows"], json!([{ "label": "typed", "n": 4 }]));

    let w = widgets(json!({ "title": "T", "widgets": [
        { "kind": "count", "from": "runs" },
        { "kind": "count", "from": "runs", "where": { "status": "finished" } },
        { "kind": "table", "from": "runs", "group_by": "status" },
        { "kind": "list", "from": "runs", "where": { "status": "stopped" } },
    ] }));
    let t = widgets(json!({ "title": "T", "widgets": [{ "kind": "timeline", "from": "runs" }] }));
    assert_eq!(w[0]["n"], 3);
    assert_eq!(w[1]["n"], 2);
    assert_eq!(w[2]["rows"], json!([{ "label": "finished", "n": 2 }, { "label": "stopped", "n": 1 }]));
    assert_eq!(titles(&w[3]), ["Made-up list task"]);
    assert_eq!(w[3]["rows"][0]["state"], "stopped");
    let at: Vec<i64> = t[0]["rows"].as_array().unwrap().iter().map(|r| r["at"].as_i64().unwrap()).collect();
    assert!(at.windows(2).all(|p| p[0] <= p[1]), "a timeline runs oldest to newest: {at:?}");

    // Drawing used no model call, however often it is pressed.
    assert_eq!(s.background_view_json(NOW, 100).unwrap()["used"].as_u64().unwrap(), calls_before);
}

#[test]
fn a_view_over_nothing_draws_empty_and_a_long_list_is_cut() {
    let dir = tmp("cut");
    let mut s = open_at(&dir);
    let v = view(json!({ "title": "T", "widgets": [{ "kind": "count", "from": "items" }, { "kind": "list", "from": "items" }, { "kind": "table", "from": "runs", "group_by": "status" }] })).unwrap();
    let id = s.save_dashboard(&v, NOW).unwrap().unwrap();
    let Drawn::Ready { widgets, .. } = s.draw_dashboard(id, NOW).unwrap() else { panic!() };
    assert_eq!((widgets[0]["n"].clone(), widgets[1]["rows"].clone(), widgets[2]["rows"].clone()), (json!(0), json!([]), json!([])));
    for n in 0..(MAX_ROWS as i64 + 5) {
        todo(&mut s, &format!("k{n}"), &format!("Made-up to-do {n}"), None, n);
    }
    let Drawn::Ready { widgets, .. } = s.draw_dashboard(id, NOW).unwrap() else { panic!() };
    assert_eq!(widgets[0]["n"], MAX_ROWS as i64 + 5);
    assert_eq!(widgets[1]["rows"].as_array().unwrap().len(), MAX_ROWS);
}

#[test]
fn a_hostile_title_is_returned_as_text_and_nothing_in_a_title_changes_the_query() {
    let dir = tmp("text");
    let mut s = open_at(&dir);
    todo(&mut s, "k1", "'); DROP TABLE items; --", Some(NOW - 1), 1);
    todo(&mut s, "k2", "<img src=x onerror=alert(1)>", Some(NOW - 2), 2);
    let v = view(json!({ "title": "<script>alert(1)</script>", "widgets": [{ "kind": "list", "from": "items", "where": { "overdue": true } }] })).unwrap();
    let id = s.save_dashboard(&v, NOW).unwrap().unwrap();
    let Drawn::Ready { title, widgets } = s.draw_dashboard(id, NOW).unwrap() else { panic!() };
    assert_eq!(title, "<script>alert(1)</script>");
    assert_eq!(widgets[0]["rows"].as_array().unwrap().len(), 2);
    assert_eq!(s.list_items().unwrap().len(), 2, "the items table is still there");
}

#[test]
fn a_saved_text_that_is_not_a_view_of_known_parts_is_unreadable_and_draws_nothing() {
    let dir = tmp("unreadable");
    let s = open_at(&dir);
    for spec in [
        "", "not json", "[]", "null", r#"{"title":"T","widgets":[]}"#,
        r#"{"title":"T","widgets":[{"kind":"count","from":"items","where":{"title":"x"}}]}"#,
        r#"{"title":"T","widgets":[{"kind":"count","from":"items"}],"html":"<b>x</b>"}"#,
        r#"{"title":"T","widgets":[{"kind":"count","from":"sqlite_master"}]}"#,
    ] {
        assert_eq!(s.draw_spec(spec, NOW).unwrap(), Drawn::Unreadable, "{spec}");
    }
    let ok = s.draw_spec(r#"{"title":"T","widgets":[{"kind":"count","from":"items"}]}"#, NOW).unwrap();
    assert!(matches!(ok, Drawn::Ready { .. }));
}
