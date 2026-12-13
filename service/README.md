# service

The prototype's local background process (#219, decisions 0009 and 0011). It is the model adapter
(`../model-adapter`, imported by path) with a mock route, behind stdin and stdout.

- No port, no environment, no key. It holds no listening socket and reads nothing from the environment.
- The shell starts it on the first chat and it stops when idle (`--idle-ms=N`, default 300000) or when stdin ends.
- Classification gate: only `personal` and `synthetic`. Recovery requests are refused (`not_on_this_route`).
- The reply always says it is a mock. Sending to a provider with the user's own key is #168.

## Framing

One JSON object per line, UTF-8, one request at a time.

```
{"id":1,"method":"chat","params":{"classification":"synthetic","messages":[{"role":"user","content":"..."}]}}
{"id":1,"text":"..."}            (zero or more)
{"id":1,"done":true}             or  {"id":1,"error":{"kind":"above_ceiling"|"bad_request"|"route_failed"|"not_on_this_route"}}
```

A line over 1,000,000 bytes, invalid UTF-8, invalid JSON, a repeated top-level key (a key repeated inside `params` is not checked: the last value wins), or a request without an integer `id`
gets one `{"id":null,"error":{"kind":"bad_request"}}` line, and the process exits 1. It does not try to resync;
the shell starts a fresh process on the next turn.

## Gmail follow-ups (`gmail_sync`, #174)

Code: `src/gmail.ts` (the run), `src/gmail-filters.ts` (address, marking and bulk filters), wired in `src/main.ts`.
Filters run in code, on every in-window message of a thread, before any model call; one failure drops the thread.
The model has no tools and its reply is data: one JSON object of four keys, whose `quote` appears in the mail, or
nothing is made. Mail text, addresses and subjects are never logged; stderr carries metadata only. The process holds
no Google token: every Google request and every address hash goes through the shell (`ask`).

Request (shell to service):

```
{"id":N,"method":"gmail_sync","params":{"connection":"c<32 hex>","self_hash":hex|null,"since":secs,"after":secs,
  "user_domains":[...],"confirmed":bool,"only_digests":[hex]|null,
  "threads":{"<threadId>":{"item":int,"last_internal_ms":int}},"limit":int}}
```

`since` is the read window: a message before it is never read. `after` (default `since`, never below it) only starts
the list query. Unconfirmed runs make no model call and return a preview (up to 5 candidate texts, with digests).
With `only_digests` set, only a previewed thread is sent.

While it runs, every line to the shell carries `"id":N`; the shell answers on stdin with lines that carry no `id`:

```
{"id":N,"ask":{"seq":K,"line":<what Relay::handle takes: a Google GET, or {"hash":[addr,...]}>}}
                                              <- {"answer":K,"reply":{"ok":true,"status":200,"body":"..."} | {"ok":true,"hashes":[hex|null,..]} | {"ok":false,"error":"..."}}
{"id":N,"ask":{"seq":K,"model":"begin"}}      <- {"answer":K,"go":true} | {"answer":K,"refused":"stopped"|"capped"|"store","resumes_at":int|null}
{"id":N,"ask":{"seq":K2,"model":"end"}}       <- {"answer":K2,"kept":true} | {"answer":K2,"refused":"stopped"}
                                              <- {"stop":true}   (any time during the call: abort it; "end" is still sent)
{"id":N,"result":{preview,proposals,notes,cursor,stopped,resumes_at,counts}}
{"id":N,"done":true}
```

A reply the shell did not keep is dropped unread. A proposal is `{thread,message,what,owed_by:"me"|"them",due,quote,
from_name,from_hash,internal_ms}` (`internal_ms` is the newest in-window message of the thread); a note is
`{item,who:"you"|"them",message,internal_ms}`. At most 10 model calls and `limit` (1 to 100) threads a run. Threads are
handled oldest first, and `cursor` is the newest time (seconds) of the last thread handled before anything was left
waiting (the shell feeds it back as `after`). One request runs at a time: a second `method` line while one runs ends
the process, like any framing error. Bad params give `{"id":N,"error":{"kind":"bad_request"}}` and the process goes on.


## Meeting notes (`notes_sync`, #262)

Code: `src/notes.ts` (the run), reusing `textDrop` from `src/gmail-filters.ts`, wired in `src/main.ts`. Same shape as
`gmail_sync`: the process holds no key, lists and reads notes only by asking the shell, runs the address and marking
filters on the title, the text and every attendee before any model call, and asks the model one note at a time through
the shell's gate. The reply is data: `{"items":[...]}`, at most 8 items, each with a quote that appears in the note.

Request: `{"id":N,"method":"notes_sync","params":{"connection","since","after","user_domains","confirmed","only_digests","known":{"<note>":ms},"limit"}}`.
Asks (`line`): `{"connection":C,"notes":"list","after_ms":ms}` and `{"connection":C,"notes":"get","id":"<note>"}`; `model: "begin"|"end"` as for mail.
Result: `{preview,proposals:[{note,what,owed_by,who,due,quote}],sources:[{note,title,at}],seen:[{note,at}],cursor_ms,stopped,resumes_at,counts}`.
Note text and addresses are never logged; stderr carries metadata only.

Test: `npm test`.
