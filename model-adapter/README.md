# model-adapter

The one place a model call is made (decision 0003, TD 3.3 and 9). Built ahead of the
companion service (#29). `service/` imports it by path (the prototype's stdin/stdout process, #219), and the
officer's `createChatHandler` and `createRecoverHandler` are mounted behind the sign-in check later. Moving this
folder into `service/` is a separate change.

- The route, gate and models are config (`src/config.ts`), copied and frozen when loaded (#87). Changing route is a config change.
- The gate is an officer ladder with a ceiling, or, for the prototype only, a set of accepted levels
  (`personal`, `synthetic`). A ladder cannot hold those two, and `configFromEnv` refuses a set.
- Only a stub route (and the prototype's mock) exists until #19 names the real one. Nothing real leaves the device.
- Both handlers answer only their own exact path (404), POST (405), with no `Origin` header (403) and
  `application/json` (415). A repeated top-level key is 400. The route gets only each message's `role` and
  `content`. None of this is sign-in (#29).
- Above the ceiling, or an unknown classification, is refused with 403. Never downgraded.
- `POST /recover` (`src/recover.ts`, TD 5.4): ceiling first, then the request's shape, then the route's
  `recover`. Only a well-formed `act`, `retry` or `ask_officer` answer is passed on; anything else is 502.
  The stub route answers `ask_officer`. The executor checks every answer again against the live window.
- Logs hold metadata only (`src/log.ts`). Request and reply text never reaches a log.
- `test/no-client-creds.test.js` fails if `shell/` or `executor-macos/` holds a model
  credential or a direct model URL.

Run the tests: `npm test`. There is no server entry yet; the service wires `createChatHandler` into its HTTP stack.
