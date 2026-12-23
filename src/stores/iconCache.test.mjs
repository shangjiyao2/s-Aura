import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import ts from "typescript";

const source = await readFile(new URL("./iconCache.ts", import.meta.url), "utf8");
const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2021 } }).outputText;
const { IconCache, iconRequestKey, acceptsIconResult } = await import("data:text/javascript;base64," + Buffer.from(compiled).toString("base64"));

assert.notEqual(iconRequestKey("a", "old", 32), iconRequestKey("a", "new", 32));
assert.notEqual(iconRequestKey("a", "old", 32), iconRequestKey("a", "old", 64));
assert.equal(acceptsIconResult("new", "old", "key", "key", true), false, "same-path replacements reject old extraction");
assert.equal(acceptsIconResult("1", "1", "new-size", "old-size", true), false, "size changes reject old extraction");
assert.equal(acceptsIconResult("1", "1", "key", "key", false), false, "removed or renamed IDs cannot reappear");
assert.equal(acceptsIconResult("1", "1", "key", "key", true), true);
let calls = 0;
let release;
const gate = new Promise((resolve) => { release = resolve; });
const merged = new IconCache(async () => { calls++; await gate; return "image"; });
const first = merged.request("a", "1", 32);
assert.equal(merged.request("a", "1", 32), first, "same-version requests share extraction");
release(); await first;
await merged.request("a", "1", 32); assert.equal(calls, 1);
await merged.request("a", "2", 32); assert.equal(calls, 2);
merged.invalidate("a"); await merged.request("a", "2", 32); assert.equal(calls, 3);

const evicted = [];
const limited = new IconCache(async (id) => id.repeat(3), (key) => evicted.push(key), 2, 12, 1, 3);
await limited.request("a", "1", 32); await limited.request("b", "1", 32);
await limited.request("c", "1", 32);
assert.deepEqual(evicted, [iconRequestKey("a", "1", 32)], "eviction satisfies both entry and byte budgets");
const oversized = new IconCache(async () => "x".repeat(20), () => {}, 2, 12);
await assert.rejects(oversized.request("a", "1", 32), /budget/);

let active = 0; let peak = 0; const gates = [];
const queued = new IconCache(async () => {
  active++; peak = Math.max(peak, active);
  await new Promise((resolve) => gates.push(resolve)); active--; return "x";
}, () => {}, 8, 100, 2, 3);
const jobs = [queued.request("a", "1", 32), queued.request("b", "1", 32), queued.request("c", "1", 32)];
await assert.rejects(queued.request("d", "1", 32), /queue full/);
assert.equal(active, 2); gates.shift()(); gates.shift()();
await Promise.all(jobs.slice(0, 2)); await new Promise((resolve) => setTimeout(resolve, 0));
gates.shift()(); await jobs[2]; assert.equal(peak, 2, "queued work respects concurrency");

let failures = 0;
const cooling = new IconCache(async () => { failures++; throw new Error("missing"); });
await assert.rejects(cooling.request("a", "1", 32), /missing/);
await assert.rejects(cooling.request("a", "1", 32), /cooling/); assert.equal(failures, 1);
await assert.rejects(cooling.request("a", "2", 32), /missing/); assert.equal(failures, 2);
console.log("Desktop icon cache tests passed: request identity, sharing, invalidation, byte budget, queue bounds, concurrency and retry cooling.");
