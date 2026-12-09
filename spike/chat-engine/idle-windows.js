// CPU used in three 30 s idle windows after one reply, with Pi and without (`node idle-windows.js pi|direct`).
import { setTimeout as sleep } from "node:timers/promises";
import { directEngine, piEngine } from "./engine.ts";
import { collect, counted, live } from "./test/helpers.js";

const make = process.argv[2] === "direct" ? directEngine : piEngine;
await collect(make(counted().adapter).chat([{ role: "user", content: "Made-up question." }], "official-open", live()));
const windows = [];
for (let i = 0; i < 3; i += 1) {
  const start = process.cpuUsage();
  await sleep(30000);
  const used = process.cpuUsage(start);
  windows.push(((used.user + used.system) / 1000).toFixed(1));
}
console.log(`${make.name}: CPU ms in each 30 s idle window: ${windows.join(", ")}`);
