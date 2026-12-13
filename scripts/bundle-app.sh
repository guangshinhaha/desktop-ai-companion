#!/usr/bin/env bash
# Builds the shell and the executor and assembles them into a signed app bundle in ~/Applications.
# macOS delivers scheduled notifications only to a signed app bundle run from a normal folder, and gives a
# bare binary a crash (decision 0010 points 1 and 2).
#
#   scripts/bundle-app.sh              the officer build: ~/Applications/Companion.app
#   scripts/bundle-app.sh --prototype  the prototype build: ~/Applications/Companion Prototype.app
#   scripts/bundle-app.sh --own-key    the prototype with the user's own model key (#168): the same app and
#                                      identifier as --prototype, so it replaces that bundle
#
# The two builds have different bundle identifiers, so their reminders never touch each other. The
# signature is plain ad hoc with the identifier set: fine while the data is made up. A rebuild leaves the
# old build's pending reminders in place and the new build cannot cancel them (decision 0010, "Signing
# across builds"); a stable certificate is the fix, and it is Shin's step before any real data.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"

features=()
id="sg.gov.tech.grl.companion"
name="Companion"
case "${1:-}" in
  "") ;;
  --prototype)
    features=(--features prototype)
    id="sg.gov.tech.grl.companion.prototype"
    name="Companion Prototype"
    ;;
  --own-key)
    features=(--features own-key)
    id="sg.gov.tech.grl.companion.prototype"
    name="Companion Prototype"
    ;;
  *) echo "usage: scripts/bundle-app.sh [--prototype|--own-key]" >&2; exit 2 ;;
esac

# The prototype runs service/ from the Node it was built with (CLAUDE.md, Commands). The fallback path does not
# exist on every Mac, so the own-key build always sets it.
if { [ "${1:-}" = "--prototype" ] || [ "${1:-}" = "--own-key" ]; } && command -v node >/dev/null; then
  export COMPANION_NODE="${COMPANION_NODE:-$(node -p process.execPath)}"
fi
(cd "$root/shell/src-tauri" && cargo build --release ${features[@]+"${features[@]}"})
(cd "$root/executor-macos" && swift build -c release)

app="$HOME/Applications/$name.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$root/shell/src-tauri/target/release/companion-shell" "$app/Contents/MacOS/companion-shell"
# Beside the shell, where executor::executor_path looks.
cp "$root/executor-macos/.build/release/executor-macos" "$app/Contents/MacOS/executor-macos"

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>$id</string>
<key>CFBundleName</key><string>$name</string>
<key>CFBundleExecutable</key><string>companion-shell</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.1.0</string>
<key>LSUIElement</key><true/>
</dict></plist>
PLIST

codesign --force -s - --identifier "$id.executor" "$app/Contents/MacOS/executor-macos"
codesign --force -s - --identifier "$id" "$app"
codesign --verify --strict "$app"
echo "bundle $id at $app"
