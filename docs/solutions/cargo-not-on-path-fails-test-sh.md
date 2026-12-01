# scripts/test.sh fails with "cargo not found" although Rust is installed

**Problem:** `scripts/test.sh` ends with `cargo not found: install Rust (brew install rustup && rustup-init -y)` and `FAILED: shell`, even though Rust is installed through Homebrew.
**Cause:** Homebrew's rustup puts its binaries in `$(brew --prefix rustup)/bin` (`/opt/homebrew/opt/rustup/bin` on Apple silicon). That directory is not on the PATH of the shells that factory stations and T3 threads start, so `command -v cargo` finds nothing.
**Fix:** Before running `scripts/test.sh` or any `cargo` command, put rustup's bin on PATH: `export PATH="$(brew --prefix rustup)/bin:$PATH"`. Read `FAILED: shell` with that message as an environment problem and rerun after the export. Cite a test run as evidence only when cargo was on PATH for it.
**Seen in:** #162, PR #199 (the verify station's first run failed this way, then passed on a rerun).
