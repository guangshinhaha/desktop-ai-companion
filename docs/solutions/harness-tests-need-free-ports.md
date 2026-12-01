# harness tests fail with EADDRINUSE or ECONNREFUSED when two runs overlap

**Problem:** two `cd harness && npm test` runs at the same time produce failures such as "another process listening on the port", or `ECONNREFUSED 127.0.0.1:3951` once the first run stops its server.
**Cause:** `harness/test/runner.test.ts` hardcoded port `3951`. The second run's stand-in died on EADDRINUSE, but the child was spawned with `stdio: "ignore"`, so the error was hidden. Readiness polled `/healthz`, so the second run accepted the first run's server.
**Fix:** a test that starts a server must:
1. take a free port: listen on `127.0.0.1:0`, read the port, close it, then pass that port to the child;
2. treat readiness as a "listening" line from its own child only, not a health check that anyone on the port can answer;
3. fail with the child's stderr if the child exits or never becomes ready, rather than going on against a server it does not own.
Don't spawn the child with `stdio: "ignore"`.
**Seen in:** #121, PR #205.
