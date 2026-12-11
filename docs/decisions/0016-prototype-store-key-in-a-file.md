# 0016: A prototype build may keep its store key in a file

Status: accepted for the prototype build only, made-up data only (Shin, 10 Dec, asked for it on #247). To be dropped before any officer build. Refs #247, #168, decision 0009.

## Decision

A compile-time feature `no-keychain` (`cargo build --release --features prototype,no-keychain`) keeps the local store key in `store.key` beside the store instead of in a keychain item. The default prototype build is unchanged and still uses the keychain.

- `no-keychain` implies `prototype`. An officer build never contains the file-key code, because the code is compiled only for this feature and for unit tests. Nothing reads a runtime switch.
- It cannot be combined with `own-key`. A build with both fails to compile. The user's own model key stays in the keychain (decision 0009).
- The key is 32 random bytes. It is created on first use, add-only, with mode 0600. The folder is created 0700 when the code creates it; a folder that already exists keeps its permissions. It is written to a private temporary file and hard-linked into place, so two first opens end with one key and the file is never half written.
- The build has its own store folder (`<profile id>-nokey`), so it never opens, and never overwrites, the keychain-keyed prototype store.

## Why

The prototype could not be tested on a Mac whose login keychain would not unlock, and the unsigned app asks for keychain access again after every rebuild.

## What this gives up

The key sits next to the data. Anyone who can read the folder can read the store. Encryption at rest then protects against nothing on this device, only against someone who gets the database file alone. That is acceptable only because the prototype holds made-up data (CLAUDE.md, Scope). It is not a design the officer build may use, and it says nothing about how the officer build holds its key.

It also means a `no-keychain` run does not test the keychain behaviour the officer build will rely on. #168's real-Mac test still has to run with the default build.

## Before any officer build

Nothing to change: the feature cannot compile into one. Delete the feature if the prototype no longer needs it.
