import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import ts from "typescript";

const source = await readFile(new URL("./presets.ts", import.meta.url), "utf8");
const compiled = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2021 },
}).outputText;
const { THEME_PRESETS, isDarkTheme, themeTokens, applyTheme } = await import(
  "data:text/javascript;base64," + Buffer.from(compiled).toString("base64")
);

const legacy = { themeMode: "system", reducedMotion: false };
assert.deepEqual(THEME_PRESETS.map(({id}) => id), ["light", "dark", "black", "colorful", "system"]);
assert.equal(isDarkTheme(legacy, true), true);
assert.equal(isDarkTheme({ ...legacy, themeMode: "dark" }, false), true);
assert.equal(isDarkTheme({ ...legacy, themePreset: "light" }, true), false);
assert.equal(isDarkTheme({ ...legacy, themePreset: "colorful" }, true), false);
assert.equal(isDarkTheme({ ...legacy, themePreset: "dark" }, false), true);
assert.equal(isDarkTheme({ ...legacy, themePreset: "black" }, false), true);
assert.equal(themeTokens("black", true).surface, "#000000");
assert.notEqual(themeTokens("colorful", false).accent, themeTokens("light", false).accent);

const properties = new Map();
const root = { dataset: {}, style: { setProperty: (name, value) => properties.set(name, value) } };
globalThis.document = { documentElement: root };
applyTheme({ ...legacy, themePreset: "black" }, false);
assert.equal(root.dataset.theme, "dark");
assert.equal(root.dataset.themePreset, "black");
assert.equal(properties.get("--bg"), "#000000");
assert.equal(properties.get("--surface"), "#000000");
assert.equal(root.style.colorScheme, "dark");
applyTheme({ ...legacy, themePreset: "colorful", reducedMotion: true }, true);
assert.equal(root.dataset.theme, "light");
assert.equal(root.dataset.reducedMotion, "true");
assert.match(properties.get("--glow"), /radial-gradient/);
applyTheme(legacy, false);
assert.equal(root.dataset.themePreset, "system");
assert.equal(root.dataset.theme, "light");
assert.equal(properties.get("--glow"), "none");
console.log("Theme presets: legacy mode, four themes, shared CSS variables and switching passed");
