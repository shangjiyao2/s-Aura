import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { resolve } from "node:path";

// Read-only Win32/EDID inspection; no Tauri, hooks, windows, settings or layout writes.
const exe=resolve(process.argv[2]??"src-tauri/target/debug/s-aura.exe");
function capture(){const result=spawnSync(exe,["--saura-display-diagnostic"],{encoding:"utf8",windowsHide:true,timeout:5000});assert.equal(result.status,0,result.error?.message);return JSON.parse(result.stdout);}
const first=capture(),second=capture();
assert(first.length>0);assert.equal(first.filter(s=>s.primary).length,1);
assert.equal(new Set(first.map(s=>s.id)).size,first.length);
assert.deepEqual(first,second,"stable monitor enumeration must produce identical identities and geometry");
for(const screen of first){assert(/^(edid|device|display):/.test(screen.id));assert(screen.width>=160&&screen.height>=120&&screen.scale>0);assert(screen.legacy.includes("|"));}
console.log("Display identity read-only check passed for "+first.length+" active monitor(s); repeated identities and work-area geometry are stable.");
