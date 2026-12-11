# `cargo test --features no-keychain` fails in tests/profile.rs while scripts/test.sh passes

**Problem:** `cargo test --features no-keychain --test profile` fails `the_prototype_build_uses_the_prototype_store_and_key`: the store path is `….prototype/store.db`, but the no-keychain build puts its store in a separate folder. `scripts/test.sh` passed, so CI did not catch it.
**Cause:** the test was gated only on `feature = "prototype"`. `no-keychain` implies `prototype`, so the test also compiles under `no-keychain`, where it is false. `scripts/test.sh` ran `--features prototype` but never ran `--features no-keychain`, so nothing exercised the combination.
**Fix:** when a test is gated on a feature that another feature implies, gate it with `not(...)` on the implying feature, and give the implying feature its own test. Every feature combination that a test is gated on needs a run line in `scripts/test.sh`. A feature added without one is not tested.
**Seen in:** #249, PR #289.
