// Spike for #256. A MemoryStore adapter, an automatic extract/promote/recall loop on top of it, and a
// SQLite implementation. Made-up data only. Nothing here is product code.
import { DatabaseSync } from "node:sqlite";

/** Lowest to highest. A memory is fed to a chat at the same level or lower. Unknown counts as above all. */
export type Ladder = readonly string[];

export type Candidate = { slot: string; value: string; correction: boolean };

/** Stands in for the model call that reads one user turn and returns candidate facts. */
export interface Extractor {
  extract(userLine: string): Candidate[];
}

export type Fact = {
  id: number;
  slot: string;
  text: string; // empty once forgotten
  classification: string;
  state: "candidate" | "active" | "superseded" | "forgotten";
  seen: number;
  createdTurn: number;
  supersededBy: number | null;
};

/** The adapter. A GovBrain, Muninn or hosted Postgres implementation replaces SqliteMemoryStore. */
export interface MemoryStore {
  /** Record a sighting of slot=value. Same slot and value as a live fact: seen goes up. */
  observe(c: Candidate, classification: string, turn: number): Promise<Fact>;
  /** Candidate to active. */
  promote(id: number): Promise<void>;
  /** The old fact stays as history with its text; the new fact becomes active. */
  supersede(oldId: number, newId: number): Promise<void>;
  /** Active facts at or below the ceiling, best match first, capped. */
  search(query: string, ceiling: string, limit: number): Promise<Fact[]>;
  /** Drops the text of every version of the slot in this store. Returns rows changed. */
  forget(slot: string): Promise<number>;
  /** Drops candidates not seen again within `ttlTurns`. */
  expire(turn: number, ttlTurns: number): Promise<number>;
  list(): Promise<Fact[]>;
}

export class SqliteMemoryStore implements MemoryStore {
  db = new DatabaseSync(":memory:");
  ladder: Ladder;
  constructor(ladder: Ladder) {
    this.ladder = ladder;
    this.db.exec(`CREATE TABLE memories (
      id INTEGER PRIMARY KEY, slot TEXT NOT NULL, text TEXT NOT NULL, classification TEXT NOT NULL,
      state TEXT NOT NULL, seen INTEGER NOT NULL, created_turn INTEGER NOT NULL, superseded_by INTEGER)`);
  }
  private row(r: Record<string, unknown>): Fact {
    return { id: r.id as number, slot: r.slot as string, text: r.text as string, classification: r.classification as string,
      state: r.state as Fact["state"], seen: r.seen as number, createdTurn: r.created_turn as number,
      supersededBy: (r.superseded_by as number | null) ?? null };
  }
  async observe(c: Candidate, classification: string, turn: number): Promise<Fact> {
    const text = `${c.slot}: ${c.value}`;
    const same = this.db.prepare("SELECT * FROM memories WHERE slot=? AND text=? AND state IN ('candidate','active')").get(c.slot, text);
    if (same) {
      this.db.prepare("UPDATE memories SET seen=seen+1 WHERE id=?").run(same.id);
      return this.row(this.db.prepare("SELECT * FROM memories WHERE id=?").get(same.id)!);
    }
    const r = this.db.prepare("INSERT INTO memories (slot,text,classification,state,seen,created_turn) VALUES (?,?,?,'candidate',1,?)")
      .run(c.slot, text, classification, turn);
    return this.row(this.db.prepare("SELECT * FROM memories WHERE id=?").get(Number(r.lastInsertRowid))!);
  }
  async promote(id: number): Promise<void> { this.db.prepare("UPDATE memories SET state='active' WHERE id=? AND state='candidate'").run(id); }
  async supersede(oldId: number, newId: number): Promise<void> {
    this.db.prepare("UPDATE memories SET state='superseded', superseded_by=? WHERE id=?").run(newId, oldId);
    await this.promote(newId);
  }
  async search(query: string, ceiling: string, limit: number): Promise<Fact[]> {
    const cap = this.ladder.indexOf(ceiling);
    if (cap < 0) return []; // unknown ceiling: nothing, never a downgrade
    const words = new Set(query.toLowerCase().match(/[a-z0-9]+/g) ?? []);
    const scored = (await this.list())
      .filter((f) => f.state === "active" && this.ladder.indexOf(f.classification) >= 0 && this.ladder.indexOf(f.classification) <= cap)
      .map((f) => ({ f, score: (f.text.toLowerCase().match(/[a-z0-9]+/g) ?? []).filter((w) => words.has(w)).length }));
    // A small always-on core (score 0 still returns, after the relevant ones) plus facts fetched by relevance.
    return scored.sort((a, b) => b.score - a.score || a.f.id - b.f.id).slice(0, limit).map((s) => s.f);
  }
  async forget(slot: string): Promise<number> {
    return Number(this.db.prepare("UPDATE memories SET text='', state='forgotten' WHERE slot=? AND state<>'forgotten'").run(slot).changes);
  }
  async expire(turn: number, ttlTurns: number): Promise<number> {
    return Number(this.db.prepare("DELETE FROM memories WHERE state='candidate' AND created_turn + ? < ?").run(ttlTurns, turn).changes);
  }
  async list(): Promise<Fact[]> {
    return this.db.prepare("SELECT * FROM memories ORDER BY id").all().map((r) => this.row(r));
  }
}

// ---- Stub extractor: first-person statements about the user only ----

const THIRD_PARTY = /\b(my (wife|husband|partner|boss|colleague|friend|mother|father|mum|dad|son|daughter|manager)|he|she|they)\b/i;

export const stubExtractor: Extractor = {
  extract(line: string): Candidate[] {
    if (THIRD_PARTY.test(line)) return []; // no profiles of other people
    const out: Candidate[] = [];
    let m: RegExpMatchArray | null;
    if ((m = line.match(/\bI (?:have )?moved to ([A-Za-z ]+?)(?:[.,!]|$)/i))) out.push({ slot: "home", value: m[1].trim(), correction: true });
    else if ((m = line.match(/\bI live in ([A-Za-z ]+?)(?:[.,!]|$)/i))) out.push({ slot: "home", value: m[1].trim(), correction: false });
    if ((m = line.match(/\bI work (Mon[A-Za-z]*(?:[–-][A-Za-z]+)?)/i))) out.push({ slot: "work days", value: m[1], correction: false });
    if ((m = line.match(/\bremind me (the evening before|in the morning)/i))) out.push({ slot: "reminder habit", value: m[1], correction: false });
    return out;
  },
};

// ---- The loop: automatic, no approval step ----

/** Where a line came from. Only "typed" can become a memory. */
export type Source = "typed" | "document" | "mail" | "connector";

/** What a user might call a slot. */
const SLOT_ALIASES: Record<string, string> = { address: "home", "home address": "home", "where i live": "home", "work schedule": "work days", "working days": "work days" };

export type Options = { ladder: Ladder; promoteAfter: number; candidateTtlTurns: number; recallLimit: number };

export class Memory {
  turn = 0;
  /** The slot "forget that" means: the last one stored or, once a chat has recalled, the best-matching one recalled. */
  lastTouched: string | null = null;
  store: MemoryStore;
  extractor: Extractor;
  opts: Options;
  constructor(store: MemoryStore, extractor: Extractor, opts: Options) {
    this.store = store;
    this.extractor = extractor;
    this.opts = opts;
  }

  /**
   * Run after each chat turn. Only a line the user typed in chat ("typed") can become a memory.
   * Mail, calendar and connector content, and a dropped document, never do. The build slice has to carry this
   * marker from the canvas to the shell (the canvas folds a document into an ordinary user message today).
   */
  async afterTurn(userLine: string, classification: string, source: Source = "typed"): Promise<void> {
    this.turn++;
    await this.store.expire(this.turn, this.opts.candidateTtlTurns);
    if (source !== "typed") return;
    const forgetMatch = userLine.match(/^forget (?:that|my ([a-z ]+))\b/i);
    if (forgetMatch) {
      const named = forgetMatch[1]?.trim().toLowerCase();
      const slot = named ? (SLOT_ALIASES[named] ?? named) : this.lastTouched;
      if (slot) await this.store.forget(slot);
      return;
    }
    for (const c of this.extractor.extract(userLine)) {
      const fact = await this.store.observe(c, classification, this.turn);
      this.lastTouched = c.slot;
      const facts = await this.store.list();
      const active = facts.find((f) => f.slot === c.slot && f.state === "active" && f.id !== fact.id);
      const confirmed = fact.seen >= this.opts.promoteAfter || c.correction;
      if (!confirmed || fact.state === "active") continue;
      if (active) await this.store.supersede(active.id, fact.id);
      else await this.store.promote(fact.id);
    }
  }

  /** The block that rides on the next chat call, through the one model adapter. */
  async recall(query: string, ceiling: string): Promise<string> {
    const facts = await this.store.search(query, ceiling, this.opts.recallLimit);
    if (facts.length) this.lastTouched = facts[0].slot;
    return facts.length ? "Things the user has told you:\n" + facts.map((f) => `- ${f.text}`).join("\n") : "";
  }

  /** Slot history, newest last, for the Memory list. Forgotten versions have no text. */
  async history(slot: string): Promise<Fact[]> {
    return (await this.store.list()).filter((f) => f.slot === slot);
  }
}
