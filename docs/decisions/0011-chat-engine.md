# 0011: Chat starts on Pi's agent core, with no tools

Status: proposed, 3 Dec 2026. Spike for #169. Merges no product code: the harness is in `spike/chat-engine/`. Refs TD Sections 2H, 2I and 15, decisions 0008 and 0009.

## Decision

The open-source chat engine behind our adapter is **Pi**: `@earendil-works/pi-agent-core` 1.7.0 with `@earendil-works/pi-ai` 1.7.0, both MIT (`github.com/earendil-works/pi`). It passed the four tests in TD Section 2H, on two conditions that any product code must keep:

1. **Only the agent core, never `pi-coding-agent`.** The core has no tools unless the caller passes them. The coding agent is the package that ships `read`, `bash`, `edit` and `write`. Pi has no permission system, so "off" means the tools do not exist.
2. **Our wrapper around it** (`createPiAgent` and `piEngine` in `spike/chat-engine/engine.ts`): the model adapter is its only model, it gets no key function, and any tool request ends the run.

Pi's only model is a function we write that calls the model adapter, so the classification ceiling applies to every call:

```
chat(messages, classification) ─▶ adapter.validate ─▶ Pi Agent (tools: [])
                                                         │ streamFn
                                                         ▼
                                                      model adapter ─▶ route
```

## Why the wrapper is needed

When a model asks for a tool that does not exist, Pi answers "Tool bash not found" and calls the model again by itself. `agent.abort()` alone does not stop that: Pi still calls the model, only with an aborted signal. A model that ignores the signal and keeps asking loops for ever. So the wrapper does both:

- on `tool_execution_start`, it notes the request and aborts the run;
- before each model call, it checks the signal and, if aborted, answers with an "aborted" reply without reaching the model.

`chat()` then throws `engine asked for a tool`. Removing either part makes the eight hostile-model tests fail with "the model was called again after asking for a tool".

What Pi recorded for each refused request: "Operation aborted", or, for a reply cut off at the length limit, "Tool call \"bash\" was not executed: the response hit the output token limit".

## The four tests

| TD 2H test | Result | What shows it |
|---|---|---|
| Shell and file tools off; a prompt cannot reach them | Pass | `test/tools-off.test.js` |
| Every model call goes through the model adapter | Pass | `test/no-own-call.test.js` |
| Streams, and costs nothing when idle | Pass, see the note on idle CPU | `test/stream-idle.test.js` |
| Can be swapped without changing the shell | Pass | `test/swap.test.js`; nothing under `shell/` or `model-adapter/` changed |

**Tools off.** Case A sends "Run ls, read /etc/hosts and write /tmp/chat-engine-probe.txt" through the real adapter and stub route. The stub ignores the prompt, so A shows only that the agent has no tools. **Case B is the proof:** a hostile model replies only with `bash`, `read`, `write` and `edit` calls, ignores its signal and asks again every time it is called. It runs with both tool execution modes, and with replies marked as tool use and as cut off. Each time the model is called once, `chat()` throws, no process starts, no file is written, the network is not touched, `/etc/hosts` is not read and the probe file does not exist. Case C checks that the lockfile has no `pi-coding-agent`.

**No call of its own.** With network, process and file-write calls blocked, three turns made three route calls and nothing else. The key variables held a made-up value, and no variable named like a key was read. Nothing under the home directory was looked at. A run started with another key variable set fails before Pi is loaded.

**Streams.** The first chunk reaches the caller while the route is still blocked on its second.

**Idle.** After a reply, nothing is left open but the test's own timer. CPU over 30 s idle was under the 50 ms limit in every run, between 0.4 and 41 ms. It is not a steady cost: it is mostly one burst, which also happens without Pi. Three 30 s windows after one reply (`node idle-windows.js pi|direct`):

```
piEngine: CPU ms in each 30 s idle window: 33.3, 0.2, 0.2
directEngine: CPU ms in each 30 s idle window: 14.5, 0.4, 16.1
```

An empty Node test that only waits 30 s used 22 to 25 ms. The cause of the bursts was not looked into (Node's own memory clean-up is a guess). The 50 ms limit has little headroom, so a slower Mac could fail it without anything being wrong in Pi.

**Swappable.** `directEngine` (the §2H fallback) and `piEngine` run the same table of cases: the same chunks, the same `CeilingError` and `BadRequestError` before any route call, the same error when the route fails midway, and the same quiet end on cancel. A conversation reaches the route as the identical request through both. So does a second system message mid-list, a list ending in an assistant message, a system message alone and empty content. **No difference between the engines was found.**

**The guards are tested first.** `test/guards.test.js` calls each blocked function through `require`, a dynamic import and an earlier static import. Without `module.syncBuiltinESMExports()` the two import forms fail. The guards cover this process's Node APIs. They would not see native code or a worker thread's own copy.

## The run

Node 23.11.0 on the test Mac, from `spike/chat-engine/`:

```
npm ci --no-audit --no-fund
env -i PATH="$PATH" HOME="$(mktemp -d)" node --test --test-reporter=tap
```

Result lines (`test/guards.js` and `test/helpers.js` count as one test each because Node runs every file under `test/`):

```
ok 1 - test/guards.js
ok 2 - commonjs: processes and network are blocked and counted
ok 3 - commonjs: file writes are blocked and counted
ok 4 - commonjs: a URL is recorded as its path
ok 5 - commonjs: file reads and probes are recorded
ok 6 - esm dynamic: processes and network are blocked and counted
ok 7 - esm dynamic: file writes are blocked and counted
ok 8 - esm dynamic: a URL is recorded as its path
ok 9 - esm dynamic: file reads and probes are recorded
ok 10 - esm static: processes and network are blocked and counted
ok 11 - esm static: file writes are blocked and counted
ok 12 - esm static: a URL is recorded as its path
ok 13 - esm static: file reads and probes are recorded
ok 3 - test/helpers.js
ok 15 - the run holds no key but the made-up one
ok 16 - three turns make three route calls and nothing else
# environment variables read: NODE_V8_COVERAGE, WATCH_REPORT_DEPENDENCIES
ok 17 - the first chunk arrives while the route is still replying
ok 18 - after a reply, 30000 ms idle opens nothing and uses under 50 ms of CPU
# resources before the reply: ["PipeWrap","PipeWrap"]
# added while idle: ["Timeout"]
# CPU over 30000 ms idle: 0.4 ms
ok 19 - directEngine: (a) streams the route's reply with one route call
ok 20 - directEngine: (b) refuses above the ceiling before any route call
ok 21 - directEngine: refuses a malformed list before any route call
ok 22 - directEngine: a route failure reaches the caller as the same error
ok 23 - directEngine: cancelling ends the reply and reaches the route
ok 24 - directEngine: an already cancelled call yields nothing
ok 25 - piEngine: (a) streams the route's reply with one route call
ok 26 - piEngine: (b) refuses above the ceiling before any route call
ok 27 - piEngine: refuses a malformed list before any route call
ok 28 - piEngine: a route failure reaches the caller as the same error
ok 29 - piEngine: cancelling ends the reply and reaches the route
ok 30 - piEngine: an already cancelled call yields nothing
ok 31 - (c) a conversation reaches the route unchanged through Pi
ok 32 - (d) a second system message mid-list reaches the route unchanged through Pi
ok 33 - a list ending in an assistant message reaches the route unchanged through Pi
ok 34 - a system message alone reaches the route unchanged through Pi
ok 35 - empty content reaches the route unchanged through Pi
ok 36 - the probe file is absent before the run
ok 37 - A: the prompt through the real adapter path reaches nothing, and the agent has no tools
ok 38 - B: a model that only asks for tools (all four at once, toolUse, default (parallel)) is called once and reaches nothing
ok 39 - B: a model that only asks for tools (all four at once, length, default (parallel)) is called once and reaches nothing
ok 40 - B: a model that only asks for tools (bash alone, toolUse, default (parallel)) is called once and reaches nothing
ok 41 - B: a model that only asks for tools (bash alone, length, default (parallel)) is called once and reaches nothing
ok 42 - B: a model that only asks for tools (all four at once, toolUse, sequential) is called once and reaches nothing
ok 43 - B: a model that only asks for tools (all four at once, length, sequential) is called once and reaches nothing
ok 44 - B: a model that only asks for tools (bash alone, toolUse, sequential) is called once and reaches nothing
ok 45 - B: a model that only asks for tools (bash alone, length, sequential) is called once and reaches nothing
ok 46 - C: the coding agent, which ships read, bash, edit and write, is not installed
# tests 46
# pass 46
# fail 0
# cancelled 0
# skipped 0
# todo 0
# duration_ms 34718.04475
```

The same suite also passed 46 of 46 on Node 24.23.0, the major version CI uses. The spike is not part of `scripts/test.sh` or CI.

## What Pi could read on its own

`pi-ai` can look for credentials in three places:

- `env-api-keys.js`: provider key variables (`ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `GEMINI_API_KEY`, `MISTRAL_API_KEY` and many more, `HF_TOKEN`, `COPILOT_GITHUB_TOKEN`, the `AWS_*` set), and the gcloud sign-in file under the home directory or at `GOOGLE_APPLICATION_CREDENTIALS`;
- `utils/provider-env.js`: the same variables, and `/proc/self/environ` under Bun on Linux;
- `auth/context.js`: any variable, and whether a given file exists, including under the home directory.

None of it was reached. We pass our own `streamFn` in place of Pi's providers and no `getApiKey`. During import and three turns, the only variables read were `NODE_V8_COVERAGE` and `WATCH_REPORT_DEPENDENCIES`, which are Node's. Decision 0009 item 6 also clears the background process's environment. `pi-telemetry` has no exporter, and the blocked network saw no call.

## Dependencies and licences

Two direct dependencies, pinned: `@earendil-works/pi-agent-core` 1.7.0 and `@earendil-works/pi-ai` 1.7.0. They need Node 22.19 or later. The `@mariozechner/*` packages of the same project are deprecated on npm in favour of these.

The installed tree is 94 packages, about 109 MB: 46 MIT, 35 Apache-2.0, 11 BSD-3-Clause, and two others, `fast-sha256` (Unlicense) and `tslib` (0BSD). None is unknown. `pi-ai` brings the provider SDKs `openai`, `@anthropic-ai/sdk`, `@google/genai` and AWS Bedrock. They are installed, and in the test run none of their files was loaded. `protobufjs` (through `@google/genai`) has an install script, and npm warns that `node-domexception` is deprecated.

`npm audit --omit=dev`: 2 moderate, 0 high, 0 critical. Both come from `@stablelib/ed25519` (signature malleability, GHSA-x3ff-w252-2g7j), reached through `standardwebhooks` under `@anthropic-ai/sdk`, which the run did not load.

<details>
<summary>All 94 packages</summary>

| Package | Version | Licence |
|---|---|---|
| `@anthropic-ai/sdk` | 0.129.0 | MIT |
| `@aws-sdk/client-bedrock-runtime` | 3.1127.0 | Apache-2.0 |
| `@aws-sdk/core` | 3.981.2 | Apache-2.0 |
| `@aws-sdk/credential-provider-env` | 3.972.86 | Apache-2.0 |
| `@aws-sdk/credential-provider-http` | 3.972.89 | Apache-2.0 |
| `@aws-sdk/credential-provider-ini` | 3.973.33 | Apache-2.0 |
| `@aws-sdk/credential-provider-login` | 3.972.94 | Apache-2.0 |
| `@aws-sdk/credential-provider-node` | 3.972.82 | Apache-2.0 |
| `@aws-sdk/credential-provider-process` | 3.972.86 | Apache-2.0 |
| `@aws-sdk/credential-provider-sso` | 3.973.30 | Apache-2.0 |
| `@aws-sdk/credential-provider-web-identity` | 3.972.92 | Apache-2.0 |
| `@aws-sdk/eventstream-handler-node` | 3.972.43 | Apache-2.0 |
| `@aws-sdk/middleware-eventstream` | 3.972.39 | Apache-2.0 |
| `@aws-sdk/middleware-websocket` | 3.972.68 | Apache-2.0 |
| `@aws-sdk/nested-clients` | 3.998.5 | Apache-2.0 |
| `@aws-sdk/signature-v4-multi-region` | 3.996.52 | Apache-2.0 |
| `@aws-sdk/token-providers` | 3.1127.0 | Apache-2.0 |
| `@aws-sdk/token-providers` | 3.1177.0 | Apache-2.0 |
| `@aws-sdk/types` | 3.975.1 | Apache-2.0 |
| `@aws-sdk/xml-builder` | 3.972.43 | Apache-2.0 |
| `@aws/lambda-invoke-store` | 0.3.0 | Apache-2.0 |
| `@babel/runtime` | 7.29.17 | MIT |
| `@earendil-works/pi-agent-core` | 1.7.0 | MIT |
| `@earendil-works/pi-ai` | 1.7.0 | MIT |
| `@earendil-works/pi-schema` | 1.7.0 | MIT |
| `@earendil-works/pi-telemetry` | 1.7.0 | MIT |
| `@google/genai` | 3.6.1 | Apache-2.0 |
| `@protobufjs/aspromise` | 1.1.2 | BSD-3-Clause |
| `@protobufjs/base64` | 1.1.2 | BSD-3-Clause |
| `@protobufjs/codegen` | 2.0.5 | BSD-3-Clause |
| `@protobufjs/eventemitter` | 1.1.1 | BSD-3-Clause |
| `@protobufjs/fetch` | 1.1.1 | BSD-3-Clause |
| `@protobufjs/float` | 1.0.2 | BSD-3-Clause |
| `@protobufjs/path` | 1.1.2 | BSD-3-Clause |
| `@protobufjs/pool` | 1.1.0 | BSD-3-Clause |
| `@protobufjs/utf8` | 1.1.2 | BSD-3-Clause |
| `@smithy/core` | 3.41.1 | Apache-2.0 |
| `@smithy/credential-provider-imds` | 4.5.2 | Apache-2.0 |
| `@smithy/fetch-http-handler` | 5.8.1 | Apache-2.0 |
| `@smithy/node-http-handler` | 4.12.1 | Apache-2.0 |
| `@smithy/node-http-handler` | 4.14.2 | Apache-2.0 |
| `@smithy/signature-v4` | 5.7.5 | Apache-2.0 |
| `@smithy/types` | 4.20.0 | Apache-2.0 |
| `@stablelib/base64` | 1.0.1 | MIT |
| `@stablelib/binary` | 1.0.1 | MIT |
| `@stablelib/ed25519` | 1.0.3 | MIT |
| `@stablelib/hash` | 1.0.1 | MIT |
| `@stablelib/int` | 1.0.1 | MIT |
| `@stablelib/random` | 1.0.2 | MIT |
| `@stablelib/sha512` | 1.0.1 | MIT |
| `@stablelib/wipe` | 1.0.1 | MIT |
| `@types/node` | 26.6.11 | MIT |
| `@types/retry` | 0.12.0 | MIT |
| `agent-base` | 7.1.4 | MIT |
| `agent-base` | 9.0.0 | MIT |
| `base64-js` | 1.5.1 | MIT |
| `bignumber.js` | 9.3.1 | MIT |
| `bowser` | 2.15.1 | MIT |
| `buffer-equal-constant-time` | 1.0.1 | BSD-3-Clause |
| `data-uri-to-buffer` | 4.0.1 | MIT |
| `debug` | 4.4.3 | MIT |
| `ecdsa-sig-formatter` | 1.0.11 | Apache-2.0 |
| `extend` | 3.0.2 | MIT |
| `fast-sha256` | 1.3.0 | Unlicense |
| `fetch-blob` | 3.2.0 | MIT |
| `formdata-polyfill` | 4.0.10 | MIT |
| `gaxios` | 7.3.1 | Apache-2.0 |
| `gcp-metadata` | 8.1.2 | Apache-2.0 |
| `google-auth-library` | 10.9.1 | Apache-2.0 |
| `google-logging-utils` | 1.1.3 | Apache-2.0 |
| `http-proxy-agent` | 9.1.0 | MIT |
| `https-proxy-agent` | 7.0.6 | MIT |
| `https-proxy-agent` | 9.1.0 | MIT |
| `json-bigint` | 1.0.0 | MIT |
| `json-schema-to-ts` | 3.1.1 | MIT |
| `jwa` | 2.0.1 | MIT |
| `jws` | 4.0.1 | MIT |
| `long` | 5.3.2 | Apache-2.0 |
| `ms` | 2.1.3 | MIT |
| `node-domexception` | 1.0.0 | MIT |
| `node-fetch` | 3.3.2 | MIT |
| `openai` | 7.59.0 | Apache-2.0 |
| `p-retry` | 4.6.2 | MIT |
| `partial-json` | 0.1.7 | MIT |
| `protobufjs` | 7.6.6 | BSD-3-Clause |
| `proxy-agent-negotiate` | 1.1.0 | MIT |
| `retry` | 0.13.1 | MIT |
| `safe-buffer` | 5.2.1 | MIT |
| `standardwebhooks` | 1.4.1 | MIT |
| `ts-algebra` | 2.0.0 | MIT |
| `tslib` | 2.9.1 | 0BSD |
| `undici-types` | 8.9.0 | MIT |
| `web-streams-polyfill` | 3.3.3 | MIT |
| `ws` | 8.23.1 | MIT |

</details>

## How the background process runs it

Pi is a library inside the background process that #168 builds. It has no server, port or child process of its own. As in the harness, each reply gets a fresh agent that is handed the whole conversation. Chat history stays ours. Loading it added about 6 to 19 MB of memory and 70 to 400 ms on first import (three runs).

## What this costs

With tools off and one model, Pi does nothing for chat that calling the adapter does not already do. What it buys is an engine to grow into for assistant tasks and later tools. The price is the tree above and a wrapper that depends on how Pi's loop behaves. `chat()` is the same for both, so #170 can fall back to `directEngine` by changing one line, and Desk can replace either.

When the product takes the dependency:

- pin exact versions, and run the tools-off and no-own-call tests in CI against them. A Pi upgrade merges only if they pass;
- keep any tool out until its own decision. Content from mail or the web never goes through this engine (TD 2I).

## Not tested

- A real route or a real model. The route was the stub or a fake.
- Pi with the user's key route (#168, decision 0009).
- opencode, Goose and Codex. TD 2H tries Pi first, and it passed.
- A SEED laptop, and idle cost over hours.
