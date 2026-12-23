import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import ts from "typescript";

const source = await readFile(new URL("./model.ts", import.meta.url), "utf8");
const compiled = ts.transpileModule(source, {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2021 },
}).outputText;
const fuzzySource=await readFile(new URL("./fuzzyMatch.ts",import.meta.url),"utf8");
const pinyinUrl=new URL("../../../node_modules/pinyin-pro/dist/esm/index.mjs",import.meta.url).href;
const fuzzyCompiled=ts.transpileModule(fuzzySource,{compilerOptions:{module:ts.ModuleKind.ESNext,target:ts.ScriptTarget.ES2021}}).outputText.replace(/from ["']pinyin-pro["']/,`from ${JSON.stringify(pinyinUrl)}`);
const fuzzyUrl="data:text/javascript;base64,"+Buffer.from(fuzzyCompiled).toString("base64");
const executable=compiled.replace('"./fuzzyMatch"',JSON.stringify(fuzzyUrl));
const { searchApps, homeGroups, parseAliases, aliasesAreValid, preserveSelection, moveSelection } =
  await import("data:text/javascript;base64," + Buffer.from(executable).toString("base64"));

const app = (id, name, override = {}) => ({
  id, name, kind: "desktop", source: "startMenu", location: "C:\\apps",
  aliases: [], pinned: false, hidden: false, lastUsed: 0, launchCount: 0, ...override,
});
const items = [
  app("contains", "My Code Editor", { pinned: true, lastUsed: 30, launchCount: 10 }),
  app("prefix", "Code Workspace"),
  app("exact", "Code"),
  app("alias", "Visual Studio", { aliases: ["VSCode"] }),
  app("hidden", "Code Hidden", { hidden: true }),
  app("zh", "百度网盘"),
];
assert.deepEqual(searchApps(items, "code").map((entry) => entry.id), ["exact", "prefix", "contains", "alias"]);
assert.deepEqual(searchApps(items, "ＶＳＣＯＤＥ").map((entry) => entry.id), ["alias"]);
assert.deepEqual(searchApps(items, "网盘").map((entry) => entry.id), ["zh"]);
assert.equal(searchApps([...items, app("ding", "钉钉")], "dd")[0].id, "ding");
assert.equal(searchApps([...items, app("ding", "钉钉")], "dingding")[0].id, "ding");
assert.deepEqual(searchApps([...items, app("ding", "钉钉")], "钉钉").map((entry) => entry.id), ["ding"]);
assert.equal(searchApps(items, "nothing").length, 0);
assert.equal(searchApps(items, "hidden").length, 0);
assert.equal(items[0].id, "contains", "searching must not mutate the backend snapshot");

const home = homeGroups([
  app("pin", "Pinned", { pinned: true, lastUsed: 100 }),
  app("older", "Older", { lastUsed: 10, launchCount: 100 }),
  app("newer", "Newer", { lastUsed: 20 }),
  app("never", "Never opened"),
  app("hidden", "Hidden", { hidden: true, lastUsed: 200 }),
], 1);
assert.deepEqual(home.pinned.map((entry) => entry.id), ["pin"]);
assert.deepEqual(home.recent.map((entry) => entry.id), ["newer"]);
assert.deepEqual(parseAliases("code, vscode，code\n 编辑器 ;  "), ["code", "vscode", "编辑器"]);
assert.deepEqual(parseAliases("Code, code, CODE, Éditeur, éditeur"), ["Code", "Éditeur", "éditeur"], "alias identity must match backend ASCII-only case folding");
assert.equal(aliasesAreValid(Array.from({ length: 16 }, (_, index) => "app " + index)), true);
assert.equal(aliasesAreValid(Array.from({ length: 17 }, (_, index) => "app " + index)), false);
assert.equal(aliasesAreValid(["😀".repeat(80)]), true, "80 Unicode code points fit even when UTF-16 uses 160 units");
assert.equal(aliasesAreValid(["😀".repeat(81)]), false);
assert.equal(aliasesAreValid(["中".repeat(80)]), true);
assert.equal(aliasesAreValid(["中".repeat(81)]), false);
assert.equal(preserveSelection(items, "exact"), "exact");
assert.equal(preserveSelection([], "exact"), null);
assert.equal(moveSelection(items, null, 1), "contains");
assert.equal(moveSelection(items, "exact", -4), "contains");
assert.equal(moveSelection(items, "zh", 4), "zh");
console.log("Launcher UI model tests passed (matching, ranking, homepage, Unicode aliases, selection).");
