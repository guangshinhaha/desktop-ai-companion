// Framing for the stdin/stdout route: one JSON object per line, UTF-8, one request at a time.
// A bad line is not skipped. The caller reports it once and exits, and the shell starts a fresh process.

export const MAX_LINE_BYTES = 1_000_000;

export class FramingError extends Error {
  constructor() {
    super("bad frame");
    this.name = "FramingError";
  }
}

/** Splits a byte stream into lines. Throws FramingError as soon as a line is longer than MAX_LINE_BYTES. */
export class LineSplitter {
  #pending: Buffer[] = [];
  #size = 0;

  /** The complete lines in `chunk`, without their newline. A partial line waits for the next push. */
  push(chunk: Buffer): Buffer[] {
    const lines: Buffer[] = [];
    let start = 0;
    for (;;) {
      const nl = chunk.indexOf(0x0a, start);
      if (nl < 0) break;
      const line = Buffer.concat([...this.#pending, chunk.subarray(start, nl)]);
      this.#pending = [];
      this.#size = 0;
      if (line.length > MAX_LINE_BYTES) throw new FramingError();
      lines.push(line);
      start = nl + 1;
    }
    const rest = chunk.subarray(start);
    this.#size += rest.length;
    if (this.#size > MAX_LINE_BYTES) throw new FramingError();
    if (rest.length > 0) this.#pending.push(rest);
    return lines;
  }

  /** True when bytes of an unfinished line are waiting. */
  get partial(): boolean {
    return this.#size > 0;
  }
}

const utf8 = new TextDecoder("utf-8", { fatal: true });

/** Decode one line as strict UTF-8 (JSON.parse alone would accept a replacement character). */
export function decodeLine(line: Buffer): string {
  try {
    return utf8.decode(line);
  } catch {
    throw new FramingError();
  }
}
