# `scripts/test.sh` fails with "cargo not found" on a Homebrew Mac

**Problem:** `scripts/test.sh` stops at the Rust tests with `cargo not found`, even though `brew install rustup` ran. Factory station shells hit the same error.

**Cause:** rustup's cargo is not on the default PATH of factory station shells. With Homebrew rustup and no `rustup-init -y`, cargo is only at `/opt/homebrew/opt/rustup/bin`. If `rustup-init -y` has run, cargo is at `~/.cargo/bin` instead, and that directory is also off PATH in those shells. CLAUDE.md's setup line does not cover this case.

**Fix:** Before running `scripts/test.sh` or `cargo`, find the directory that holds cargo (`ls -d /opt/homebrew/opt/rustup/bin ~/.cargo/bin`) and put it on PATH, for example `export PATH="$HOME/.cargo/bin:$PATH"`. Check with `command -v cargo`. If the script stopped at "cargo not found", the Rust tests did not run, so don't report them as passed; a station that reports `shell` as an environment failure must have checked both directories first.

**Seen in:** #154, PR #203 (review and verify rounds both hit it). Again in #123, PR #209: the verify station had to add rustup's bin to PATH by hand. Again in #142, PR #232: the verify station's first run stopped at the Rust step, and it passed only after the PATH export. Again in #89, PR #225: the build station reported `shell` as not run for lack of cargo, but cargo was at `~/.cargo/bin`, and verify ran the Rust tests after adding it to PATH.
