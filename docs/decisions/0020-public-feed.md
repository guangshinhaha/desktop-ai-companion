# 0020: The public feed (prototype build)

Status: accepted for the prototype build only, made-up data only (issue #181, part of epic #159). Amends TD 2D and 3.3. Refs #181.

## Decision

The prototype's Feed view shows `update` items made from public RSS and Atom feeds the user picks. Up to 5 new articles a day appear as cards in all. A card can be opened, snoozed, dismissed or discussed. It expires 14 days after it was added and never notifies.

## What was decided

- **The shell fetches, not the background process.** TD 2D and 3.3 said the background process. But `service/` holds no network access by design, and a test (`nothing main.ts loads can open a socket`) pins that. A fetch there would weaken it for the process that handles chat. The shell already has the HTTPS client. TD 2D and 3.3 now say so.
- **Public https addresses only.** The user types the address, so it is checked before every request, redirects included (followed by hand, at most 3): https, no user name or password, a host name with a dot that is not an IP address, `localhost`, `.local` or `.internal`. The check that the name resolves to a public address sits inside the connection, in the resolver, so a name cannot resolve one way for the check and another for the request. No proxy, no cookies, a 15 second timeout per request and a 2 MB body cap. Certificates are checked against the Mac's own trust store (`ureq`'s `platform-verifier` feature, which adds `rustls-platform-verifier` and the packages it needs to `Cargo.lock`), not a bundled list, because a network that re-signs TLS fails every site otherwise while the Mac itself trusts the gateway. A certificate the Mac does not trust says so, and is not called a timeout.
- **Parser: `quick-xml` and `time`.** Both are already in `Cargo.lock` through Tauri; adding them as direct dependencies adds no package. `quick-xml` 0.42 does not expand a custom entity, and the DOCTYPE is never read. Only the five XML entities, numeric references and `nbsp` resolve in the XML. UTF-8 only. After the tags are stripped, HTML entities in a field (numeric and the common named ones) are decoded once, so a WordPress feed does not show `&#8217;`.
- **Classification: `personal`.** The prototype route accepts `personal` and `synthetic` only. A real article is not synthetic, and which sources someone follows is about them. No gate changes. The only model route today is the mock, so discussed text stays on the Mac.
- **Daily limit: 5 across all sources**, per local day. Sources are taken in turn, newest first within each. An entry over the limit waits, and goes in on a later day if it is still under 14 days old. A repeat uses none of the 5.
- **Fetch when the Feed opens, at most once a day per source.** Nothing fetches at launch, on wake or on a timer. A timer or a launch fetch would break the idle rule. A source that failed is tried again the next time the Feed opens.
- **Sources only, no topics; the feed's own excerpt, no model summary.** Done when asks for neither, and the only model is a mock.
- **Act means Open.** It opens the article in the browser and marks the card done, with Undo. The web view sends only the card's id. The shell reads the link from its store, checks it is http or https again, and opens it with `/usr/bin/open`.
- **Updates stay out of Today and live Tasks.** Five a day would bury the proposals that need an answer. A closed update is under Closed in Tasks, where its Undo is.
- **Discuss sends nothing until you ask a question,** and the discussion is its own conversation: it starts with no earlier messages and stopping clears them. Article text never reaches a chat that can suggest a to-do. The service answers in a discuss mode with its own system message that has no suggestion format, and any suggestion that comes back is thrown away. The classification and the article text are read from the store, never from the web view. Discuss and Stop discussing do nothing while a reply is arriving.

## How long text is kept

- Excerpts go at 14 days, whatever the card's state, and when the item is purged.
- A card's title and link stay in the encrypted store after it closes, like any item's, because nothing calls the 90-day purge yet. Open goes to the feed's own link, stored as the parsed address (a non-ASCII host becomes punycode, and the path and query are percent-encoded). The dedupe key is a SHA-256 of a normalised form of it (only `utm_` parameters removed; the rest of the query and the fragment stay, so two release notes that differ by fragment are two cards), so a purged row keeps no list of what was read.
- A discussion's questions and replies are saved in chat history, as chat is. The article's text put in front of the first question is not.

## What stays the same

- Officer builds have no Feed, no `feed_*` command, no `chat_discuss` and no new table. The 14-day expiry and the no-notification rule for updates compile in both builds.
- No account, token or key is involved. The repository holds no real feed content.

## Review

This is a High-risk PR under CLAUDE.md (it adds a network fetch from the device and text from outside content). While the prototype uses made-up data it may merge on passing checks and an independent strong-model review; Shin reviews it line by line later, from the list in #195.
