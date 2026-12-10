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

Test: `npm test`.
