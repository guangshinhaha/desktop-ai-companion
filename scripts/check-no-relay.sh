#!/usr/bin/env bash
# Decision 0017 section 5.5 and 5.6: the Google relay and the mail follow-up sync and the calendar sync and the Google Tasks sync and the meeting-notes sync and the scheduled assistant runs (#261) are compiled into the prototype build only. A
# `no-keychain` build and the officer build must contain none of it. The check builds the shell library each
# way and searches the compiled library for strings only the relay holds. The prototype build is the positive
# control: if the strings are missing there, the search proves nothing and the check fails.
# Usage: scripts/check-no-relay.sh
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root/shell/src-tauri"
lib="$(cargo metadata --format-version 1 --no-deps | node -p 'JSON.parse(require("fs").readFileSync(0,"utf8")).target_directory')/debug/libcompanion_shell.rlib"
needles=("tasks.googleapis.com" "gmail.googleapis.com" "companion-address-v1" "prototype.address-hash" "gmail_sync" "items(id,status,summary" "companion-task-insert-v1")
# The scheduled runs (#261) hold none either, so `no-keychain` (which implies the prototype) has them too.
# Saved dashboard views (#184) hold no token or key either, but exist only to hold what a model call made, so the officer build has none.
# The meeting-notes sync holds no token or key, so a `no-keychain` build has it (made-up data only); the officer build does not.
officer_only=("notes_sync" "assistant_schedules" "schedule_runs" "dashboard_views")

has() { grep -a -q -F -- "$1" "$lib"; }

build() { cargo build --quiet --lib "$@"; }

fail=0
build --features prototype
for n in "${needles[@]}"; do
  has "$n" || { echo "FAIL: prototype build does not contain '$n' (the check cannot tell anything)"; fail=1; }
done
for n in "${officer_only[@]}"; do
  has "$n" || { echo "FAIL: prototype build does not contain '$n' (the check cannot tell anything)"; fail=1; }
done
for variant in "--features no-keychain" ""; do
  build $variant
  for n in "${needles[@]}"; do
    if has "$n"; then
      echo "FAIL: build [${variant:-officer}] contains '$n'"
      fail=1
    fi
  done
  if [ -z "$variant" ]; then
    for n in "${officer_only[@]}"; do
      if has "$n"; then
        echo "FAIL: build [officer] contains '$n'"
        fail=1
      fi
    done
  fi
done
[ "$fail" -eq 0 ] && echo "relay code is in the prototype build only"
exit "$fail"
