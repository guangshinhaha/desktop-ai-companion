# `scripts/test.sh` fails with "cargo not found" on a Homebrew Mac

**Problem:** `scripts/test.sh` stops at the Rust tests with `cargo not found`, even though `brew install rustup` ran. Factory station shells hit the same error.

**Cause:** rustup came from Homebrew and `rustup-init -y` was not run, so `~/.cargo/bin` does not exist. Cargo is only at `/opt/homebrew/opt/rustup/bin`, which is not on the default PATH. CLAUDE.md's setup line does not cover this case.

**Fix:** Before running `scripts/test.sh` or `cargo`, put that directory on PATH: `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`. Check with `command -v cargo`. If the script stopped at "cargo not found", the Rust tests did not run, so don't report them as passed.

**Seen in:** #154, PR #203 (review and verify rounds both hit it). Again in #123, PR #209: the verify station had to add rustup's bin to PATH by hand. Again in #142, PR #232: the verify station's first run stopped at the Rust step, and it passed only after the PATH export.
