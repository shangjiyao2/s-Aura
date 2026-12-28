import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import ts from "typescript";

const source = await readFile(new URL("./settingsSearch.ts", import.meta.url), "utf8");
const compiled = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
}).outputText;
const { filterSettingsEntries, organizationItemLabel, organizationExcludedIds, organizationGroupKey, SETTINGS_SEARCH_DEFINITIONS } =
  await import("data:text/javascript;base64," + Buffer.from(compiled).toString("base64"));
const entries = [
  { id: "opacity", section: "desktop", label: "背景不透明度", hint: "只改变背景", current: "42%" },
  { id: "shortcut", section: "search", label: "Global Shortcut", hint: "Launch search", current: "Alt+D" },
  { id: "path", section: "about", label: "Update source", hint: "Optional endpoint", current: "https://example.test/update.json" },
];
assert.deepEqual(filterSettingsEntries(entries, "背景 42").map((entry) => entry.id), ["opacity"]);
assert.deepEqual(filterSettingsEntries(entries, "ＳＨＯＲＴＣＵＴ alt").map((entry) => entry.id), ["shortcut"]);
assert.deepEqual(filterSettingsEntries(entries, "example.test").map((entry) => entry.id), ["path"]);
assert.deepEqual(filterSettingsEntries(entries, "shortcut missing"), []);
assert.deepEqual(filterSettingsEntries(entries, "   "), []);
assert.equal(entries[0].current, "42%", "search must never change a saved value");
assert.equal(organizationItemLabel(["C:", "Users", "Example", "报告.pdf"].join(String.fromCharCode(92))), "报告.pdf");
assert.equal(organizationItemLabel("/home/example/file.txt"), "file.txt");
assert.equal(organizationItemLabel("::{desktop-id}"), "::{desktop-id}");
const groups = [
  { monitor: "screen-a", fenceId: "documents", itemIds: ["a", "b"] },
  { monitor: "screen-b", fenceId: "images", itemIds: ["c", "d", "c"] },
];
assert.deepEqual(organizationExcludedIds(groups, new Set(groups.map(organizationGroupKey))), []);
assert.deepEqual(organizationExcludedIds(groups, new Set([organizationGroupKey(groups[0])])), ["c", "d"]);
assert.deepEqual(organizationExcludedIds(groups, new Set()), ["a", "b", "c", "d"]);
assert.notEqual(organizationGroupKey({ monitor: "a:b", fenceId: "c" }), organizationGroupKey({ monitor: "a", fenceId: "b:c" }));
assert.deepEqual(groups[1].itemIds, ["c", "d", "c"], "selection must not mutate a backend plan");

const zh = JSON.parse(await readFile(new URL("../../i18n/zh-CN.json", import.meta.url), "utf8"));
const en = JSON.parse(await readFile(new URL("../../i18n/en-US.json", import.meta.url), "utf8"));
const readKey = (resource, key) => key.split(".").reduce((value, part) => value?.[part], resource);
assert.equal(new Set(SETTINGS_SEARCH_DEFINITIONS.map((entry) => entry.id)).size, SETTINGS_SEARCH_DEFINITIONS.length);
assert.deepEqual([...new Set(SETTINGS_SEARCH_DEFINITIONS.map((entry) => entry.section))].sort(), ["about", "appearance", "desktop", "general", "search"]);
for (const entry of SETTINGS_SEARCH_DEFINITIONS) {
  for (const resource of [zh, en]) {
    assert.equal(typeof readKey(resource, entry.labelKey), "string", entry.labelKey);
    if (entry.hintKey) assert.equal(typeof readKey(resource, entry.hintKey), "string", entry.hintKey);
  }
}
for (const key of Object.keys(zh.settings).filter((key) => key.startsWith("organization"))) {
  assert.equal(typeof en.settings[key], typeof zh.settings[key], key);
}
console.log("Settings search tests passed (Unicode, all-token matching, current values, identity labels and bilingual definitions).");
