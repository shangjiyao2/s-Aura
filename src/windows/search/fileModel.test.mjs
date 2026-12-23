import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import ts from "typescript";

const source = await readFile(new URL("./fileModel.ts", import.meta.url), "utf8");
const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2021 } }).outputText;
const { appResult, fileResult, viewAfterQuery, fileRequestKey, acceptsFileResponse, navigateResults, resultSelection, formatFileSize, formatModified } =
  await import("data:text/javascript;base64," + Buffer.from(compiled).toString("base64"));

assert.equal(viewAfterQuery("home", "报告"), "all");
assert.equal(viewAfterQuery("file", "报告"), "file");
assert.equal(viewAfterQuery("apps", "code"), "apps");
assert.equal(viewAfterQuery("all", "  "), "home");
const base = { query: " report ", category: "file", offset: 0, limit: 50, sort: "name" };
assert.equal(fileRequestKey(base), fileRequestKey({ ...base, query: "report" }));
for (const patch of [{ category: "folder" }, { offset: 50 }, { limit: 12 }, { sort: "modified" }, { query: "another" }]) {
  assert.notEqual(fileRequestKey(base), fileRequestKey({ ...base, ...patch }), "every request transition invalidates the displayed page");
}
assert.equal(acceptsFileResponse(2, 2, 3, 3), true);
assert.equal(acceptsFileResponse(2, 1, 3, 3), false, "older echoed requests cannot replace the current results");
assert.equal(acceptsFileResponse(2, 2, 3, 4), false, "responses after a query/tab/sort transition are discarded");
const apps = Array.from({ length: 6 }, (_, index) => appResult({ id: String(index), name: "App " + index }));
const folder = fileResult({ id: "0", kind: "folder", name: "Reports" });
const file = fileResult({ id: "file1", kind: "file", name: "report.txt" });
const results = [...apps, folder, file];
assert.notEqual(apps[0].id, folder.id, "app and filesystem identifiers live in separate selection namespaces");
assert.equal(navigateResults(results, apps[3].id, "ArrowDown", 3), folder.id);
assert.equal(navigateResults(results, folder.id, "ArrowDown", 3), file.id);
assert.equal(navigateResults(results, folder.id, "ArrowUp", 3), apps[5].id);
assert.equal(navigateResults([folder, file], folder.id, "ArrowDown", 3), file.id);
assert.equal(navigateResults(results, null, "ArrowDown", 3), apps[0].id,"Down from input enters first result");
for(const app of apps.slice(0,3))assert.equal(navigateResults(results, app.id, "ArrowUp", 3),null,"Up from first grid row returns to input");
assert.equal(navigateResults([folder,file],folder.id,"ArrowUp",3),null,"Up from first file returns to input");
assert.equal(navigateResults(results,apps[4].id,"ArrowUp",3),apps[1].id);
assert.equal(resultSelection(results, file.id), file.id);
assert.equal(resultSelection([], file.id), null);
assert.equal(formatFileSize(null), "—");
assert.equal(formatFileSize(0), "0 B");
assert.equal(formatFileSize(1024), "1.0 KB");
assert.equal(formatModified(null, false), "—");
assert.equal(formatModified(Number.NaN, true), "—");
console.log("Everything UI model tests passed (request transitions, stale replies, mixed selection, nullable metadata).");
assert.notEqual(fileRequestKey({query:"sample",category:"file",offset:0,limit:50,sort:"name",scope:"quick"}),fileRequestKey({query:"sample",category:"file",offset:0,limit:50,sort:"name",scope:"all"}));
