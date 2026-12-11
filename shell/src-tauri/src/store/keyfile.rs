//! The store key as a file, for the `no-keychain` prototype build only (decision 0016, #247).
//!
//! Compiled only for that build and for unit tests, so an officer build contains none of it. The key sits
//! beside the data, so encryption at rest protects nothing against anyone who can read the folder: made-up
//! data only. It reuses [`key_via`], so first use is add-only and two first opens end with the same key.
//! Nothing here logs or prints the key.

use super::{private_dir, AddOutcome, Key, KeySource, KeychainBackend, Result};
use std::path::{Path, PathBuf};

/// `store.key` beside the store: 32 random bytes, mode 0600, in a 0700 folder.
pub struct KeyFile {
    path: PathBuf,
}

impl KeyFile {
    pub fn beside(store: &Path) -> Self {
        KeyFile { path: store.with_file_name("store.key") }
    }
}

/// `<…>/<profile id>/store.db` becomes `<…>/<profile id>-nokey/store.db`.
pub(super) fn separate_folder(path: PathBuf) -> PathBuf {
    let (Some(dir), Some(file)) = (path.parent(), path.file_name()) else { return path };
    let Some(name) = dir.file_name() else { return path };
    let mut renamed = name.to_os_string();
    renamed.push("-nokey");
    dir.with_file_name(renamed).join(file)
}

/// Writes `data` to a file that must not exist yet, mode 0600. `create_new` is `O_EXCL`, so a symlink or
/// file already planted at `path` is refused, never followed.
fn write_new_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    f.write_all(data)?;
    f.sync_all()
}

impl KeychainBackend for KeyFile {
    fn get(&self) -> Option<Vec<u8>> {
        std::fs::read(&self.path).ok()
    }

    /// Add-only: the key is written to a private temporary file and then hard-linked into place, so the
    /// key file never exists half written and an existing one is never replaced.
    fn add(&self, data: &[u8]) -> AddOutcome {
        if let Err(e) = private_dir(&self.path) {
            return AddOutcome::Failed(e.to_string());
        }
        static CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        // Unique per process and per call, so racing first opens never share a temporary file.
        let tmp = self.path.with_extension(format!(
            "tmp{}-{}",
            std::process::id(),
            CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let written = write_new_private(&tmp, data);
        if let Err(e) = written {
            let _ = std::fs::remove_file(&tmp);
            return AddOutcome::Failed(e.kind().to_string());
        }
        let linked = std::fs::hard_link(&tmp, &self.path);
        let _ = std::fs::remove_file(&tmp);
        match linked {
            Ok(()) => AddOutcome::Added,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => AddOutcome::Duplicate,
            Err(e) => AddOutcome::Failed(e.kind().to_string()),
        }
    }
}

impl KeySource for KeyFile {
    fn key_and_origin(&self) -> Result<(Key, bool)> {
        super::key_via(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn store_in_fresh_dir() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "keyfile-test-{}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
        ));
        dir.join("sg.test").join("store.db")
    }

    fn cleanup(store: &Path) {
        if let Some(root) = store.parent().and_then(|d| d.parent()) {
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn first_use_creates_the_key_and_a_second_open_reads_the_same_one() {
        let store = store_in_fresh_dir();
        let (first, created) = KeyFile::beside(&store).key_and_origin().unwrap();
        assert!(created);
        let (second, created_again) = KeyFile::beside(&store).key_and_origin().unwrap();
        assert!(!created_again);
        assert_eq!(first.0, second.0);
        cleanup(&store);
    }

    #[test]
    fn the_key_file_is_private_in_a_private_folder() {
        let store = store_in_fresh_dir();
        KeyFile::beside(&store).key_and_origin().unwrap();
        let file = std::fs::metadata(store.with_file_name("store.key")).unwrap();
        let dir = std::fs::metadata(store.parent().unwrap()).unwrap();
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
        assert_eq!(dir.permissions().mode() & 0o777, 0o700);
        assert_eq!(file.len(), 32);
        cleanup(&store);
    }

    #[test]
    fn a_key_file_of_the_wrong_length_is_an_error_and_is_left_alone() {
        let store = store_in_fresh_dir();
        let key_path = store.with_file_name("store.key");
        std::fs::create_dir_all(store.parent().unwrap()).unwrap();
        std::fs::write(&key_path, [1u8, 2, 3]).unwrap();
        assert!(KeyFile::beside(&store).key_and_origin().is_err());
        assert_eq!(std::fs::read(&key_path).unwrap(), vec![1u8, 2, 3]);
        cleanup(&store);
    }

    #[test]
    fn concurrent_first_opens_end_with_one_key() {
        let store = store_in_fresh_dir();
        let results: Vec<([u8; 32], bool)> = (0..8)
            .map(|_| {
                let store = store.clone();
                std::thread::spawn(move || {
                    let (k, created) = KeyFile::beside(&store).key_and_origin().unwrap();
                    (k.0, created)
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect();
        assert!(results.iter().all(|(k, _)| *k == results[0].0));
        assert_eq!(results.iter().filter(|(_, created)| *created).count(), 1);
        cleanup(&store);
    }

    #[test]
    fn a_no_keychain_build_uses_its_own_folder() {
        let p = separate_folder(PathBuf::from("/h/Library/Application Support/sg.gov.grl.companion.prototype/store.db"));
        assert_eq!(p, PathBuf::from("/h/Library/Application Support/sg.gov.grl.companion.prototype-nokey/store.db"));
    }

    #[test]
    fn the_temporary_key_file_is_never_opened_through_a_planted_symlink() {
        let store = store_in_fresh_dir();
        let dir = store.parent().unwrap();
        std::fs::create_dir_all(dir).unwrap();
        let target = dir.join("victim");
        std::fs::write(&target, b"sentinel").unwrap();
        let link = dir.join("store.tmp-planted");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let err = write_new_private(&link, &[7u8; 32]).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&target).unwrap(), b"sentinel");
        cleanup(&store);
    }
}
