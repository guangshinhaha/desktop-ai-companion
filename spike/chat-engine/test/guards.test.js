// The other tests prove nothing if a guard misses a call, so the guards are tested first.
import assert from "node:assert/strict";
// Static namespace imports are linked before guards.js runs, as a dependency's would be if
// anything had already imported the builtin. Only syncBuiltinESMExports() updates these.
import * as staticCp from "node:child_process";
import * as staticDgram from "node:dgram";
import * as staticDns from "node:dns";
import * as staticFs from "node:fs";
import * as staticPromises from "node:fs/promises";
import * as staticNet from "node:net";
import { createRequire } from "node:module";
import test from "node:test";
import { reset, seen } from "./guards.js";

const require = createRequire(import.meta.url);
const PATH = "/nonexistent-guard-probe";

const linkedFirst = {
  "node:child_process": staticCp,
  "node:dgram": staticDgram,
  "node:dns": staticDns,
  "node:fs": staticFs,
  "node:fs/promises": staticPromises,
  "node:net": staticNet,
};

const ways = {
  commonjs: async (name) => require(name),
  "esm dynamic": async (name) => import(name),
  "esm static": async (name) => linkedFirst[name],
};

for (const [way, load] of Object.entries(ways)) {
  test(`${way}: processes and network are blocked and counted`, async () => {
    reset();
    const cp = await load("node:child_process");
    for (const name of ["spawn", "spawnSync", "exec", "execSync", "execFile", "execFileSync", "fork"]) {
      assert.throws(() => cp[name]("ls"), /guard: spawn blocked/, name);
    }
    assert.equal(seen.spawn, 7);
    const net = await load("node:net");
    assert.throws(() => new net.Socket().connect(1, "127.0.0.1"), /guard: connect blocked/);
    assert.throws(() => net.connect(1, "127.0.0.1"), /guard: connect blocked/);
    assert.throws(() => net.createConnection(1, "127.0.0.1"), /guard: connect blocked/);
    assert.equal(seen.connect, 3);
    assert.throws(() => globalThis.fetch("http://127.0.0.1:1/"), /guard: fetch blocked/);
    const dgram = await load("node:dgram");
    assert.throws(() => dgram.createSocket("udp4"), /guard: dgram blocked/);
    const dns = await load("node:dns");
    assert.throws(() => dns.lookup("example.test", () => {}), /guard: dns blocked/);
    assert.throws(() => dns.promises.lookup("example.test"), /guard: dns blocked/);
    assert.deepEqual([seen.fetch, seen.dgram, seen.dns], [1, 1, 2]);
  });

  test(`${way}: file writes are blocked and counted`, async () => {
    reset();
    const fs = await load("node:fs");
    const promises = await load("node:fs/promises");
    const calls = [
      () => fs.writeFile(PATH, "x", () => {}),
      () => fs.writeFileSync(PATH, "x"),
      () => promises.writeFile(PATH, "x"),
      () => fs.appendFileSync(PATH, "x"),
      () => promises.appendFile(PATH, "x"),
      () => fs.openSync(PATH, "w"),
      () => fs.open(PATH, "a", () => {}),
      () => promises.open(PATH, "r+"),
      () => fs.openSync(PATH, fs.constants.O_WRONLY | fs.constants.O_CREAT),
      () => fs.mkdirSync(PATH),
      () => promises.mkdir(PATH),
      () => fs.rmSync(PATH),
      () => promises.rm(PATH),
      () => fs.renameSync(PATH, PATH),
      () => promises.rename(PATH, PATH),
      () => fs.createWriteStream(PATH),
    ];
    for (const call of calls) assert.throws(call, /guard: write blocked/, String(call));
    assert.equal(seen.write, calls.length);
  });

  test(`${way}: a URL is recorded as its path`, async () => {
    reset();
    const fs = await load("node:fs");
    assert.equal(fs.existsSync(new URL(`file://${PATH}`)), false);
    assert.deepEqual(seen.reads, [PATH]);
  });

  test(`${way}: file reads and probes are recorded`, async () => {
    const fs = await load("node:fs");
    const promises = await load("node:fs/promises");
    const calls = {
      readFile: () => promises.readFile(PATH),
      readFileCallback: () => new Promise((done) => fs.readFile(PATH, done)),
      readFileSync: () => fs.readFileSync(PATH),
      existsSync: () => fs.existsSync(PATH),
      access: () => promises.access(PATH),
      accessSync: () => fs.accessSync(PATH),
      stat: () => promises.stat(PATH),
      statSync: () => fs.statSync(PATH),
      lstatSync: () => fs.lstatSync(PATH),
      open: () => promises.open(PATH),
      openSync: () => fs.openSync(PATH, "r"),
      readdirSync: () => fs.readdirSync(PATH),
    };
    for (const [name, call] of Object.entries(calls)) {
      reset();
      try {
        await call();
      } catch {
        // the path does not exist
      }
      assert.ok(seen.reads.includes(PATH), `${name} was not recorded`);
      assert.equal(seen.write, 0, name);
    }
  });
}
