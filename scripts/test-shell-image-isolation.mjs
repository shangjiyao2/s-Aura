import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { resolve } from "node:path";

// Internal helper/diagnostic modes return before tray, hooks, config or desktop startup.
const exe = resolve(process.argv[2] ?? "src-tauri/target/debug/s-aura.exe");
assert(existsSync(exe), "build the application before running isolation checks");
const request = { protocol: 1, requestId: "test", id: "", size: 16, mode: "probe", version: "" };
function helper(patch = {}) {
  return spawnSync(exe, ["--saura-shell-image-helper"], { input: JSON.stringify({ ...request, ...patch }), encoding: "utf8", windowsHide: true, timeout: 5000, maxBuffer: 5 * 1024 * 1024 });
}
const success = helper();
assert.equal(success.status, 0, success.error?.message);
const image = JSON.parse(success.stdout);
assert.equal(image.requestId, "test");
assert.equal(image.protocol, 1);
assert.equal(image.width, 1);
assert.equal(Buffer.from(image.payload, "base64").length, 4);
assert.equal(helper({ protocol: 2 }).status, 2);
assert.equal(helper({ size: 9999 }).status, 2);
assert.equal(helper({ mode: "unrecognized" }).status, 2);
const actual=helper({mode:"raw",id:"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}"});
assert.equal(actual.status,0,actual.error?.message);
const actualImage=JSON.parse(actual.stdout);assert.equal(actualImage.error,null);
assert(actualImage.width>0&&actualImage.height>0);
assert.equal(Buffer.from(actualImage.payload,"base64").length,actualImage.width*actualImage.height*4);
const stale=helper({mode:"raw",id:"::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",version:"stale"});
assert.equal(stale.status,0);assert.match(JSON.parse(stale.stdout).error,/source changed/);
for (const [mode, status] of [["probe", 0], ["probe-hang", 3], ["probe-start-hang", 3], ["probe-crash", 3], ["probe-oversize", 3], ["probe", 0]]) {
  const started = Date.now();
  const result = spawnSync(exe, ["--saura-shell-image-diagnostic", mode], { encoding: "utf8", windowsHide: true, timeout: 5000 });
  assert.equal(result.status, status, mode + ": " + result.error?.message);
  assert(Date.now() - started < 4500, mode + " must stay bounded");
  if (mode.includes("hang")) assert(Date.now()-started>=350,mode+" must exercise a real timeout rather than reject an unknown mode");
}

const parent = spawn(exe, ["--saura-shell-image-diagnostic", "lifecycle"], { windowsHide: true, stdio: ["ignore", "pipe", "ignore"] });
const childPid = await new Promise((resolvePid, reject) => {
  const timer = setTimeout(() => { parent.kill(); reject(new Error("lifecycle helper did not start")); }, 5000);
  let text = "";
  parent.stdout.on("data", (chunk) => {
    text += chunk.toString();
    const pid = Number(text.trim());
    if (Number.isSafeInteger(pid) && pid > 0) { clearTimeout(timer); resolvePid(pid); }
  });
  parent.once("error", (error) => { clearTimeout(timer); reject(error); });
});
parent.kill();
await new Promise((resolveExit) => parent.once("exit", resolveExit));
await new Promise((resolveWait) => setTimeout(resolveWait, 300));
const alive = spawnSync("powershell.exe", ["-NoProfile", "-Command", "if (Get-Process -Id " + childPid + " -ErrorAction SilentlyContinue) { exit 1 } else { exit 0 }"], { windowsHide: true, timeout: 5000 });
assert.equal(alive.status, 0, "kill-on-close job must remove the image child when its parent exits");
console.log("Shell image isolation passed: protocol, malformed requests, timeout, abnormal exit, output bound, recovery and parent-exit cleanup.");
