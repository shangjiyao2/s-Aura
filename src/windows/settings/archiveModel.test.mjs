import assert from "node:assert/strict";
import fs from "node:fs";
import ts from "typescript";
import vm from "node:vm";

const source=fs.readFileSync(new URL("./archiveModel.ts",import.meta.url),"utf8");
const compiled=ts.transpileModule(source,{compilerOptions:{module:ts.ModuleKind.CommonJS,target:ts.ScriptTarget.ES2021}}).outputText;
const module={exports:{}};vm.runInNewContext(compiled,{exports:module.exports,module});
const {archiveSelection,archiveExclusions,canExecuteArchive}=module.exports;
const plan={id:"backend-plan",items:[{id:"a"},{id:"b"}],root:"D:/archive",retained:[],totalBytes:4};
const before=JSON.stringify(plan);
assert.deepEqual(Array.from(archiveSelection(plan,new Set(["b","foreign"]))),["a"]);
assert.deepEqual(Array.from(archiveExclusions(plan,new Set(["b","foreign"]))),["b"]);
assert.equal(canExecuteArchive(null,new Set(),true,false,false),false);
assert.equal(canExecuteArchive(plan,new Set(),false,false,false),false);
assert.equal(canExecuteArchive(plan,new Set(),true,true,false),false);
assert.equal(canExecuteArchive(plan,new Set(),true,false,true),false);
assert.equal(canExecuteArchive(plan,new Set(["a","b"]),true,false,false),false);
assert.equal(canExecuteArchive(plan,new Set(["b"]),true,false,false),true);
assert.equal(JSON.stringify(plan),before);
for(const lang of ["zh-CN","en-US"]){const strings=JSON.parse(fs.readFileSync(new URL("../../i18n/"+lang+".json",import.meta.url),"utf8")).settings.archive;assert(strings.confirm);assert(strings.boundary);for(const status of ["planned","moving","completed","failed","restoring","restored","uncertain"])assert(strings.statuses[status]);}
console.log("Physical archive UI model passed: explicit confirmation, busy guard, backend identities, exclusions, immutable preview and bilingual states.");
