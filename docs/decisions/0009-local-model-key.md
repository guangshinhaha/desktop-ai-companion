# 0009: The prototype may use your own model key, held on the Mac

Status: accepted by Shin, 30 Nov 2026 (recorded on #167). Corrected after review, same day: the first risk under "What this does not protect against" was understated, and item 4 now says what the reply carries. Refs #167, #168, PRD P-2 and O-6, TD Sections 2H and 3.3, decision 0003.

## Context

0003 says the client never holds model credentials: officers' calls go through a service that holds them. The prototype has no hosted service until M4, and its only user is its author. Chat with a real model in M1 therefore needs a key on the Mac. This is a bend in the rule, limited to the prototype.

## Decision

The key stays in the shell's native code. The background process builds each model request, and the shell sends it. The background process and the chat engine never see the key.

```
web view ─▶ shell (native) ◀─ stdin/stdout ─▶ background process
              │ adds the key                    chat engine ─▶ model adapter
              ▼                                 (builds the request, checks the data's class)
           provider (HTTPS)
```

1. **Prototype only.** All key code sits behind a Cargo feature, `own-key`, which is off by default. A test shows the default build has no key prompt, no key read and no key route. Officer data never goes on this route.
2. **Native entry.** The user types the key into a macOS secure field, never into the web view. No command exposed to the web view returns it. The web view learns only whether a key is set.
3. **The endpoint is stored with the key.** The same prompt takes the provider and, for an OpenAI-compatible provider, the base URL. Key, provider and URL are all kept in the secret data of one keychain item, never in its attributes (service, account, label, comment). The service name differs from the officer store's. Changing the URL means typing the key again.
4. **Only the shell reads the key and sends with it.** It builds the address from the stored base URL plus one fixed path per provider, and sets the headers itself. The background process supplies only the request body. HTTPS only. Redirects are not followed. The shell streams back only the reply's status and body, with no headers.
5. **Who can ask for a call.** Only the background process the shell started, over that process's standard input and output. The web view cannot send a request body to this route. Neither side opens a listening port. #168 replaces today's HTTP service for this route, and a set key turns `COMPANION_SERVICE_URL` off. A test shows the background process holds no listening socket.
6. **Starting the background process.** Node is run from a fixed absolute path, never found through `PATH`. The environment is cleared and only a short list of variables is passed, so `NODE_OPTIONS` never gets through. A test shows a fake `node` earlier in `PATH` is never run.
7. **Chat only.** In M1 the route serves chat. A replay recovery request is refused, with a test, because it carries UI content from real apps. Mail extraction in M2 needs the connector record (#172) first.
8. **What may be sent.** The model adapter accepts `personal` and `synthetic` and nothing else. This is a check against a set. The adapter's current ceiling compares positions on the government ladder, so this is new code. The chat engine gets a function that calls the adapter. Its shell and file tools stay off (TD 2H).
9. **The key is never in** arguments, environment variables, files, the local store, logs or error messages. Errors carry a kind and a status code, not the provider's response body. A test sets a marker key and searches both processes' output and error streams, the store file, any log files and every reply to the web view.
10. **Removal.** "Remove key" deletes the keychain item, drops the copy in memory and returns chat to the mock. The app tells the user to revoke the key at the provider too.
11. **No key, no calls.** The mock answers and says it is a mock.
12. **Data.** A key does not clear any data. Until the model account is chosen (#179), use made-up text only. The app says so, and cannot check it.
13. **People type keys.** No agent enters, reads or copies a key. Tests use marker strings and a fake provider.

## This changes the spec

PRD P-2 says a user's own key "is used only by a separate local process". TD 2H and 3.3 say only the background process reads it. Under this record the shell's native process reads and uses it. The app window and web view still never hold it. #168 updates P-2, TD 2H, 3.3 and the data table in TD 9.

| Option | Why or why not |
|---|---|
| **Shell sends the request (chosen)** | The key never enters the process that runs third-party code. The shell already has keychain code and an HTTPS client that follows no redirects. Cost: a request and reply relay to build, and the spec change |
| Shell reads the key and passes it to the background process | Keeps "the background process makes the call", but the engine and every package it pulls in share memory with the key |
| Node runs `/usr/bin/security` | If the user picks "Always Allow", `security` is trusted for the item, and other programs running as the user can then use it to read the key |
| A native keychain package for Node | New third-party native code, and access would be tied to the `node` binary, which other Node scripts also use |
| A signed helper | Needs a signing identity, and a helper that returns the key must check who is asking |

Statements here about how macOS keychain access behaves are not tested on this app. #168 tests them on a real Mac and reports what it finds before the key path merges.

## What this does not protect against

- A bad dependency in the background process cannot read the key, but it can make model calls and spend on the account while it runs. It runs alongside the model adapter, so it can also skip the classification check (item 8) and the tools-off rule, and put anything in the request body, including provider-side tools such as web search or fetch. The shell sends the body as it is. A spending limit enforced in the background process would not stop it either.
- Software running as you with enough access to read the shell's memory, to replace the app or Node itself, or to get you to approve a keychain prompt.
- A network proxy that inspects HTTPS, as some managed laptops have, sees the key.
- The app is not signed. Each rebuild changes its identity, so macOS may ask again for keychain access, as it can for the existing store key. Repeated prompts teach the user to click "Allow". The notification spike (#165) looks at signing.
- A crash report or memory dump that contains the key.
- The provider. What it keeps and trains on is settled when the account is chosen (#179).

If the key leaks, the cost is spend and access on that account. Use a key made only for this app, with a spending limit if the provider offers one.

## Consequences

- #168 can build once this is accepted. It is `risk:high`: Shin reviews the key path line by line before a real key or account is used (CLAUDE.md, Review rules; #195).
- The model adapter still checks and shapes every call. It no longer holds the route's credential in the prototype. It does in the later service.
- M4 moves the background process to a hosted service. This record does not cover a key held there. #186 does.
- Bringing your own key for other users, and signing in with a provider account, stay undecided.

## Addendum, 11 Dec 2026 (#168)

What the build settled, where the text above is out of date or silent:

- **The model name is stored with the key.** A request needs one and nothing above says where it comes from. The prompt asks for it and there is no default, so no stale name is baked in.
- **The shell checks the body.** "The shell sends the body as it is" is no longer true. The shell sends only an allowlisted body (TD 3.3): any other field is refused, not dropped, and `tools` is not on the list at all, so no provider-side tool, search or `mcp_servers` goes out. The model must equal the stored one, because some providers turn on search by model name. This does not stop the background process from sending the wrong class of data (item 8) or spending on the account; the first bullet under "What this does not protect against" stands.
- **Only a 200 body is relayed.** For any other status the process gets the number and nothing else, because providers quote part of a bad key in a 401 body.
- **A keychain error is not "no key".** A denied prompt or locked keychain ends the turn with its own message. It is never answered with the mock, so the user is never told a mock reply came from their model.
- **The check for the client-credential scanner is narrowed for one file.** `model-adapter/test/no-client-creds.test.js` forbids Anthropic's address and its two header names anywhere in `shell/`. The shell now holds them, so exactly `shell/src-tauri/src/own_key.rs` is exempt, for exactly those four patterns. This loosens a check, so it waits for Shin.

### Real Mac findings (Shin fills this in before the PR merges)

The steps are the table below. Merging waits for this table and for Shin (the scanner exemption above), and #168 stays open for the live check: its PR says `Refs #168`, never `Closes`. Use a made-up key, OpenAI-compatible, base URL `https://example.invalid/v1`, model `none`, from `scripts/bundle-app.sh --own-key`.

| Step | Question | Finding |
|---|---|---|
| a | Chat with no key gives the mock. Does the "Model key..." prompt show, and does Cmd+V paste into it? | |
| b | Chat with the key gives the "Could not reach the model provider" message. Any keychain prompt? | |
| c | Quit and reopen, then send. Does macOS ask again? | |
| d | Rebuild the bundle, then send. Does it ask again, and what does Deny show? | |
| e | `security find-generic-password -s sg.gov.grl.companion.prototype.model-key` without `-w`: is the key, URL or model visible? | |
| f | The same with `-w`: does macOS ask first, and what does Deny do? | |
| g | "Remove key", then send: the mock? | |
