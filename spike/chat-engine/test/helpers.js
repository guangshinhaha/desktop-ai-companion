import { createModelAdapter, loadConfig, stubRoute } from "../../../model-adapter/src/index.ts";

export const CONFIG = { route: { kind: "stub" }, ceiling: "official-closed", models: ["stub-small"] };

/** An adapter over `route` (the stub by default), and a copy of every request that reached it. */
export function counted(route = stubRoute()) {
  const calls = [];
  const spy = {
    name: route.name,
    stream: (req) => {
      calls.push({ model: req.model, messages: structuredClone(req.messages) });
      return route.stream(req);
    },
  };
  return { adapter: createModelAdapter(loadConfig(CONFIG), spy), calls };
}

export async function collect(stream) {
  const chunks = [];
  for await (const chunk of stream) chunks.push(chunk);
  return chunks;
}

export const live = () => new AbortController().signal;
