// Real Wry/IPC smoke test. Uses an isolated config and a synthetic EXE, never user applications.
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import net from "node:net";
import { spawn, execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { createEverythingFixtures, loadEverythingFixtures, runEverythingChecks, runRemainingFileOperations } from './launcher-everything-test.mjs';
import {runModeChecks} from './launcher-mode-test.mjs';
import {runSettingsChecks,runShortcutChecks} from './launcher-shortcut-test.mjs';
import {runCustomShortcutChecks} from './launcher-custom-shortcut-test.mjs';
import {runGestureChecks} from "./gesture-recording-test.mjs";
import {runGestureActionChecks} from "./gesture-actions-test.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const resumeIndex = process.argv.indexOf('--resume');
const resume = resumeIndex >= 0;
const copyOnly = process.argv.includes('--copy-only');
const fixture = resume ? fs.realpathSync(process.argv[resumeIndex + 1]) : path.join(root, ".smoke-test", `launcher-${Date.now()}`);
assert(fixture.startsWith(path.join(root, '.smoke-test') + path.sep));
if (!resume) { fs.mkdirSync(path.join(fixture, "config"), { recursive: true }); fs.mkdirSync(path.join(fixture, "cache")); }
const helper = path.join(fixture, "launcher smoke helper.exe");
const shortcut = path.join(fixture, "搜索联调应用.lnk");
const receipt = path.join(fixture, resume ? "remaining-launch-receipt.txt" : "launch-receipt.txt");
const source = path.join(fixture, "helper.rs");
if (!resume) {
if(process.argv.includes("--gesture-actions")) fs.copyFileSync(path.join(root,"scripts","gesture-app-fixture.rs"),source);
else {
fs.writeFileSync(source, `#![windows_subsystem = "windows"]
fn main() {
    let receipt = std::env::var("SAURA_LAUNCHER_SMOKE_MARKER").unwrap();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap();
    std::fs::write(receipt, format!("args={args:?}\\ncwd={}\\n", cwd.display())).unwrap();
}
`);
}
execFileSync("rustc", [source, "-o", helper], { windowsHide: true, stdio: "pipe" });
}
const everythingData = resume && !process.argv.includes("--gestures") && !process.argv.includes("--gesture-actions") ? loadEverythingFixtures(fixture) : process.argv.includes('--everything') ? createEverythingFixtures(fixture, helper) : null;
const literal = (value) => `'${value.replaceAll("'", "''")}'`;
if (!resume) {
execFileSync("powershell", ["-NoProfile", "-NonInteractive", "-Command",
  `$shell = New-Object -ComObject WScript.Shell
$link = $shell.CreateShortcut(${literal(shortcut)})
$link.TargetPath = ${literal(helper)}
$link.Arguments = '--profile "Work Space"'
$link.WorkingDirectory = ${literal(fixture)}
$link.Save()`], { windowsHide: true, stdio: "pipe" });
fs.writeFileSync(path.join(fixture, "config", "settings.json"), JSON.stringify({
  version: 1, language: "zh-CN", autostart: false, autoArrange: false, manageSystemIcons: false,
  style: "solid", opacity: .9, themeMode: "system", iconSize: "medium", snapGrid: false,
  reducedMotion: true, onboarded: true, edgeDock: false, updateUrl: "", autoCheckUpdate: false,
}));
}

const delay = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
async function freePort() {
  const server = net.createServer();
  await new Promise((resolve, reject) => { server.once("error", reject); server.listen(0, "127.0.0.1", resolve); });
  const port = server.address().port;
  await new Promise((resolve) => server.close(resolve));
  return port;
}
const [port, controlPort] = await Promise.all([freePort(), freePort()]);
const env = { ...process.env, SAURA_LAUNCHER_SMOKE_ROOT: fixture, SAURA_LAUNCHER_SMOKE_PORT: String(port),
  SAURA_LAUNCHER_CONTROL_PORT: String(controlPort), SAURA_LAUNCHER_SMOKE_MARKER: receipt, SAURA_LAUNCHER_SMOKE_RESUME: resume ? '1' : '', SAURA_LAUNCHER_SMOKE_TIMEOUT: '120',
  SAURA_LAUNCHER_SMOKE_SETTINGS_COLD: process.argv.includes('--settings') ? '1' : '' };
// Compile before the UI deadline so a cold build is not mistaken for a window failure.
execFileSync("cargo", ["test", "--offline", "--test", "launcher_runtime", "--no-run"],
  { cwd: path.join(root, "src-tauri"), env, windowsHide: true, stdio: "pipe", maxBuffer: 16 * 1024 * 1024 });
const child = spawn("cargo", ["test", "--offline", "--test", "launcher_runtime", "runtime_tests::isolated_application_search_window",
  "--", "--ignored", "--exact", "--nocapture", "--test-threads=1"], { cwd: path.join(root, "src-tauri"), env, windowsHide: true });
let log = "", exited = false;
child.stdout.on("data", (chunk) => { log += chunk; });
child.stderr.on("data", (chunk) => { log += chunk; });
const exit = new Promise((resolve) => child.on("exit", (code) => { exited = true; resolve(code); }));
const started = Date.now();
async function until(check, label, timeout = 12000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    const result = await check();
    if (result) return result;
    if (exited) throw new Error(`Test process exited while waiting for ${label}: ${log}`);
    await delay(60);
  }
  throw new Error(`Timed out waiting for ${label}`);
}
async function targets() {
  try { return await (await fetch(`http://127.0.0.1:${port}/json/list`, { signal: AbortSignal.timeout(1000) })).json(); }
  catch { return []; }
}
async function control(action) {
  return new Promise((resolve, reject) => {
    const socket = net.connect(controlPort, "127.0.0.1");
    let text = "";
    socket.setTimeout(4000, () => socket.destroy(new Error("Control timed out")));
    socket.on("error", reject).on("data", (chunk) => { text += chunk; }).on("end", () => resolve(text));
    socket.on("connect", () => socket.end(action + "\n"));
  });
}
class Cdp {
  constructor(socket) {
    this.socket = socket; this.id = 0; this.pending = new Map();
    socket.addEventListener("message", ({ data }) => {
      const message = JSON.parse(String(data));
      const request = this.pending.get(message.id);
      if (request) { clearTimeout(request.timer); this.pending.delete(message.id); message.error ? request.reject(Error(message.error.message)) : request.resolve(message.result); }
    });
  }
  static async connect(target) {
    const socket = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => { socket.addEventListener("open", resolve, { once: true }); socket.addEventListener("error", reject, { once: true }); });
    return new Cdp(socket);
  }
  send(method, params = {}) {
    return new Promise((resolve, reject) => {
      const id = ++this.id;
      const timer = setTimeout(() => { this.pending.delete(id); reject(Error(`CDP ${method} timed out`)); }, 10000);
      this.pending.set(id, { resolve, reject, timer }); this.socket.send(JSON.stringify({ id, method, params }));
    });
  }
  async evaluate(expression) {
    const result = await this.send("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) throw Error(result.exceptionDetails.exception?.description || result.exceptionDetails.text);
    return result.result.value;
  }
  invoke(command, args = {}) { return this.evaluate(`window.__TAURI_INTERNALS__.invoke(${JSON.stringify(command)},${JSON.stringify(args)})`); }
  close() { this.socket.close(); for (const request of this.pending.values()) clearTimeout(request.timer); this.pending.clear(); }
}
let cdp;
const checks = [];
try {
  if (process.argv.includes('--settings')) {
    const target = await until(async () => (await targets()).find(item => item.url.includes('settings.html')), 'cold settings WebView', 35000);
    cdp = await Cdp.connect(target);
    await until(() => cdp.evaluate(`document.querySelector('.settings-header h1')?.textContent==='总体设置' && document.querySelectorAll('.settings-nav button').length===6`), 'cold settings UI');
    assert(!(await targets()).some(item => item.url.includes('search.html')), 'settings must render before any search WebView exists');
    fs.writeFileSync(path.join(fixture, 'settings-cold.png'), Buffer.from((await cdp.send('Page.captureScreenshot', {format: 'png'})).data, 'base64'));
    assert.equal((await control('SETTINGS_CLOSE')).trim(), 'Ok(())');
    cdp.close(); cdp = undefined;
    await until(async () => !(await targets()).some(item => item.url.includes('settings.html')), 'cold settings closed');
    assert(!exited, 'closing the only WebView must preserve the background application');
    assert.equal((await control('SETTINGS_EVENT')).trim(), 'Ok(())');
    cdp = await Cdp.connect(await until(async () => (await targets()).find(item => item.url.includes('settings.html')), 'settings reopened from event'));
    await until(() => cdp.evaluate(`document.querySelector('.settings-header h1')?.textContent==='总体设置'`), 'event settings UI');
    assert.equal(await cdp.evaluate(`window.__TAURI_INTERNALS__.invoke('open_settings', {section: '../invalid'}).then(() => null, error => String(error))`), '不支持的设置页面');
    await Promise.all(Array.from({length: 3}, () => cdp.invoke('open_settings', {section: 'general'})));
    assert.equal((await targets()).filter(item => item.url.includes('settings.html')).length, 1);
    assert.equal((await control('SETTINGS_CLOSE')).trim(), 'Ok(())');
    cdp.close(); cdp = undefined;
    await until(async () => !(await targets()).some(item => item.url.includes('settings.html')), 'event settings closed');
    checks.push('Shared production settings code renders as the first WebView, reopens from a main-thread event, rejects invalid sections and keeps one window under repeated IPC requests');
    assert.equal((await control('OPEN')).trim(), 'Ok(())');
  }
  const target = await until(async () => (await targets()).find((item) => item.type === "page" && item.url.includes("search.html")), "search WebView", 35000);
  cdp = await Cdp.connect(target);
  await until(() => cdp.evaluate("!!document.querySelector('.search-field input') && !!window.__TAURI_INTERNALS__"), "search UI");
  const snapshot = await until(async () => { const value = await cdp.invoke("launcher_snapshot"); return value.ready && !value.refreshing && value; }, "application catalog");
  const app = snapshot.apps.find((item) => item.name === "搜索联调应用");
  assert(app?.pinned); assert(snapshot.apps.length > 1);
  checks.push(`Real Windows catalog: ${snapshot.apps.length} entries; pinned fixture visible`);
  const selector = `.app-card-main[data-app-id="${app.id}"]`;
  const click = (selector) => cdp.evaluate(`document.querySelector(${JSON.stringify(selector)}).click(); true`);
  const setInput = (selector, value) => cdp.evaluate(`(() => { const input=document.querySelector(${JSON.stringify(selector)}); const prototype=input.tagName==='TEXTAREA'?HTMLTextAreaElement.prototype:HTMLInputElement.prototype; Object.getOwnPropertyDescriptor(prototype,'value').set.call(input,${JSON.stringify(value)}); input.dispatchEvent(new Event('input',{bubbles:true})); return true; })()`);
  if(process.argv.includes("--gesture-actions")) {
    const result=await runGestureActionChecks({fixture,receipt,app,cdp,until,control,targets,connect:target=>Cdp.connect(target)});
    cdp=result.cdp;checks.push(...result.checks);
  } else if(process.argv.includes("--gestures")) {
    const result=await runGestureChecks({fixture,cdp,until,control,targets,connect:target=>Cdp.connect(target)});
    cdp=result.cdp;checks.push(...result.checks);
  } else if(process.argv.includes('--custom-shortcuts')||process.argv.includes('--custom-reopen')) {
    const result=await runCustomShortcutChecks({fixture,data:everythingData,cdp,until,control,targets,connect:target=>Cdp.connect(target),reopenOnly:process.argv.includes('--custom-reopen')});
    cdp=result.cdp;checks.push(...result.checks);
  } else if(process.argv.includes('--settings')) {
    const result=await runSettingsChecks({fixture,cdp,until,click,control,targets,connect:target=>Cdp.connect(target)});
    cdp=result.cdp;checks.push(...result.checks);
  } else if (resume) {
    if(process.argv.includes('--shortcuts')){
      checks.push(...await runShortcutChecks({fixture,data:everythingData,cdp,until,click,setInput,control,targets,connect:target=>Cdp.connect(target)}));
    }else if(process.argv.includes('--modes')||process.argv.includes('--modes-reopen')){
      const result=await runModeChecks({fixture,data:everythingData,cdp,until,click,setInput,control,targets,connect:target=>Cdp.connect(target),reopenOnly:process.argv.includes('--modes-reopen')});
      cdp=result.cdp;checks.push(...result.checks);
    }else await runRemainingFileOperations({data:everythingData,cdp,until,click,setInput,receipt,checks,targets,skipCopy:process.argv.includes('--skip-copy'),copyOnly:process.argv.includes('--copy-only')});
  } else {
  await until(() => cdp.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`), "pinned card");
  await click(`button[aria-label="应用操作 · 搜索联调应用"]`);
  await until(() => cdp.evaluate("!!document.querySelector('.app-menu')"), "application menu");
  await cdp.evaluate("[...document.querySelectorAll('.app-menu button')].find(button=>button.textContent.includes('编辑别名')).click(); true");
  await until(() => cdp.evaluate("!!document.querySelector('textarea')"), "alias dialog");
  await setInput("textarea", "smoke, 启动测试" + (everythingData ? ', ' + everythingData.token : ''));
  await click(".launcher-dialog button[type=submit]");
  await until(async () => (await cdp.invoke("launcher_snapshot")).apps.find((item) => item.id === app.id)?.aliases.includes("启动测试"), "saved aliases");
  await setInput(".search-field input", "启动测试");
  await until(() => cdp.evaluate("document.querySelectorAll('.app-card').length===1"), "alias search result");
  checks.push("Alias editing and Chinese literal search use real IPC");
  for (let index = 0; index < 2; index++) {
    await until(() => cdp.evaluate("!!document.querySelector('.pin-button:not(:disabled)') && !document.querySelector('[role=dialog]')"), "available pin button");
    await cdp.evaluate("document.querySelector('.pin-button').focus(); true");
    await cdp.send("Input.dispatchKeyEvent", { type: "keyDown", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13, text: "\r", unmodifiedText: "\r" });
    await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", key: "Enter", code: "Enter", windowsVirtualKeyCode: 13 });
    await until(async () => (await cdp.invoke("launcher_snapshot")).apps.find((item) => item.id === app.id)?.pinned === (index === 1), "pin keyboard action");
  }
  assert(!fs.existsSync(receipt), "Enter on a pin button must not launch the selected app");
  checks.push("Pin/unpin via Enter does not accidentally launch");
  const status = await cdp.invoke("set_search_hotkey", { shortcut: "Ctrl+Alt+Shift+F24" });
  assert(status.registered);
  await control("BLOCK");
  await assert.rejects(() => cdp.invoke("set_search_hotkey", { shortcut: "Ctrl+Alt+Shift+F23" }));
  assert.equal((await cdp.invoke("get_search_hotkey")).shortcut, "Ctrl+Alt+Shift+F24");
  checks.push("Real hotkey registration and collision preserve prior shortcut");
  await cdp.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "light" }] });
  await setInput(".search-field input", "");
  await until(() => cdp.evaluate("!document.querySelector('.search-field input').value"), "homepage");
  fs.writeFileSync(path.join(fixture, "launcher-light.png"), Buffer.from((await cdp.send("Page.captureScreenshot", { format: "png" })).data, "base64"));
  await cdp.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: "dark" }] });
  await until(() => cdp.evaluate("document.documentElement.dataset.theme==='dark'"), "dark theme");
  fs.writeFileSync(path.join(fixture, "launcher-dark.png"), Buffer.from((await cdp.send("Page.captureScreenshot", { format: "png" })).data, "base64"));
  await cdp.send("Emulation.setDeviceMetricsOverride", { width: 320, height: 560, deviceScaleFactor: 1, mobile: false });
  assert(await cdp.evaluate("document.documentElement.scrollWidth<=320"));
  fs.writeFileSync(path.join(fixture, "launcher-320.png"), Buffer.from((await cdp.send("Page.captureScreenshot", { format: "png" })).data, "base64"));
  checks.push("Light/dark screenshots and 320px layout captured");
  await cdp.send("Emulation.clearDeviceMetricsOverride");
  await click("button[aria-label=关闭].close-button");
  cdp.close(); cdp = undefined;
  await until(async () => !(await targets()).some((item) => item.url.includes("search.html")), "WebView destruction");
  assert(!exited, "Closing search must not exit the background application");
  assert.equal((await control(everythingData ? "HOTKEY_MESSAGE" : "TRIGGER")).trim(), "Ok(())");
  const reopened = await until(async () => (await targets()).find((item) => item.url.includes("search.html")), "window reopened by global hotkey");
  cdp = await Cdp.connect(reopened);
  await until(() => cdp.evaluate("!!document.querySelector('.search-field input')"), "reopened UI");
  assert((await cdp.invoke("launcher_snapshot")).apps.find((item) => item.id === app.id).pinned);
  checks.push(everythingData ? "Registered hotkey message reconstructs the closed WebView (isolated dispatch)" : "Closed WebView is recreated by the registered global hotkey");
  await setInput(".search-field input", "smoke");
  await until(() => cdp.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`), "fixture search");
  await cdp.evaluate(`document.querySelector(${JSON.stringify(selector)}).dispatchEvent(new MouseEvent('dblclick',{bubbles:true})); true`);
  await until(() => fs.existsSync(receipt), "synthetic launch receipt");
  const launch = fs.readFileSync(receipt, "utf8");
  assert(launch.includes('["--profile", "Work Space"]')); assert(launch.includes(fixture));
  await until(async () => !(await targets()).some((item) => item.url.includes("search.html")), "automatic close after launch");
  checks.push("Original LNK arguments/workdir preserved; accepted launch closes window");
  cdp.close(); cdp = undefined;
  await control("OPEN");
  cdp = await Cdp.connect(await until(async () => (await targets()).find((item) => item.url.includes("search.html")), "history window"));
  const after = await until(async () => { try { return await cdp.invoke("launcher_snapshot"); } catch { return false; } }, "history snapshot");
  const history = after.apps.find((item) => item.id === app.id);
  assert.equal(history.launchCount, 1); assert(history.lastUsed > 0);
  checks.push("Exactly one successful launch recorded and preferences survive window recreation");
  if (everythingData) {
    await runEverythingChecks({fixture, data:everythingData, cdp, until, click, setInput, receipt, checks, targets, control});
  }
  }
  await control("QUIT");
  assert.equal(await exit, 0);
  const reportName=process.argv.includes('--settings')?'settings-report.json':process.argv.includes('--shortcuts')?'shortcuts-report.json':process.argv.includes('--modes-reopen')?'modes-reopen-report.json':process.argv.includes('--modes')?'modes-report.json':resume?(copyOnly?'copy-report.json':'remaining-report.json'):'report.json';
  const customReport=process.argv.includes("--gesture-actions")?"gesture-actions-report.json":process.argv.includes("--gestures")?"gestures-report.json":process.argv.includes('--custom-reopen')?'custom-reopen-report.json':process.argv.includes('--custom-shortcuts')?'custom-shortcuts-report.json':reportName;
  fs.writeFileSync(path.join(fixture, customReport), JSON.stringify({ passed: true, skipCopy: process.argv.includes('--skip-copy'), checks, durationMs: Date.now() - started }, null, 2));
  console.log(JSON.stringify({ passed: true, checks, output: fixture }));
} catch (error) {
  console.error(error.stack || String(error));
  if (cdp) {
    try {
      const state = await cdp.evaluate("({active:document.activeElement?.outerHTML,dialogs:document.querySelectorAll('[role=dialog]').length,errors:[...document.querySelectorAll('[role=alert]')].map(node=>node.textContent),body:document.body.innerText})");
      fs.writeFileSync(path.join(fixture, resume ? (copyOnly ? "copy-failure.json" : "remaining-failure.json") : "failure.json"), JSON.stringify({error:String(error),state}, null, 2));
      fs.writeFileSync(path.join(fixture, resume ? (copyOnly ? "copy-failure.png" : "remaining-failure.png") : "failure.png"), Buffer.from((await cdp.send("Page.captureScreenshot", {format:"png"})).data, "base64"));
    } catch {}
  }
  try { await control("QUIT"); } catch {}
  if (!exited) child.kill();
  process.exitCode = 1;
} finally {
  if(process.argv.includes("--gesture-actions")) fs.writeFileSync(receipt.replace(/\.txt$/, ".quit"), "stop fixture");
  cdp?.close();
  fs.writeFileSync(path.join(fixture, resume ? (copyOnly ? "copy-runtime.log" : "remaining-runtime.log") : "runtime.log"), log);
}
