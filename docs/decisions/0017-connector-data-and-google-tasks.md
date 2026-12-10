# 0017: Connector data and two-way Google Tasks

Status: accepted by Shin, 10 Dec 2026 (#172), with the choice of keeping Google tokens in the keychain only (no file-held tokens in a `no-keychain` build). Prototype build only. Refs #172, #173 to #180, #195, PRD X-1 to X-5, X-8, B-2, B-3 and Section 13, TD Sections 2E, 2I, 3.4, 9 and 14, decisions 0003, 0005, 0009 and 0016.

## Context

M2 connects Gmail, Google Calendar and Google Tasks to the prototype (TD 2E). Before any connector code, this record settles five things: what is stored, which filters run before a model call, when sync runs, where Google tokens live, and what is deleted when. It also checks Google's current rules on testing-mode apps, token expiry and scopes, which TD 2E stated only "as the author understands it".

Google's rules were checked on 10 Dec 2026 against Google's own pages. The quotes and links are in "What Google's documentation says" below. Two findings change the plan in TD 2E:

- Google now offers a **Personal** user type for an OAuth project. A Personal app works only for the Google account that created it and needs no verification. Google's help text says it has no 7-day token expiry and no user cap.
- Google's **Workspace AI Tools Addendum** takes effect on 1 Feb 2027. It may require an app that uses an AI model on Gmail, Calendar or Tasks data to reach that data through Google's MCP servers rather than the REST APIs. Whether it covers a single-user app the author builds for himself is not settled by its text.

Nothing here allows real data. Real mail and real Google Tasks still wait for #179 (model account, Mac, device policy, data governance), #180 (the Google app), every review owed in #195, and Shin's line-by-line review of the connector PRs (CLAUDE.md, Review rules).

## Decision in one screen

| # | Choice | Recommended |
|---|---|---|
| 1 | What is stored | Item text and pointers only. Never a mail body, subject, attachment or another person's address in clear (Section 1) |
| 2 | Filters | Address, marking and bulk filters on every message of a thread, in code, before any model call. Add Confidential and Secret to the markings. Drop every Gmail category except Primary. The address filter also drops calendar events (Section 2) |
| 3 | Sync timing | On the Mac only at app launch, canvas open, wake, a manual refresh and right after sign-in, until the hosted service in M4. Right after sign-in is an addition to the list in #172, which says launch or open, wake and manual refresh only. Accepting this record accepts the addition. No timer, no push channel (Section 3) |
| 4 | Google app | A **Personal** OAuth project, one per Google account, set up by Shin in #180. Fallback: External in Testing, with a weekly sign-in (Section 4) |
| 5 | Scopes | `gmail.readonly`, `calendar.events.readonly`, `tasks`, plus `openid` and `email`. Ask only for the connectors the user turns on (Section 4) |
| 6 | Tokens | Refresh token and OAuth client in the macOS keychain, read only by the shell. The shell sends every Google request, as for the model key in 0009. The background process never holds a Google token. A `no-keychain` build has no Google sign-in at all (Section 5) |
| 7 | Deletes | Disconnect revokes at Google and deletes everything derived from that account. A delete that would reach Google asks every time, and the shell refuses one without a fresh yes (Section 6) |
| 8 | AI Tools Addendum | Treat it as applying from 1 Feb 2027. Keep the transport behind `sync()` and `push()` so REST can change to Google's MCP servers. Record the position in #179 before a real account (Section 8) |

## 1. What is stored

Everything below lives in the encrypted local store (TD 3.4). Nothing goes into the repo, logs or error messages.

| Source | Stored | Never stored |
|---|---|---|
| Connection | Provider, account address (the user's own), label (`personal` or `work`), enabled, connectors on, granted scopes, connect time, last sync | Tokens (keychain only), the OAuth client |
| Gmail follow-up item | `title` = the model's `what` (up to 120 characters), `quote` (up to 200), `due`, `owed_by`, the sender's display name, a keyed hash of the sender's address, thread id, message id, account | Body, subject, attachments, headers, labels, other addresses, the rest of the thread |
| Gmail sync state | `historyId`, connect day, last sync | Message lists |
| Calendar | For events in the next 48 hours only: event id, start, end, title and keyed hashes of attendee addresses. Replaced at each sync, deleted once the event ends | Description, location, conference links, attendee names and addresses |
| Google Tasks | Title, notes, due date, completion, Google task id, list id, `updated`, and the last synced values (`external`) | Lists the user did not link |
| Preview before the first model call | Nothing. It is drawn from memory | |
| Model calls | Metadata only, as the adapter already does (decision 0003) | Prompt and reply text |
| Audit records | `connector_connected`, `connector_removed`, `external_change_approved`: connection id, provider, label, counts, the Google task id and the names of changed fields | Task text, mail text, addresses |

Notes:

- Mail bodies exist only in the background process's memory during extraction and in the preview. A crash dump could still contain one. That risk is accepted for the prototype.
- The keyed hash (HMAC-SHA-256 with a key held as its own keychain item, read only by the shell; connectors are not compiled into a `no-keychain` build, so no key file exists there) lets the calendar match a meeting to a follow-up by sender without keeping the address. It is not reversible without the key, but anyone holding the store key and a guessed address can test it.
- The follow-up `dedupe_key` becomes `followup:gmail:<account>:<thread>:<message>`, adding the account, because thread ids are per mailbox.
- Audit records for connectors carry no values. This differs from replay approvals, which store approved values (decision 0005). It keeps the hash chain intact when a disconnect deletes derived data.

## 2. Filters before any model call

All filters are code, run in the background process, and run before any text reaches the model adapter. A failed filter drops the **whole thread**. Over-dropping is the safe error.

1. **Read window.** Only messages received on or after the start of the connect day, local time. Spam, Trash and drafts are never fetched. Attachments are never fetched.
2. **Address filter.** Every address in From, Sender, Reply-To, To, Cc and Bcc, and every address-shaped string in the subject and in every text part of the body, HTML parts included, in every message of the thread. Drop if any domain is `gov.sg` or `edu.sg` or ends in `.gov.sg` or `.edu.sg`, or matches a domain on the user's list (exact or subdomain). The two fixed suffixes cannot be removed. The user's list starts empty. The same check refuses, at sign-in, an account whose own address it would block, whatever its label.
3. **Marking filter.** Case-insensitive, whole-word match in the subject or body of any message: `Restricted`, `Official (Closed)` and its spellings without brackets or with a hyphen, `Sensitive` (which also catches Sensitive Normal and Sensitive High), and, **recommended**, `Confidential` and `Secret` (which also catches Top Secret). This settles the item #174 left open. It will drop mail with a "this email is confidential" footer. The preview counts show how much.
4. **Bulk filter.** Drop if any message has a `List-Id` or `List-Unsubscribe` header, `Precedence: bulk`, `list` or `junk`, or `Auto-Submitted` other than `no`, or a Gmail category other than Primary (`CATEGORY_PROMOTIONS`, `CATEGORY_SOCIAL`, `CATEGORY_UPDATES`, `CATEGORY_FORUMS`).
5. **Preview.** Before the first model call for a connection, show the exact text that would be sent for the first batch, with counts dropped by each filter. Nothing is sent until the user confirms.
6. **Limits.** The daily cap and the stop switch (#175) apply before any call. #174 does not build until #175 has merged.
7. **The call.** `personal` classification, no tools, fixed shape, quote must appear in the message, otherwise nothing is created (TD 2E steps 4 to 6, TD 2I). Content only makes `proposed` items.

Other connectors:

- **Calendar.** No model call. The address filter still drops any event whose organizer or attendee it would block, so work meetings never enter the prototype store.
- **Google Tasks.** Task text syncs as the user's own data and is not sent to a model during sync. If it is ever sent (for example, the user discusses a task in chat), it passes the address and marking filters first.

The filter is a guard, not a guarantee. Forwarded or pasted work text with no address or marking gets through. The author checks each mailbox before connecting it (TD 2E).

## 3. Sync timing

Until the hosted service in M4, sync on the Mac runs only on these events:

- app launch (the shell starts);
- canvas open;
- wake from sleep, once the network is back;
- a manual refresh;
- straight after a sign-in completes.

Rules:

- No timer, no scheduled sync, no background polling and no push channel. Gmail push needs a Cloud Pub/Sub subscriber on a server, and Google Tasks has no push at all, so neither exists before M4 anyway. Any scheduled sync needs a written performance exception (CLAUDE.md, Performance rules).
- An event-triggered sync is skipped if that connection synced less than 5 minutes ago. A manual refresh always runs. One sync runs at a time per connection, and a trigger during a run is dropped.
- The user's own Google Tasks edits are pushed when they are made, which is an event. If the push fails, it waits in `pending_changes` for the next trigger.
- "Pause all" and the stop switch (#175) stop every trigger.
- Gmail: `history.list` from the stored `historyId`. If Google answers 404 (history is "typically available for at least one week"), list messages from the last successful sync with an `after:` query, never earlier than the connect day.
- Calendar: read events for the next 48 hours from the primary calendar, and replace the cache.
- Google Tasks: `tasks.list` on the linked list with `updatedMin` (last sync less a 1-minute margin), `showDeleted` and `showHidden`. A manual refresh also does a full listing, and a linked task missing from it counts as deleted in Google.

Mail that arrives between events waits, so a morning summary can miss it (TD 2E). That is the cost of no polling until M4.

## 4. Sign-in, the Google app and scopes

**Sign-in.** OAuth in the system browser with PKCE (S256) and a loopback redirect to `127.0.0.1` on a random port. Google's native-app page says custom URI schemes are no longer supported for Android and Chrome apps, and recommends a loopback redirect for desktop apps. The shell opens the loopback listener only for one sign-in: it binds to `127.0.0.1` only, accepts one request that carries the right `state`, and closes after it or after 5 minutes. A request with the wrong `state` is ignored and does not use up the one accept. This is an exception to 0009 item 5 ("Neither side opens a listening port") for the shell only, during a sign-in. The background process still opens no port.

**The Google app (#180).** Recommended: a **Personal** OAuth project, created by Shin, one per Google account he connects.

| Option | What Google says | Verdict |
|---|---|---|
| **Personal (recommended)** | Works only for the account that created it. No app verification, no unverified-app screen, no user cap, no 7-day test-user expiry. The choice cannot be changed later for that project | Fits a one-person prototype. Each extra account needs its own project, so the connection records which client it uses |
| External, Testing | Up to 100 test users added by hand. A testing warning screen. Refresh tokens expire 7 days after consent unless only name, email and profile are asked for | Works. The user signs in again every week. Fallback if Personal cannot take a desktop client |
| External, In production, unverified | Personal-use apps are exempt from verification, but "sensitive" and "restricted" scopes "can't be used in production apps without review". Unverified screen and a 100-user cap | Not used: the two rules conflict for Gmail |

The live check in #180 confirms the choice: the console shows the Personal user type, #173 connects through it, and a token still refreshes on day 8.

**Scopes.** Ask only for what the turned-on connectors need. Google's installed-app flow does not support incremental authorization, so turning on another connector runs the sign-in again with the full set.

| Connector | Scope | Google's class | Why |
|---|---|---|---|
| Gmail | `gmail.readonly` | Restricted | Extraction and the body address filter need the body. `gmail.metadata` is also restricted and excludes the body |
| Calendar | `calendar.events.readonly` | Not stated on the Calendar scopes page | Narrowest scope that reads events |
| Google Tasks | `tasks` | Not stated on the Tasks scopes page | Two-way sync needs create, edit and delete. `tasks.readonly` cannot sync |
| All | `openid`, `email` | Basic sign-in scopes | The account address, for the address filter and the label |

Users can untick scopes on Google's consent screen. The shell reads the `scope` field of the token response. A connector whose scope was not granted stays off and says why.

**Token failure.** A refresh that returns `invalid_grant` marks the connection "Sign in again" and stops its sync. No retry loop. Google lists the causes: revoked access, six months unused, a password change on an account with Gmail scopes, a 7-day testing expiry, or more than 100 refresh tokens for one account on one client. The shell keeps one refresh token per account and never asks for a new one on each launch.

## 5. Token storage and who sends requests

1. **Keychain, read only by the shell.** One keychain item per connected Google account holds the refresh token, the OAuth client id and secret it was issued to, and the granted scopes, all in the item's secret data. Its attributes carry an opaque connection id, never the address. The service name differs from the officer store's and from the model key's (0009).
2. **The OAuth client is typed in by Shin** in a native prompt, never in the web view, never committed, never in arguments, environment variables or files. Google treats a desktop client secret as not confidential ("Desktop apps are public clients and cannot keep secrets confidential"), but the repo treats it as a credential (#180).
3. **The shell sends every Google request.** The background process builds a request (connection id, method, path, query, body). The shell checks method, host, path and, for a write, the body fields against a fixed allowlist, adds the access token, and sends it over HTTPS with no redirects followed. It returns status and body only. The access token lives in the shell's memory and is never written down. Decision 0009's relay is not built yet (#168 is open), so #173 builds the shell relay and its allowlist, and #168 reuses it.

   | Host and path | Allowed |
   |---|---|
   | `gmail.googleapis.com/gmail/v1/users/me/` `messages`, `threads`, `history`, `profile` | GET only |
   | `www.googleapis.com/calendar/v3/` `calendars/{id}/events`, `calendarList` | GET only |
   | `tasks.googleapis.com/tasks/v1/` `lists/{linked list}/tasks` and `tasks/{id}` | GET; POST (insert); PATCH with only the fields `title`, `notes`, `due`, `status`. Any other field, including `deleted` and `hidden`, is refused |
   | the same host, `DELETE tasks/{id}` | Only with a one-use approval the shell issued (Section 6) |
   | `clear`, `move`, any write to `tasklists`, any other path or host | Refused |
   | `oauth2.googleapis.com` (token, revoke) | Shell only. The background process cannot ask for these |

   The rule is the pair of method and path with the field list, not the method alone. A test sends `POST .../clear`, `PATCH {"deleted":true}` and a `move` and checks each is refused with no request leaving the shell. If the shell cannot be made to hold this, drop the claim in Section 6 that the delete rule holds even if the background process is wrong.

4. **The web view never holds a token** and learns only whether an account is connected.
5. **`no-keychain` builds (decision 0016) have no Google sign-in.** The sign-in and token code is not compiled into a `no-keychain` build, as `own-key` is not. Such a build can run only the fake provider, whose made-up tokens stay in memory. A test checks that a `no-keychain` build has no Google sign-in.
6. **Officer builds have no connectors.** Connector code is compiled only with the `prototype` feature until PRD Section 13 question 11 is answered (TD 2E).
7. **Tests** use the fake provider and marker strings. A test sets a marker refresh token and searches both processes' output, the store file, logs and every reply to the web view for it, as 0009 item 9 does for the model key.

What this does not protect against: a bad dependency in the background process can send any allowed request while it runs, such as reading mail or editing a linked task. It cannot take a token away, delete a task without a yes, or reach another host. Software that can read the shell's memory or replace the app has the token.

## 6. Delete rules

1. **Disconnect deletes everything derived from that account.** The shell posts the token to Google's revoke endpoint, then deletes the keychain item. The store deletes, for that account: follow-up items in every state with their events and notifications, the calendar cache, tasks that came from Google Tasks, `sync_state`, `pending_changes` and the dedupe rows. A reconnect starts a new connect day. Items made in the app and later linked keep their local copy and lose the link. Nothing changes in Gmail, Calendar or Google Tasks. One `connector_removed` audit record carries the counts.
2. **If the revoke fails** (offline, for example), local deletion still runs, and the app shows the link to remove access at <https://myaccount.google.com/connections>.
3. **Turning off one connector** on an account that keeps others deletes that connector's derived data, revokes, and asks the user to sign in again with the remaining scopes. Google's revocation can end every grant to the project for that user, so the other connectors cannot rely on the old token. Rare, and it leaves no unused grant behind.
4. **Pause all** stops sync and model calls and deletes nothing.
5. **A delete that would reach Google always asks**, every time, whoever started it. There is no "don't ask again". Deleting a linked item here asks: delete in both places, delete here and unlink, or cancel. The shell refuses a Tasks `DELETE` that does not carry a one-use approval it issued for that task, so the rule holds even if the background process is wrong. Clearing completed tasks in Google counts as a delete.
6. **A task deleted in Google** dismisses the item here, with undo (#178). Undo restores the item here, unlinked. The user can link it again.
7. **The local 90-day purge never reaches Google.** Purging a done or dismissed linked item only unlinks it.
8. **A message deleted in Gmail** changes nothing here. The follow-up keeps its quote and expires or is purged on the normal schedule (TD 2A).

## 7. Two-way Google Tasks

TD 2E's table stands. This record adds how the hard parts work.

- **One linked list per account** to start, picked by the user. Other lists are never read.
- **Synced fields:** title, notes, due date and completion. Google keeps only a date in `due` ("the time portion of the timestamp is discarded"), so the reminder time stays here and a date change in Google keeps the local time.
- **A crash mid-push leaves one copy.** Before `tasks.insert`, the store writes a `pending_changes` row (operation, item, list, a hash of title, notes and due, state `sending`). On the next sync, for a `sending` insert with no Google id, list the tasks in that list updated since the row was written. Exactly one match on title, notes and due: link it. None: send again. More than one: ask the user. No marker text is put in the user's Google task.
- **Conflicts.** Google documents no conditional write (`If-Match`) for Tasks. Before pushing a field, the background process reads the task. If Google's `updated` is newer than the last sync and that field differs from the last synced value, the user picks one (#178). A change in Google between that read and the write can still be overwritten. The next sync shows the result, and the item's history keeps the earlier value.
- **Assistant and rule changes** wait in `pending_changes` as pending and reach Google only after an approval card. Each approved change writes `external_change_approved`.
- **An item never moves between accounts** unless the user chooses it.

## 8. Google's terms that bind the build

- **Limited Use.** Data from these scopes may be used only to provide user-facing features. Humans may not read it except with the user's agreement, for security or for law. This repo's rule already bans putting real mail in issues, PRs or fixtures.
- **No training.** Workspace data may not be used to "create, train, or improve" a machine learning or AI model. #179 must confirm the model account's terms say the provider does not train on inputs.
- **Tokens encrypted at rest**, deletion requests honoured, and protection against prompt injection are required by Google's Workspace developer policy. Sections 5, 6 and TD 2I cover them.
- **Workspace AI Tools Addendum (from 1 Feb 2027).** It applies to any "GWS Access Tool", which includes an "application" or a "service employing an AI model" that gets user data through a Workspace API. Clause 1 says such a tool "must use a Google MCP where the GWS Access Tool is or is driven by an AI Agent, an AI Harness or an AI model or service employing an AI model." Google runs remote MCP servers for Gmail, Calendar and Tasks. The text gives no single-user or personal-use exemption, and does not say whether code that calls the API and then sends filtered text to a model is "driven by" a model. It also bars keeping user data after the tool is disconnected (clause 2(d)), which Section 6 already does. The 1 Feb 2027 date comes from Google's tools-safety page, not from the Addendum text. The verifier also reports that page says internal agentic use cases are not required to use MCP; confirm that wording before relying on it, since whether a single-user app the author builds counts as internal is not settled.
  **Recommended:** assume it applies. Keep the transport behind the connector's `sync()` and `push()`, so the REST calls can be replaced by calls to Google's MCP servers without changing stored data, filters or rules. #173 builds against the fake provider either way. #179 records the position before any real account connects.

## What Google's documentation says

Checked 10 Dec 2026. Quotes are verbatim.

| Rule | Quote | Source |
|---|---|---|
| Testing-mode expiry | An External project in Testing "is issued a refresh token expiring in 7 days, unless the only OAuth scopes requested are a subset of name, email address, and user profile" | [Using OAuth 2.0, refresh token expiration](https://developers.google.com/identity/protocols/oauth2#expiration) |
| Other ways a refresh token ends | "The refresh token has not been used for six months." "The user changed passwords and the refresh token contains Gmail scopes." | Same page |
| Token limit | "a limit of 100 refresh tokens per Google Account per OAuth 2.0 client ID ... creating a new refresh token automatically invalidates the oldest refresh token without warning" | Same page |
| Testing cap | Testing is "limited to a hard cap of 100 test users". Users "see a warning UI indicating the app is in testing" | [OAuth app state overview](https://developers.google.com/identity/protocols/oauth2/production-readiness/overview) |
| Unverified in production | "unverified app warnings (Danger UI) will be displayed to users" and "a hard cap of 100 total users applies" | Same page |
| Personal mode | The quick setup creates a client that "works only for your Google Account and doesn't require app verification" | [Configure the Gmail MCP server](https://developers.google.com/workspace/gmail/api/guides/configure-mcp-server) |
| Personal mode, expiry | Personal mode apps "do not require OAuth app verification, are not subject to the OAuth user cap or 7-day test user token expiration". Once set to Personal, a project cannot switch to External or Internal, and the reverse | [Manage App Audience](https://support.google.com/cloud/answer/15549945) (see "Not verified" below) |
| Personal use | "not shared with anyone else or will be used by fewer than 100 people (all of whom are known personally to you)". Also: sensitive and restricted scopes "can't be used in production apps without review" | [OAuth 2.0 Policies](https://developers.google.com/identity/protocols/oauth2/policies) |
| No verification while testing | "if your app is in the development, testing, or staging phases, verification isn't required", but "a user cap is in effect, and the refresh token lifetime is limited" | [Restricted scope verification](https://developers.google.com/identity/protocols/oauth2/production-readiness/restricted-scope-verification) |
| Gmail scope class | `gmail.readonly` and `gmail.metadata` are listed as Restricted: "These scopes provide wide access to Google user data and require restricted scope OAuth App Verification." `gmail.metadata` is "not the email body" | [Gmail API scopes](https://developers.google.com/workspace/gmail/api/auth/scopes) |
| Calendar and Tasks scopes | `calendar.events.readonly`: "View events on all your calendars." `tasks`: "Create, edit, organize, and delete all your tasks." No class is given | [Calendar scopes](https://developers.google.com/workspace/calendar/api/auth), [Tasks scopes](https://developers.google.com/workspace/tasks/auth) |
| Desktop sign-in | "Always use PKCE". "Custom URI schemes are no longer supported due to the risk of app impersonation." Loopback IP is "the recommended mechanism". "Desktop apps are public clients and cannot keep secrets confidential." "Incremental authorization is not supported for installed apps or devices." | [OAuth for desktop apps](https://developers.google.com/identity/protocols/oauth2/native-app) |
| Revocation | Endpoint `https://oauth2.googleapis.com/revoke`. "Revocation removes all OAuth 2.0 scopes previously granted to a project, invalidating any issued access or refresh tokens for all clients registered under that project." | Same page |
| Granted scopes | "the application must check what scopes are granted by the users and can't assume users grant all requested scopes" | [Granular permissions](https://developers.google.com/identity/protocols/oauth2/resources/granular-permissions) |
| Tasks due date | "Only date information is recorded; the time portion of the timestamp is discarded when setting this field." | [Tasks resource](https://developers.google.com/workspace/tasks/reference/rest/v1/tasks) |
| Tasks has no push | Methods are `clear`, `delete`, `get`, `insert`, `list`, `move`, `patch`, `update`. No `watch` | [Tasks API reference](https://developers.google.com/workspace/tasks/reference/rest) |
| Tasks sync parameters | `updatedMin`, `showDeleted`, `showHidden`. No conditional write is documented | [tasks.list](https://developers.google.com/workspace/tasks/reference/rest/v1/tasks/list) |
| Gmail history | "History records are typically available for at least one week and often longer." Too old returns `HTTP 404` and the client "must perform a full sync" | [Gmail sync guide](https://developers.google.com/workspace/gmail/api/guides/sync) |
| Gmail push | "The Gmail API uses the Cloud Pub/Sub API to deliver push notifications." | [Gmail push](https://developers.google.com/workspace/gmail/api/guides/push) |
| Limited Use | "Limit your use of data to providing or improving user-facing features". "Don't allow humans to read the data, unless" one of the listed cases | [API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy) |
| No AI training, tokens | Prohibits "using user data to create, train, or improve a machine learning or artificial intelligence model". Requires "tokens such as OAuth access and refresh tokens, encrypted at rest" | [Workspace user data and developer policy](https://developers.google.com/workspace/workspace-api-user-data-developer-policy) |
| AI Tools Addendum | "External AI agents or similar access tools accessing Google Workspace data must use Google Workspace MCP servers or the Google Workspace command-line interface." In effect from 1 Feb 2027 | [Workspace tools safety](https://developers.google.com/workspace/tools-safety), [Workspace AI Tools Addendum](https://workspace.google.com/terms/ai-tools) (last modified 24 Nov 2026) |
| Google's MCP servers | Remote servers at `gmailmcp.googleapis.com`, `calendarmcp.googleapis.com` and `tasksmcp.googleapis.com` | [Tasks MCP server](https://developers.google.com/workspace/tasks/guides/configure-mcp-server) |

**Not verified.** `support.google.com` pages refused automated reading. The Personal-mode expiry, user-cap and one-way-choice quotes above come from Google's search index of that page, not from reading it. The Gmail MCP page on `developers.google.com` confirms Personal mode exists and needs no verification. Shin confirms the rest in the console and by the day-8 live check in #180. Google gives no class for the Calendar and Tasks scopes on their API pages. Neither matters while the app is Personal or in Testing.

## Assumptions

- Only Shin uses the prototype, with his own personal Google accounts. No work account connects (work stays off, PRD X-1).
- A Personal project can hold a desktop OAuth client with a loopback redirect. Google's MCP page mentions desktop clients for single-user setups but does not say so for Personal mode outright. If it cannot, use the Testing fallback.
- The shell can carry Google requests through a relay with a per-host, per-path allowlist without a new dependency. The relay is built in #173, since 0009's is not built yet.
- Revoking one token ends every grant to the project for that user, as Google's wording suggests. If it turns out to be per token, rule 6.3 still works and is only more cautious than needed.

## Still open

- **The AI Tools Addendum position**, before any real account connects (#179). If it applies, the transport moves to Google's MCP servers.
- **The model account and its terms**, including no training on inputs (#179).
- **Whether a desktop client fits a Personal project**, settled in #180.
- **How much mail the marking filter drops** once `Confidential` is on. Read the preview counts in the four-week window and tune the list then, never below the PRD X-3 set.

## This changes the spec

Once accepted, a docs follow-up updates:

- TD 2E "Where they run": tokens live in the keychain and only the shell reads them and sends Google requests. The background process builds requests but holds no token.
- TD 2E "Sign-in": replace "As the author understands it ... Check this at the start of M2" with Section 4.
- TD 2E mail steps: the follow-up `dedupe_key` includes the account. The marking list adds Confidential and Secret. Bulk mail means any category other than Primary. The address filter also drops calendar events.
- TD 2E "Settings" and TD 7.2: connector audit records carry no values.
- TD 9, "Connector tokens": read only by the shell.
- TD 15: "Do Gmail testing-mode access and token expiry work as assumed?" is answered by this record. Add the AI Tools Addendum as an open question blocking real data.
- Decision 0009 item 5: the shell may open a loopback listener for one sign-in.
- Decision 0009 item 7 says the model route is for chat only. Mail extraction (#174) also uses it, so item 7 is widened to name it, under the filters in Section 2.

## Consequences

- **#173** builds connections, sign-in, the keychain item, the shell relay and its allowlist, disconnect and settings, all against a fake provider. It may build once this is accepted.
- **#174** builds the filters and extraction as in Section 2, after #175. The marking list is settled by accepting this record.
- **#175** must merge before #174 makes any model call.
- **#176** reads 48 hours of events and applies the address filter. No model call.
- **#177** and **#178** build Section 7 and the delete rules in Section 6, with the crash test and the shell's refusal of an unapproved delete.
- **#179** adds the AI Tools Addendum position and the model account's no-training term to its checks.
- **#180** creates a Personal project per account, or a Testing project if Personal cannot take a desktop client, and runs the day-8 token check.
- **#262** (meeting notes) is not a Google connector. Its token, filters and allowed hosts are not covered here, so it needs an amendment to this record, or its own record, before it is built.
- Every connector PR is `risk:high` (CLAUDE.md rule 4). Real data waits for #179, #195 and Shin's line-by-line review.
