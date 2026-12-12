#!/usr/bin/env bash
# Build and test every package. Runs all of them even if one fails; exits non-zero if any did.
# Usage: scripts/test.sh
set -u
root="$(cd "$(dirname "$0")/.." && pwd)"
failed=()

run() {
  local name="$1"; shift
  echo "==> $name"
  if ! (cd "$root/$name" && "$@"); then
    failed+=("$name")
  fi
}

run executor-macos swift test
run stand-in npm test
run harness npm test
run schema npm test
run model-adapter npm test
run service npm test
run shell/ui node --test

# The shell's tests are headless (no window, no tray). They ping the real executor, so build it first.
# Needs Rust (rustup) on PATH; the macOS CI runner has it.
# The prototype build has its own store and keychain key, so its profile and item tests run again
# with the feature on. Its service tests start the real service/ process from the Node the shell was built
# with, so COMPANION_NODE names the real binary (process.execPath), not a version-manager shim that needs HOME.
# The own-key build (#168) runs its own tests: the key code, with a fake provider and an in-memory keychain.
# The real-keychain tests are #[ignore]d so CI never touches the login keychain. Locally:
#   cd shell/src-tauri && cargo test --test store -- --ignored
#   cd shell/src-tauri && cargo test --features own-key --lib real_keychain -- --ignored
echo "==> shell (cargo test)"
if ! command -v cargo >/dev/null; then
  echo "cargo not found: install Rust (brew install rustup && rustup-init -y)"
  failed+=("shell")
elif ! (cd "$root/executor-macos" && swift build) \
  || ! (cd "$root/shell/src-tauri" && EXECUTOR_BIN="$root/executor-macos/.build/debug/executor-macos" cargo test) \
  || ! (cd "$root/shell/src-tauri" && COMPANION_NODE="$(node -p process.execPath)" cargo test --features prototype --test profile --test items --test service --test service_env --test card --test window --test lifecycle --test own_key_absent) \
  || ! (cd "$root/shell/src-tauri" && COMPANION_NODE="$(node -p process.execPath)" cargo test --features own-key --lib --test own_key_absent --test profile --test service --test service_env) \
  || ! (cd "$root/shell/src-tauri" && cargo test --features no-keychain --test profile); then
  failed+=("shell")
fi

echo
if [ "${#failed[@]}" -gt 0 ]; then
  echo "FAILED: ${failed[*]}"
  exit 1
fi
echo "All packages passed."
