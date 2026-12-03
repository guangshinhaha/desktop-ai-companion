// Import before anything that loads Pi (and load Pi with a dynamic import after).
// Blocks and counts network, process and file-write calls, and records every path read.
import { createRequire, syncBuiltinESMExports } from "node:module";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const fs = require("node:fs");
const childProcess = require("node:child_process");
const net = require("node:net");
const dgram = require("node:dgram");
const dns = require("node:dns");

export const seen = { connect: 0, fetch: 0, dgram: 0, dns: 0, spawn: 0, write: 0, reads: [] };

export function reset() {
  for (const key of Object.keys(seen)) if (key !== "reads") seen[key] = 0;
  seen.reads.length = 0;
}

function block(target, name, kind) {
  target[name] = function () {
    seen[kind] += 1;
    throw new Error(`guard: ${kind} blocked (${name})`);
  };
}

block(net.Socket.prototype, "connect", "connect");
block(globalThis, "fetch", "fetch");
block(dgram, "createSocket", "dgram");
block(dns, "lookup", "dns");
block(dns.promises, "lookup", "dns");
for (const name of ["spawn", "spawnSync", "exec", "execSync", "execFile", "execFileSync", "fork"]) block(childProcess, name, "spawn");

const WRITES = ["writeFile", "appendFile", "mkdir", "rm", "rmdir", "rename", "unlink", "copyFile", "truncate", "symlink", "link"];
for (const name of WRITES) {
  block(fs, name, "write");
  block(fs, `${name}Sync`, "write");
  block(fs.promises, name, "write");
}
block(fs, "createWriteStream", "write");

const WRITE_BITS = fs.constants.O_WRONLY | fs.constants.O_RDWR | fs.constants.O_CREAT | fs.constants.O_TRUNC | fs.constants.O_APPEND;
function opensForWrite(flags) {
  if (typeof flags === "number") return (flags & WRITE_BITS) !== 0;
  return typeof flags === "string" && /[wa+]/.test(flags);
}

/** Record the path; for open(), also block a write flag. */
function record(target, name) {
  const real = target[name];
  if (typeof real !== "function") return;
  const wrapper = function (path, ...rest) {
    // A URL object is stored as its path, so a check on the path cannot be slipped past with one.
    seen.reads.push(path instanceof URL ? fileURLToPath(path) : String(path));
    if (name.startsWith("open") && name !== "opendir" && opensForWrite(rest[0])) {
      seen.write += 1;
      throw new Error(`guard: write blocked (${name})`);
    }
    return real.call(this, path, ...rest);
  };
  Object.assign(wrapper, real); // keeps properties such as realpathSync.native
  target[name] = wrapper;
}

for (const name of ["readFile", "access", "stat", "lstat", "open", "readdir"]) {
  record(fs, name);
  record(fs, `${name}Sync`);
  record(fs.promises, name);
}
record(fs, "existsSync");
record(fs, "exists");
record(fs, "createReadStream");

// Without this, code that imports the ESM namespace still sees the unpatched functions.
syncBuiltinESMExports();
