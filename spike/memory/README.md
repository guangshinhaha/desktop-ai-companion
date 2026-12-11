# Memory spike (#256)

Throwaway. Proves the shape in `docs/decisions/0022-persistent-memory.md` on made-up lines. Nothing in
`shell/` or `service/` imports it, and it is not in `scripts/test.sh`. Run it with `cd spike/memory && npm test`.

The extractor is a stub (a few patterns), standing in for the model call. The store is in-memory SQLite
(`node:sqlite`), standing in for the encrypted store. Both sit behind the interfaces in `src/memory.ts`.
