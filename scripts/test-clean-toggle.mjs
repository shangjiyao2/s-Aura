import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

// Compile the production inactive-region branch and desktop-click predicate.
// Windows hit testing and desktop snapshots are substitutes; no real mouse input.
const root = resolve(import.meta.dirname, "..");
const baseline = process.argv.includes("--expect-baseline-failure");
const native = readFileSync(resolve(root, "src-tauri/src/native/mod.rs"), "utf8");
const hook = readFileSync(resolve(root, "src-tauri/src/desktop/click_through.rs"), "utf8");
function section(source, start, end) {
  const first = source.indexOf(start);
  const last = source.indexOf(end, first);
  assert(first >= 0 && last > first, "production section must exist");
  return source.slice(first, last);
}
const inactive = section(native, "    fn update_regions(&self) {", "        // 交互进行中") + "    }\n";
const blank = section(hook, "fn desktop_blank(", "fn observe_desktop_down(");
const predicate = section(hook.slice(hook.indexOf("fn on_desktop_lbutton(")),
  "    let on_desktop = {", "    let last =");
const fixture = readFileSync(resolve(root, "scripts/clean-toggle-fixture.rs"), "utf8")
  .replace("/* VISIBILITY_PATH */", JSON.stringify(resolve(root, "src-tauri/src/native/visibility.rs")))
  .replace("/* INACTIVE_REGIONS */", inactive)
  .replace("/* DESKTOP_BLANK */", blank)
  .replace("/* CLICK_PREDICATE */", predicate);
const directory = resolve(root, baseline ? ".smoke-test/clean-toggle-baseline" : ".smoke-test/clean-toggle");
mkdirSync(directory, { recursive: true });
const source = resolve(directory, "main.rs");
const binary = resolve(directory, "clean-toggle.exe");
writeFileSync(source, fixture);
const compile = spawnSync("rustc", ["--edition=2021", "--test", source, "-o", binary],
  { encoding: "utf8", windowsHide: true, timeout: 30000 });
assert.equal(compile.status, 0, compile.error?.message ?? compile.stdout + compile.stderr);
const run = spawnSync(binary, ["--test-threads=1"],
  { encoding: "utf8", windowsHide: true, timeout: 10000 });
writeFileSync(resolve(directory, "results.txt"), run.stdout + run.stderr);
assert.equal(run.status, baseline ? 101 : 0, run.error?.message ?? run.stdout + run.stderr);
if (baseline) {
  for (const test of ["clean_hide_allows_restoration_over_invisible_icons",
    "stale_interactive_cache_does_not_block_blank_clicks"]) {
    assert(run.stdout.includes(test + " ... FAILED"), "must reproduce " + test);
  }
}
process.stdout.write(run.stdout);
