import type { Gate } from "./config.ts";

/**
 * True only when `requested` is cleared by the gate. Unknown counts as above (decision 0003.5).
 * ladder: a known level at or below the ceiling. set: a named level (an order means nothing there).
 */
export function withinCeiling(gate: Gate, requested: unknown): boolean {
  if (typeof requested !== "string") return false;
  if (gate.kind === "set") return gate.accept.includes(requested);
  const r = gate.levels.indexOf(requested);
  const c = gate.levels.indexOf(gate.ceiling);
  return r >= 0 && c >= 0 && r <= c;
}

/** True when the gate knows the level at all (cleared or not). Only used to pick a safe log field. */
export function knownLevel(gate: Gate, requested: unknown): requested is string {
  if (typeof requested !== "string") return false;
  return gate.kind === "set" ? gate.accept.includes(requested) : gate.levels.includes(requested);
}

/** What a refusal tells the caller the route is cleared for. */
export function gateLabel(gate: Gate): string {
  return gate.kind === "set" ? gate.accept.join(",") : gate.ceiling;
}
