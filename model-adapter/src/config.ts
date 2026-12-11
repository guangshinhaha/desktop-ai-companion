// Adapter config: the route, its classification gate and its models (decision 0003).
// The real route is unknown until #19; the stub kind (officer) and the mock kind (prototype) exist.

export const DEFAULT_LEVELS = ["official-open", "official-closed", "restricted", "confidential", "secret"] as const;

/** The two levels only the prototype uses (decision 0009). An officer ladder never contains them. */
export const PROTOTYPE_LEVELS = ["personal", "synthetic"] as const;

export type RouteConfig = { kind: "stub" } | { kind: "mock" } | { kind: "own-key" };

/**
 * What the route is cleared for.
 * ladder: the officer ladder, lowest first; a level is cleared if it is at or below the ceiling.
 * set: the prototype; a level is cleared only if it is named (a set check, not an order).
 */
export type Gate =
  | { readonly kind: "ladder"; readonly levels: readonly string[]; readonly ceiling: string }
  | { readonly kind: "set"; readonly accept: readonly string[] };

export type AdapterConfig = {
  readonly route: RouteConfig;
  readonly gate: Gate;
  /** Models available on the route. The first is the default. */
  readonly models: readonly string[];
};

const isLevelList = (v: unknown): v is string[] => Array.isArray(v) && v.length > 0 && v.every((l) => typeof l === "string" && l.length > 0) && new Set(v).size === v.length;

/** Copies and freezes what it is given: the caller keeps no handle on the loaded config (#87). */
export function loadConfig(raw: unknown): AdapterConfig {
  if (typeof raw !== "object" || raw === null) throw new Error("adapter config must be an object");
  const c = raw as Record<string, unknown>;
  const rawRoute = c.route as { kind?: unknown } | undefined;
  const kind = rawRoute?.kind;
  if (!rawRoute || (kind !== "stub" && kind !== "mock" && kind !== "own-key")) throw new Error("adapter config: route.kind must be 'stub' (or 'mock' or 'own-key' on the prototype) until #19 names a real route");
  const models = Array.isArray(c.models) ? c.models.slice() : c.models;
  if (!Array.isArray(models) || models.length === 0 || !models.every((m) => typeof m === "string" && m.length > 0)) {
    throw new Error("adapter config: models must be a non-empty list of strings");
  }
  let gate: Gate;
  if (c.accept !== undefined) {
    if (c.levels !== undefined || c.ceiling !== undefined) throw new Error("adapter config: accept cannot be combined with levels or ceiling");
    const accept = Array.isArray(c.accept) ? c.accept.slice() : c.accept;
    if (!isLevelList(accept) || !accept.every((l) => (PROTOTYPE_LEVELS as readonly string[]).includes(l))) {
      throw new Error("adapter config: accept must be a non-empty list drawn from personal and synthetic");
    }
    if (kind !== "mock" && kind !== "own-key") throw new Error("adapter config: a set gate needs the mock or own-key route");
    gate = Object.freeze({ kind: "set", accept: Object.freeze(accept) });
  } else {
    if (kind !== "stub") throw new Error("adapter config: the mock and own-key routes need a set gate (accept)");
    const levels = c.levels === undefined ? [...DEFAULT_LEVELS] : Array.isArray(c.levels) ? c.levels.slice() : c.levels;
    if (!isLevelList(levels)) throw new Error("adapter config: levels must be a non-empty list of distinct strings");
    if (levels.some((l) => (PROTOTYPE_LEVELS as readonly string[]).includes(l))) throw new Error("adapter config: an officer ladder cannot contain personal or synthetic");
    if (typeof c.ceiling !== "string" || !levels.includes(c.ceiling)) throw new Error("adapter config: ceiling must be one of levels");
    gate = Object.freeze({ kind: "ladder", levels: Object.freeze(levels), ceiling: c.ceiling });
  }
  return Object.freeze({ route: Object.freeze({ kind }) as RouteConfig, gate, models: Object.freeze(models) });
}

/**
 * Read config from COMPANION_MODEL_CONFIG (JSON). No default ceiling: a missing config refuses to start.
 * This is the officer HTTP path, so it never takes a set gate or the mock route: only service/ builds those, in code.
 */
export function configFromEnv(env: Record<string, string | undefined>): AdapterConfig {
  const text = env.COMPANION_MODEL_CONFIG;
  if (!text) throw new Error("COMPANION_MODEL_CONFIG is not set");
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    throw new Error("COMPANION_MODEL_CONFIG is not valid JSON");
  }
  const cfg = loadConfig(parsed);
  if (cfg.gate.kind !== "ladder" || cfg.route.kind !== "stub") throw new Error("COMPANION_MODEL_CONFIG: the set gate and the mock and own-key routes are for the prototype only");
  return cfg;
}
