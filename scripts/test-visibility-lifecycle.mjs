import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFileSync, mkdirSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

// 编译实际 fetch/accept/trim 定义；窗口与提取器替身不操作真实桌面。
const root = resolve(import.meta.dirname, "..");
const baseline = process.argv.find((value) => value.startsWith("--baseline="))?.slice(11);
const expectRetryFailure = process.argv.includes("--expect-retry-failure");
let native = readFileSync(resolve(root, "src-tauri/src/native/mod.rs"), "utf8");
if (baseline) {
  const result = spawnSync("git", ["show", baseline + ":src-tauri/src/native/mod.rs"], { cwd: root, encoding: "utf8", windowsHide: true, timeout: 5000 });
  assert.equal(result.status, 0, result.stderr);
  // 基线只适配已重命名的字段，保留原有缓存和结果接受逻辑。
  native = result.stdout.replaceAll("self.visible", "self.visibility.visible");
}
const pipeline = readFileSync(resolve(root, "src-tauri/src/native/icon_pipeline.rs"), "utf8");
const methods = native.slice(native.indexOf("    fn fetch_missing_icons("), native.indexOf("    fn refresh_items("));
const trim = pipeline.slice(pipeline.indexOf("pub(super) fn trim_raw("), pipeline.indexOf("#[cfg(test)]"));
assert(methods.includes("fn accept_icon(") && trim.includes("icons.retain"));
const directory = resolve(root, baseline ? ".smoke-test/visibility-lifecycle-baseline"
  : expectRetryFailure ? ".smoke-test/icon-retry-baseline" : ".smoke-test/visibility-lifecycle");
mkdirSync(directory, { recursive: true });
const fixture = readFileSync(resolve(root, "scripts/visibility-lifecycle-fixture.rs"), "utf8")
  .replace("/* VISIBILITY_PATH */", JSON.stringify(resolve(root, "src-tauri/src/native/visibility.rs")))
  .replace("/* PRODUCTION_METHODS */", methods)
  .replace("/* PRODUCTION_TRIM */", trim);
const source = resolve(directory, "main.rs"), binary = resolve(directory, "visibility-lifecycle.exe");
writeFileSync(source, fixture);
for (const [program, args] of [["rustc", ["--edition=2021", "--test", source, "-o", binary]], [binary, ["--test-threads=1"]]]) {
  const result = spawnSync(program, args, { encoding: "utf8", windowsHide: true, timeout: 30000 });
  const expected = (baseline || expectRetryFailure) && program === binary ? 101 : 0;
  assert.equal(result.status, expected, result.error?.message ?? result.stdout + result.stderr);
  if (program === binary) {
    writeFileSync(resolve(directory, "results.txt"), result.stdout + result.stderr);
    if (baseline) {
      for (const name of ["production_fetch_preserves_raw_gpu_and_identity_through_fifty_hide_show_cycles",
        "production_accept_keeps_hidden_inflight_results_and_rejects_replaced_sources"]) {
        assert(result.stdout.includes(name + " ... FAILED"), "baseline must reproduce " + name);
      }
      console.log("Baseline reproduced: hidden frames discard raw/GPU caches and reject in-flight results.");
    } else if (expectRetryFailure) {
      for (const name of ["production_two_failures_retry_after_cooldown_instead_of_permanent_placeholder",
        "production_cooldown_keeps_requests_bounded_and_schedules_automatic_recovery",
        "production_success_resets_failures_and_evicted_icons_can_recover_again",
        "production_long_failure_history_saturates_and_still_recovers"]) {
        assert(result.stdout.includes(name + " ... FAILED"), "old retry behavior must reproduce " + name);
      }
      process.stdout.write(result.stdout);
    } else {
      for (const name of ["production_two_failures_retry_after_cooldown_instead_of_permanent_placeholder",
        "production_cooldown_keeps_requests_bounded_and_schedules_automatic_recovery",
        "production_success_resets_failures_and_evicted_icons_can_recover_again",
        "production_long_failure_history_saturates_and_still_recovers",
        "production_hidden_failures_wait_until_shown_then_retry",
        "production_late_failure_does_not_poison_new_epoch_requests"]) {
        assert(result.stdout.includes(name + " ... ok"), "retry regression must run " + name);
      }
      process.stdout.write(result.stdout);
    }
  }
}
