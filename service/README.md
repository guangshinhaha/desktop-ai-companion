# service

The prototype's local background process (#219, decisions 0009 and 0011). It is the model adapter
(`../model-adapter`, imported by path) with a mock route, behind stdin and stdout.

- No port, no environment, no key. It holds no listening socket and reads nothing from the environment.
- The shell starts it on the first chat and it stops when idle (`--idle-ms=N`, default 300000) or when stdin ends.
- Classification gate: only `personal` and `synthetic`. Recovery requests are refused (`not_on_this_route`).
- Without a route in the request the reply says it is a mock. With one (`params.route`, #168) the reply comes from the
  user's own provider, but this process still sends nothing and holds no key: see "Own key" below.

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

## Own key (#168, decision 0009)

A chat request may carry `"route":{"provider":"anthropic"|"openai","model":"..."}`, added only by the shell when the user
has set a key. Anything else in `route` is `bad_request`. The classification gate is checked first, so a request above it
is refused with no `call` frame. Recovery has no route here.

```
{"id":1,"call":{"body":{...}}}                  the request body; the shell checks it, adds the address and the key, and sends it
{"id":1,"call":{"status":200}}                  the shell's answer: 200, another status, or 0 when the provider did not answer
{"id":1,"call":{"data":"one line of the reply"}}   zero or more, only after a 200
{"id":1,"call":{"end":true}}  or  {"id":1,"call":{"failed":true}}
```

One call per turn. The reply is complete only after `message_stop` (Anthropic) or `[DONE]` or a finish reason
(OpenAI-compatible); a reply that ends sooner, an error event or a non-200 status ends the turn with `route_failed`.
The shell may still be sending lines and `end` after the reply is complete: a `call` frame with an id at or below the last
turn's is dropped. Any other frame out of place ends the process like a bad line. If stdin ends during a call, the call
fails, the queued turns finish and the process exits. The idle clock runs only while no turn is open.

Test: `npm test`.
