//! The stop shortcut across one run ending and the next starting (#140). A fake stands in for the
//! system-wide shortcut, so this runs headless: what is tested is the order the shell takes the run slot
//! and the shortcut in. No window, no network.

use companion_shell::progress::{begin_run, end_run, ActiveRun, Progress, StopKey};
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::sync::Mutex;

fn progress(run: &str) -> Progress {
    Progress::new(run, &json!({ "name": "Provision a staff account", "steps": [ { "id": "s1", "say": "Press Create account" } ] }))
}

fn finished() -> Result<Value, String> {
    Ok(json!({ "outcome": "finished", "completed": ["s1"], "not_run": [] }))
}

/// Records each call, and runs `during_unregister` while the shortcut is being let go of.
#[derive(Default)]
struct Fake<'a> {
    calls: RefCell<Vec<&'static str>>,
    registered: Cell<bool>,
    during_unregister: Option<Box<dyn Fn(&Fake<'a>) + 'a>>,
}

impl StopKey for Fake<'_> {
    fn register(&self) -> bool {
        self.calls.borrow_mut().push("register");
        !self.registered.replace(true)
    }
    fn unregister(&self) {
        self.calls.borrow_mut().push("unregister");
        if let Some(f) = &self.during_unregister {
            f(self);
        }
        self.registered.set(false);
    }
}

fn live(slot: &Mutex<Option<ActiveRun>>) -> bool {
    // `try_lock`: the real unregister waits for the main thread, which takes this lock, so it must be free.
    slot.try_lock().expect("the slot lock is held while the shortcut is let go of").as_ref().is_some_and(|r| r.is_live())
}

#[test]
fn the_ending_run_keeps_the_slot_until_it_has_let_go_of_the_shortcut() {
    let slot = Mutex::new(None);
    let seen = Cell::new(None);
    let key = Fake {
        during_unregister: Some(Box::new(|k| {
            // A run that starts now is refused, so it cannot register into the gap and lose its handler.
            seen.set(Some((live(&slot), begin_run(&slot, progress("next"), k, || ()).is_err())));
        })),
        ..Fake::default()
    };
    begin_run(&slot, progress("first"), &key, || ()).unwrap();
    end_run(&slot, &finished(), &key);
    assert_eq!(seen.get(), Some((true, true)), "(slot still live, next run refused) while unregistering");
    assert_eq!(*key.calls.borrow(), ["register", "unregister"]);
    assert!(!live(&slot));
}

#[test]
fn a_run_that_starts_after_one_ends_registers_once_and_keeps_its_shortcut() {
    let slot = Mutex::new(None);
    let key = Fake::default();
    begin_run(&slot, progress("first"), &key, || ()).unwrap();
    end_run(&slot, &finished(), &key);
    key.calls.borrow_mut().clear();
    begin_run(&slot, progress("next"), &key, || ()).unwrap();
    assert_eq!(*key.calls.borrow(), ["register"]);
    assert!(key.registered.get());
    assert_eq!(slot.lock().unwrap().as_ref().unwrap().progress.view()["shortcut"], true);
}

#[test]
fn a_shortcut_that_cannot_be_registered_shows_the_warning() {
    let slot = Mutex::new(None);
    let key = Fake::default();
    key.registered.set(true); // another app holds it
    begin_run(&slot, progress("run"), &key, || ()).unwrap();
    assert_eq!(slot.lock().unwrap().as_ref().unwrap().progress.view()["shortcut"], false);
}
