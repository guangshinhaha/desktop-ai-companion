//! The officer and prototype builds keep separate stores and keys (#162). Made-up keys and temp
//! directories only: no real keychain, no change to the environment.

use companion_shell::store::*;
use std::path::PathBuf;
use std::sync::Mutex;

fn tmp(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!("companion-profile-{name}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// One in-memory keychain holding items by (service, account), as the real one does.
#[derive(Default)]
struct MemKeychain(Mutex<std::collections::HashMap<(String, String), Vec<u8>>>);

struct MemItem<'a>(&'a MemKeychain, Keychain);

impl KeychainBackend for MemItem<'_> {
    fn get(&self) -> Option<Vec<u8>> {
        self.0 .0.lock().unwrap().get(&(self.1.service.clone(), self.1.account.clone())).cloned()
    }
    fn add(&self, data: &[u8]) -> AddOutcome {
        let mut items = self.0 .0.lock().unwrap();
        let id = (self.1.service.clone(), self.1.account.clone());
        if items.contains_key(&id) {
            return AddOutcome::Duplicate;
        }
        items.insert(id, data.to_vec());
        AddOutcome::Added
    }
}

impl KeySource for MemItem<'_> {
    fn key_and_origin(&self) -> Result<(Key, bool)> {
        key_via(self)
    }
}

#[test]
fn each_profile_has_its_own_store_path_and_keychain_item() {
    let home = tmp("paths");
    assert_ne!(store_path_in(&home, Profile::Officer), store_path_in(&home, Profile::Prototype));
    assert_ne!(
        store_path_in(&home, Profile::Officer).parent(),
        store_path_in(&home, Profile::Prototype).parent(),
        "files beside the store (usage log, drafts, run leases) must not be shared either"
    );
    assert_ne!(Keychain::for_profile(Profile::Officer).service, Keychain::for_profile(Profile::Prototype).service);
}

#[test]
fn the_prototype_key_cannot_open_the_officer_store() {
    let home = tmp("isolation");
    let keychain = MemKeychain::default();
    let officer = MemItem(&keychain, Keychain::for_profile(Profile::Officer));
    let prototype = MemItem(&keychain, Keychain::for_profile(Profile::Prototype));
    let officer_store = store_path_in(&home, Profile::Officer);
    let prototype_store = store_path_in(&home, Profile::Prototype);

    Store::open(&officer_store, &officer).unwrap().save_task("t1", "made-up task", "{}", 1).unwrap();
    // The prototype's first open creates its own key and its own file.
    Store::open(&prototype_store, &prototype).unwrap();
    let before = std::fs::read(&officer_store).unwrap();

    assert!(Store::open(&officer_store, &prototype).is_err(), "the prototype key opened the officer store");
    assert!(Store::open(&prototype_store, &officer).is_err(), "the officer key opened the prototype store");
    assert!(Store::open(&prototype_store, &prototype).unwrap().task_versions("t1").unwrap().is_empty());
    assert_eq!(before, std::fs::read(&officer_store).unwrap(), "the officer store changed");
    assert_eq!(Store::open(&officer_store, &officer).unwrap().task_versions("t1").unwrap(), vec![1]);
}

#[cfg(not(feature = "prototype"))]
#[test]
fn the_default_build_is_the_officer_build() {
    assert_eq!(PROFILE, Profile::Officer);
    assert!(default_path().unwrap().ends_with("Library/Application Support/sg.gov.grl.companion/store.db"));
    assert_eq!(Keychain::app_default().service, "sg.gov.grl.companion");
    assert_eq!(Keychain::app_default().account, "local-store-key");
}

#[cfg(all(feature = "prototype", not(feature = "no-keychain")))]
#[test]
fn the_prototype_build_uses_the_prototype_store_and_key() {
    assert_eq!(PROFILE, Profile::Prototype);
    assert!(default_path().unwrap().ends_with("Library/Application Support/sg.gov.grl.companion.prototype/store.db"));
    assert_eq!(Keychain::app_default().service, "sg.gov.grl.companion.prototype");
    assert_eq!(Keychain::app_default().account, "local-store-key");
}

#[cfg(feature = "no-keychain")]
#[test]
fn the_no_keychain_build_uses_its_own_store_folder() {
    assert_eq!(PROFILE, Profile::Prototype);
    assert!(default_path().unwrap().ends_with("Library/Application Support/sg.gov.grl.companion.prototype-nokey/store.db"));
}
