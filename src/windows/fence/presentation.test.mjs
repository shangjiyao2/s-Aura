import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import ts from "typescript";

const source = await readFile(new URL("./presentation.ts", import.meta.url), "utf8");
const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.ESNext } }).outputText;
const { usesNarrowActions, detailColumns } = await import("data:text/javascript;base64," + Buffer.from(compiled).toString("base64"));
assert.equal(usesNarrowActions(131), true);
assert.equal(usesNarrowActions(132), false);
assert.equal(usesNarrowActions(320), false);
assert.equal(usesNarrowActions(0), false);
assert.equal(usesNarrowActions(179, 5), true, "overflow uses the actual configured actions");
assert.deepEqual(detailColumns(419), { date: false, type: false, size: false });
assert.deepEqual(detailColumns(420), { date: true, type: false, size: false });
assert.deepEqual(detailColumns(520), { date: true, type: true, size: false });
assert.deepEqual(detailColumns(620), { date: true, type: true, size: true });
console.log("Fence presentation: title overflow and name-first adaptive detail columns passed.");
