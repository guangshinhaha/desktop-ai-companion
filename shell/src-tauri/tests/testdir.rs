//! The temp-folder helper every shell test starts from (#100). One test only: the first store opens must
//! be the first of the process.

mod common;

use std::collections::HashSet;
use std::sync::Barrier;

use companion_shell::store::{Fixed, Store};

#[test]
fn parallel_tests_each_get_their_own_folder_and_can_open_a_store_at_once() {
    const THREADS: usize = 16;
    let start = Barrier::new(THREADS);
    let results: Vec<_> = std::thread::scope(|s| {
        let threads: Vec<_> = (0..THREADS)
            .map(|_| {
                s.spawn(|| {
                    let dir = common::tmp("testdir");
                    start.wait();
                    let opened = Store::open(&dir.join("s.db"), &Fixed([7; 32])).map(drop);
                    let more: Vec<_> = (0..200).map(|_| common::tmp("testdir-many")).collect();
                    (dir, opened, more)
                })
            })
            .collect();
        threads.into_iter().map(|t| t.join().unwrap()).collect()
    });
    let errors: Vec<String> = results.iter().filter_map(|r| r.1.as_ref().err().map(|e| format!("{e:?}"))).collect();
    let dirs: Vec<_> = results.iter().flat_map(|r| r.2.iter().chain([&r.0])).collect();
    let shared = dirs.len() - dirs.iter().collect::<HashSet<_>>().len();
    for d in &dirs {
        let _ = std::fs::remove_dir_all(d);
    }
    assert!(errors.is_empty() && shared == 0, "{shared} shared folders; store errors: {errors:#?}");
}
