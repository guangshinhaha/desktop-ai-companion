//! The prototype's stdio service (#219). Prototype build only. Synthetic data only; the Node path is the
//! one the shell was built with (`COMPANION_NODE`, set by scripts/test.sh), and the process has no key.
#![cfg(feature = "prototype")]

use companion_shell::chat::{chat_turn, SendError, Service, LEVELS};
use companion_shell::service::{StdioService, NODE_PATH, SCRIPT_PATH};
use companion_shell::store::{Fixed, Store};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

const MOCK: &str = "This is a mock reply. No model is connected.";

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-service-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn convo(text: &str) -> Value {
    json!([{ "role": "user", "content": text }])
}

fn ask(svc: &StdioService, level: &str) -> (Result<(), SendError>, String) {
    let mut got = String::new();
    let r = svc.chat(&json!({ "classification": level, "messages": convo("hello") }), &mut |t| got.push_str(t));
    (r.map(|_| ()), got)
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < Duration::from_secs(5), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_paths_are_absolute_and_a_name_is_refused() {
    assert!(Path::new(NODE_PATH).is_absolute(), "{NODE_PATH}");
    assert!(Path::new(SCRIPT_PATH).is_absolute(), "{SCRIPT_PATH}");
    assert!(Path::new(SCRIPT_PATH).exists(), "{SCRIPT_PATH}");
    let d = Duration::from_secs(1);
    assert_eq!(StdioService::new(Path::new("node"), Path::new(SCRIPT_PATH), d).err(), Some(SendError::NotConfigured));
    assert_eq!(StdioService::new(Path::new(NODE_PATH), Path::new("service/src/main.ts"), d).err(), Some(SendError::NotConfigured));
    assert!(StdioService::new(Path::new(NODE_PATH), Path::new(SCRIPT_PATH), d).is_ok());
}

#[test]
fn the_prototype_offers_made_up_and_personal_only() {
    assert_eq!(LEVELS, ["synthetic", "personal"]);
}

#[test]
fn a_turn_starts_the_process_on_demand_streams_the_mock_and_saves_both_sides() {
    let svc = StdioService::prototype();
    assert_eq!(svc.pid(), None, "nothing is running before the first turn");
    let dir = tmp("turn");
    let mut store = Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap();
    let mut got = String::new();
    chat_turn(&svc, &mut store, "synthetic", &convo("hello there"), 100, &mut |t| got.push_str(t)).unwrap();
    assert_eq!(got, MOCK);
    let c = rusqlite::Connection::open(dir.join("store.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "03".repeat(32))).unwrap();
    let rows: Vec<(String, String)> = c
        .prepare("SELECT role, content FROM chat ORDER BY id").unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
        .collect::<Result<_, _>>().unwrap();
    assert_eq!(rows, vec![("user".to_string(), "hello there".to_string()), ("assistant".to_string(), MOCK.to_string())]);
    assert!(svc.pid().is_some() && svc.running());
    let (r, got) = ask(&svc, "personal");
    assert_eq!((r, got.as_str()), (Ok(()), MOCK));
}

#[test]
fn above_the_gate_is_refused_and_a_recovery_is_not_a_chat() {
    let svc = StdioService::prototype();
    let (r, got) = ask(&svc, "official-open");
    assert_eq!(r, Err(SendError::AboveCeiling));
    assert_eq!(got, "", "nothing was streamed");
    assert!(svc.running(), "a refusal does not end the process");
    assert_eq!(ask(&svc, "synthetic").0, Ok(()), "and the next turn still works");
}

#[test]
fn an_oversize_request_is_never_written() {
    let svc = StdioService::prototype();
    let big = "a".repeat(1_000_001);
    let r = svc.chat(&json!({ "classification": "synthetic", "messages": convo(&big) }), &mut |_| {});
    assert_eq!(r, Err(SendError::TooLong));
    assert_eq!(svc.pid(), None, "it never even started the process");
}

#[test]
fn it_stops_when_idle_and_the_next_turn_starts_it_again() {
    let svc = StdioService::with_limits(Path::new(NODE_PATH), Path::new(SCRIPT_PATH), Duration::from_millis(300), Duration::from_secs(30)).unwrap();
    assert_eq!(ask(&svc, "synthetic").0, Ok(()));
    let first = svc.pid().unwrap();
    until("the idle process to stop", || !svc.running());
    assert_eq!(ask(&svc, "synthetic").0, Ok(()));
    assert_ne!(svc.pid().unwrap(), first, "a new process answered");
}

#[test]
fn a_service_that_goes_quiet_is_ended_in_time() {
    let dir = tmp("quiet");
    let script = dir.join("quiet.sh");
    // Reads the request, answers one chunk and then says nothing.
    std::fs::write(&script, "#!/bin/sh\nread line\nprintf '{\"id\":1,\"text\":\"a\"}\\n'\nsleep 30\n").unwrap();
    let svc = StdioService::with_limits(Path::new("/bin/sh"), &script, Duration::from_secs(60), Duration::from_millis(300)).unwrap();
    let t0 = Instant::now();
    let (r, got) = ask(&svc, "synthetic");
    assert_eq!(r, Err(SendError::ReplyFailed));
    assert_eq!(got, "a");
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    assert!(!svc.running(), "the stalled process was ended");
}

#[test]
fn a_service_that_stops_reading_does_not_hold_the_next_turn() {
    let dir = tmp("deaf");
    let script = dir.join("deaf.sh");
    // Answers the first request, then never reads again, so a large request fills the pipe.
    std::fs::write(&script, "#!/bin/sh\nread line\nprintf '{\"id\":1,\"done\":true}\\n'\nsleep 30\n").unwrap();
    let svc = StdioService::with_limits(Path::new("/bin/sh"), &script, Duration::from_secs(60), Duration::from_millis(300)).unwrap();
    assert_eq!(ask(&svc, "synthetic").0, Ok(()));
    let big = "x".repeat(300_000);
    let t0 = Instant::now();
    let r = svc.chat(&json!({ "classification": "synthetic", "messages": convo(&big) }), &mut |_| {});
    assert_eq!(r, Err(SendError::Unreachable));
    assert!(t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
    assert!(!svc.running(), "the stuck process was ended");
    // The chat lock is free again: a turn that cannot start answers at once instead of waiting.
    let t1 = Instant::now();
    let _ = ask(&svc, "synthetic");
    assert!(t1.elapsed() < Duration::from_secs(3), "{:?}", t1.elapsed());
}

fn count_lines(p: &Path) -> usize {
    std::fs::read_to_string(p).map(|s| s.lines().count()).unwrap_or(0)
}

#[test]
fn a_process_that_stopped_before_reading_is_started_once_more_and_no_more() {
    let dir = tmp("race");
    let count = dir.join("count");
    let flag = dir.join("first-done");
    // The environment is cleared, so every path is absolute. The first run stops before it reads anything
    // (the idle race); later runs are the real service.
    let racy = dir.join("racy.sh");
    std::fs::write(
        &racy,
        format!(
            "#!/bin/sh\necho run >> '{count}'\nif [ ! -e '{flag}' ]; then : > '{flag}'; exit 0; fi\nexec '{node}' '{script}' \"$@\"\n",
            count = count.display(),
            flag = flag.display(),
            node = NODE_PATH,
            script = SCRIPT_PATH
        ),
    )
    .unwrap();
    let svc = StdioService::with_limits(Path::new("/bin/sh"), &racy, Duration::from_secs(60), Duration::from_secs(30)).unwrap();
    let (r, got) = ask(&svc, "synthetic");
    assert_eq!((r, got.as_str()), (Ok(()), MOCK));
    assert_eq!(count_lines(&count), 2, "one start that ended early, one that answered");

    let count2 = dir.join("count2");
    let dead = dir.join("dead.sh");
    std::fs::write(&dead, format!("#!/bin/sh\necho run >> '{}'\nexit 0\n", count2.display())).unwrap();
    let svc = StdioService::with_limits(Path::new("/bin/sh"), &dead, Duration::from_secs(60), Duration::from_secs(30)).unwrap();
    assert_eq!(ask(&svc, "synthetic").0, Err(SendError::Unreachable));
    assert_eq!(count_lines(&count2), 2, "one retry, no loop");
}

#[test]
fn a_process_that_fails_is_unreachable_and_is_not_retried() {
    let dir = tmp("fails");
    let count = dir.join("count");
    let script = dir.join("fails.sh");
    std::fs::write(&script, format!("#!/bin/sh\necho run >> '{}'\nexit 1\n", count.display())).unwrap();
    let svc = StdioService::with_limits(Path::new("/bin/sh"), &script, Duration::from_secs(60), Duration::from_secs(30)).unwrap();
    assert_eq!(ask(&svc, "synthetic").0, Err(SendError::Unreachable));
    assert_eq!(count_lines(&count), 1, "an exit that is not a clean stop is not retried");
}

#[test]
fn a_missing_node_is_unreachable_with_the_plain_message() {
    let svc = StdioService::with_limits(Path::new("/nonexistent/node"), Path::new(SCRIPT_PATH), Duration::from_secs(60), Duration::from_secs(30)).unwrap();
    let e = ask(&svc, "synthetic").0.unwrap_err();
    assert_eq!(e, SendError::Unreachable);
    assert!(e.plain().contains("Could not reach"));
}

fn lsof(args: &[&str]) -> String {
    let out = Command::new("/usr/sbin/lsof").args(args).output().expect("lsof runs");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn the_process_holds_no_listening_socket() {
    let svc = StdioService::prototype();
    assert_eq!(ask(&svc, "synthetic").0, Ok(()));
    let pid = svc.pid().unwrap().to_string();
    // A broken lsof prints nothing too, so first see that it can see this process.
    assert!(lsof(&["-p", &pid]).contains(&pid), "lsof can see the process");
    assert_eq!(lsof(&["-a", "-p", &pid, "-iTCP", "-sTCP:LISTEN"]).trim(), "");
    assert_eq!(lsof(&["-a", "-p", &pid, "-iUDP"]).trim(), "");
}

/// A fake service that reads one request and answers with the given reply lines (shell `printf` text).
fn scripted(dir: &Path, name: &str, lines: &[&str]) -> StdioService {
    let script = dir.join(name);
    let mut body = String::from("#!/bin/sh\nread line\n");
    for l in lines {
        body.push_str(&format!("printf '%s\\n' '{l}'\n"));
    }
    body.push_str("sleep 30\n");
    std::fs::write(&script, body).unwrap();
    StdioService::with_limits(Path::new("/bin/sh"), &script, Duration::from_secs(60), Duration::from_millis(500)).unwrap()
}

fn items(dir: &Path) -> Vec<(String, String, String)> {
    let c = rusqlite::Connection::open(dir.join("store.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "03".repeat(32))).unwrap();
    let rows = c
        .prepare("SELECT title, state, action FROM items ORDER BY id").unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap()
        .collect::<Result<_, _>>().unwrap();
    rows
}

#[test]
fn a_propose_frame_becomes_one_proposed_item_and_chat_turn_returns_it() {
    let dir = tmp("propose");
    let svc = scripted(&dir, "ok.sh", &[r#"{"id":1,"text":"ok"}"#, r#"{"id":1,"propose":{"title":"Book the venue"}}"#, r#"{"id":1,"propose":{"title":"Ignored second"}}"#, r#"{"id":1,"done":true}"#]);
    let mut store = Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap();
    let got = chat_turn(&svc, &mut store, "synthetic", &convo("hi"), 5, &mut |_| {}).unwrap();
    assert_eq!(got.as_ref().map(|g| g.1.as_str()), Some("Book the venue"));
    assert_eq!(items(&dir), vec![("Book the venue".to_string(), "proposed".to_string(), "none".to_string())]);
}

#[test]
fn a_propose_frame_followed_by_an_error_gives_no_item_and_no_history() {
    let dir = tmp("propose-err");
    let svc = scripted(&dir, "err.sh", &[r#"{"id":1,"propose":{"title":"Book the venue"}}"#, r#"{"id":1,"error":{"kind":"route_failed"}}"#]);
    let mut store = Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap();
    let r = chat_turn(&svc, &mut store, "synthetic", &convo("hi"), 5, &mut |_| {});
    assert_eq!(r, Err(SendError::ReplyFailed));
    assert!(items(&dir).is_empty());
}

#[test]
fn a_propose_frame_with_another_id_fails_the_reply_and_gives_no_item() {
    let dir = tmp("propose-id");
    let svc = scripted(&dir, "id.sh", &[r#"{"id":7,"propose":{"title":"Book the venue"}}"#, r#"{"id":1,"done":true}"#]);
    let mut store = Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap();
    let r = chat_turn(&svc, &mut store, "synthetic", &convo("hi"), 5, &mut |_| {});
    assert_eq!(r, Err(SendError::ReplyFailed));
    assert!(items(&dir).is_empty());
}

#[test]
fn discuss_a_real_service_process_answers_in_discuss_mode() {
    let svc = StdioService::prototype();
    let mut got = String::new();
    let body = json!({ "classification": "personal", "discuss": true, "messages": convo("Quoted.\n\nWhy?") });
    let proposal = svc.chat(&body, &mut |t| got.push_str(t)).unwrap();
    assert_eq!((got.as_str(), proposal), (MOCK, None));
    // Anything but true is refused by the process.
    let bad = json!({ "classification": "personal", "discuss": "yes", "messages": convo("x") });
    assert_eq!(svc.chat(&bad, &mut |_| {}), Err(SendError::BadMessages));
}
