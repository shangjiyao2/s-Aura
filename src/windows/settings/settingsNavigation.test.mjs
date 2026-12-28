import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import ts from "typescript";

const source = await readFile(new URL("./settingsNavigation.ts", import.meta.url), "utf8");
const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.ESNext } }).outputText;
const { isSettingsTab, settingsNavigationMode, settingsNavigationIndex } = await import("data:text/javascript;base64," + Buffer.from(compiled).toString("base64"));

for (const section of ["general", "desktop", "search", "appearance", "about"]) assert.equal(isSettingsTab(section), true);
for (const section of ["gestures", "unknown", "", null]) assert.equal(isSettingsTab(section), false);

for (const [width, mode] of [[320, "minimal"], [639, "minimal"], [640, "compact"], [859, "compact"], [860, "expanded"], [1440, "expanded"]]) {
  assert.equal(settingsNavigationMode(width), mode);
}
assert.equal(settingsNavigationIndex(4, 5, "ArrowDown"), 0);
assert.equal(settingsNavigationIndex(0, 5, "ArrowUp"), 4);
assert.equal(settingsNavigationIndex(2, 5, "Home"), 0);
assert.equal(settingsNavigationIndex(2, 5, "End"), 4);
assert.equal(settingsNavigationIndex(2, 5, "ArrowRight"), 3);
assert.equal(settingsNavigationIndex(2, 5, "ArrowLeft"), 1);
assert.equal(settingsNavigationIndex(0, 0, "ArrowDown"), null);
assert.equal(settingsNavigationIndex(2, 5, "Enter"), null);
assert.equal(settingsNavigationIndex(2, 5, "Tab"), null);
console.log("Settings navigation passed (supported pages, removed page rejection, responsive boundaries, focus wrap, Home/End, empty navigation, activation separation).");
