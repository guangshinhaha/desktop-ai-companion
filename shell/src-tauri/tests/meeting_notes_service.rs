//! Meeting notes end to end with the real background process (#262): the shell host, the gate, the store and
//! `service/src/main.ts` all run; only the notes (made up) and the model (the service's own mock, whose reply is
//! a fixed sentence, so no to-do is created here) are stand-ins. Extraction is covered by `service/test/notes.test.js`
//! and the shell's handling of a result by `meeting_notes.rs`. What this proves is the path: the filters run in
//! the real process before any model call, the preview is the exact text, every call is gated and counted, and
//! no note text or address reaches the store or the process's stderr.
#![cfg(all(feature = "prototype", not(feature = "no-keychain")))]

use companion_shell::background::Gate;
use companion_shell::connectors::meeting_notes::{self, MadeUpNotes, NotesError, Outcome};
use companion_shell::rules::FixedZone;
use companion_shell::service::{StdioService, NODE_PATH, SCRIPT_PATH};
use companion_shell::store::{Fixed, Label, Store};
use rusqlite::Connection;
use std::path::{Path, PathBuf};
use std::time::Duration;

const NOW: i64 = 1_800_000_000;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let d = std::env::temp_dir().join(format!("companion-notes-e2e-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn open_at(dir: &Path) -> Store {
    Store::open(&dir.join("store.db"), &Fixed([3u8; 32])).unwrap()
}

fn everything(dir: &Path) -> String {
    let c = Connection::open(dir.join("store.db")).unwrap();
    c.pragma_update(None, "key", format!("x'{}'", "03".repeat(32))).unwrap();
    let tables: Vec<String> = c.prepare("SELECT name FROM sqlite_master WHERE type = 'table'").unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
    let mut out = String::new();
    for t in tables {
        let mut st = c.prepare(&format!("SELECT * FROM \"{t}\"")).unwrap();
        let n = st.column_count();
        let mut rows = st.query([]).unwrap();
        while let Some(r) = rows.next().unwrap() {
            for i in 0..n {
                if let rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) = r.get_ref(i).unwrap() {
                    out.push_str(&String::from_utf8_lossy(b));
                    out.push('\n');
                }
            }
        }
    }
    out
}

#[test]
fn the_real_process_filters_previews_gates_and_leaks_nothing() {
    let dir = tmp("path");
    let mut s = open_at(&dir);
    // Connected a day ago, so the made-up notes (a few hours old) are inside the read window.
    let conn = meeting_notes::connect(&mut s, "ana@example.com", Label::Personal, NOW - 86_400).unwrap();
    drop(s);
    let stderr = dir.join("stderr.log");
    let service = StdioService::with_limits(Path::new(NODE_PATH), &Path::new(SCRIPT_PATH).to_path_buf(), Duration::from_secs(60), Duration::from_secs(20)).unwrap().with_stderr_file(&stderr);
    let d = dir.clone();
    let gate = Gate::new(move || Ok(open_at(&d)), 40);
    let open = || Ok::<_, NotesError>(open_at(&dir));
    let clock = || NOW;
    let zone = FixedZone(0);
    let source = MadeUpNotes::new(NOW);

    // 1. The preview: the real filters dropped the gov.sg note and the Restricted one, before any model call.
    let out = meeting_notes::sync(&open, &service, &source, &gate, &clock, &conn, true, &zone).unwrap();
    let Outcome::Preview { texts, kept, dropped } = out else { panic!("{out:?}") };
    assert_eq!(kept, 2);
    assert_eq!((dropped["address"].as_u64(), dropped["marking"].as_u64()), (Some(1), Some(1)), "{dropped}");
    assert_eq!(texts.len(), 2);
    let shown = texts.join("\n");
    assert!(shown.contains("Priya will send the revised budget") && shown.contains("Meeting: Planning"));
    assert!(!shown.contains('@'), "the preview holds no address");
    assert!(!shown.contains("Agency check-in") && !shown.contains("Restricted"), "a dropped note is not shown");
    let used = || open_at(&dir).background_view_json(NOW, 100).unwrap()["used"].as_u64().unwrap();
    assert_eq!(used(), 0, "no model call before the user confirms");

    // 2. The confirm: one gated call per previewed note. The mock's reply is not the fixed shape, so nothing is made.
    let out = meeting_notes::confirm(&open, &service, &source, &gate, &clock, &conn, &zone).unwrap();
    let Outcome::Done { created, rejected, waiting, .. } = out else { panic!("{out:?}") };
    assert_eq!((created, rejected, waiting), (0, 2, None));
    assert_eq!(used(), 2, "each call was counted by the gate");
    assert!(open_at(&dir).list_items().unwrap().is_empty());
    // Both notes are now read, so a third run reads and sends nothing.
    let out = meeting_notes::sync(&open, &service, &source, &gate, &clock, &conn, true, &zone).unwrap();
    assert!(matches!(out, Outcome::Done { created: 0, rejected: 0, .. }), "{out:?}");
    assert_eq!(used(), 2);

    // 3. Nothing from a note reaches the store or the process's stderr.
    let dump = everything(&dir);
    let err = std::fs::read_to_string(&stderr).unwrap_or_default();
    for needle in ["priya@example.com", "ben@example.net", "lee@agency.gov.sg", "revised budget", "book the coach", "Ben will confirm"] {
        assert!(!dump.contains(needle), "{needle} is in the store");
        assert!(!err.contains(needle), "{needle} is in stderr");
    }
    assert!(err.contains("\"outcome\":\"ok\""), "the process logged metadata: {err}");
}
