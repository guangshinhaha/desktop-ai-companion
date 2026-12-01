# `scripts/test.sh` stops with "cargo not found" after rustup is installed

**Problem:** `scripts/test.sh` exits with `cargo not found: install Rust (brew install rustup && rustup-init -y)`, even though rustup is installed.
**Cause:** rustup installed with Homebrew puts `cargo` under `/opt/homebrew/opt/rustup/bin`, which isn't on the shell's `PATH`. The script checks `command -v cargo` and stops.
**Fix:** Before running `scripts/test.sh` on this machine, add rustup to `PATH`: `export PATH="/opt/homebrew/opt/rustup/bin:$PATH"`. Then rerun the script. Don't skip the shell check or edit the script to get past it.
**Seen in:** #194, PR #202. The build and verify stations each hit it and fixed it the same way.
