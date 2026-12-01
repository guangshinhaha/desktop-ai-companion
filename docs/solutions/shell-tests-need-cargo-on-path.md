# scripts/test.sh says "cargo not found" even though Rust is installed

**Problem:** `scripts/test.sh` stops with `cargo not found: install Rust (brew install rustup && rustup-init -y)` on the Mac, although rustup is installed.
**Cause:** the Homebrew rustup binaries live in `/opt/homebrew/opt/rustup/bin`, which is not on PATH in the shell the checks run from. CLAUDE.md's setup line says to run `rustup-init -y` but does not say to put that directory on PATH.
**Fix:** before running the suite locally, check `command -v cargo`. If it prints nothing, run the suite with the rustup directory first on PATH: `PATH="/opt/homebrew/opt/rustup/bin:$PATH" scripts/test.sh`. Don't treat the "cargo not found" failure as a test failure.
**Seen in:** #121, PR #205.
