import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { basename, resolve } from "node:path";

// Explicit real folders only; helper mode never starts the desktop app.
const root = resolve(import.meta.dirname, "..");
const exe = resolve(process.argv[2] ?? "src-tauri/target/release/s-aura.exe");
const paths = process.argv.slice(3).map(path => resolve(path));
assert(paths.length > 0, "Usage: node scripts/test-folder-icon-versions.mjs <exe> <folder> [folder ...]");
const directory = resolve(root, ".smoke-test/folder-icon-versions");
mkdirSync(directory, { recursive: true });
const source = resolve(directory, "metadata.rs"), binary = resolve(directory, "metadata.exe");
writeFileSync(source, [
  'use std::os::windows::fs::MetadataExt;',
  'fn main() {',
  '    let path = std::env::args().nth(1).unwrap();',
  '    let target = std::path::Path::new(&path);',
  '    let entry = std::fs::read_dir(target.parent().unwrap()).unwrap().flatten()',
  '        .find(|entry| entry.path() == target).unwrap();',
  '    let meta = entry.metadata().unwrap();',
  '    assert!(meta.is_dir(), "explicit source must be a folder");',
  '    println!("{}:{}:{}:{}", meta.creation_time(), meta.last_write_time(), meta.file_size(), meta.file_attributes());',
  '}',
].join("\n"));
const compile = spawnSync("rustc", ["--edition=2021", source, "-o", binary],
  { encoding: "utf8", windowsHide: true, timeout: 30000 });
assert.equal(compile.status, 0, compile.error?.message ?? compile.stderr);
const results = [];
for (const id of paths) {
  const metadata = spawnSync(binary, [id], { encoding: "utf8", windowsHide: true, timeout: 5000 });
  assert.equal(metadata.status, 0, metadata.error?.message ?? metadata.stderr);
  const version = metadata.stdout.trim();
  for (const size of [48, 72]) {
    const started = Date.now();
    const request = { protocol: 1, requestId: "folder-version-regression", id, size, mode: "raw", version };
    const run = spawnSync(exe, ["--saura-shell-image-helper"], { input: JSON.stringify(request),
      encoding: "utf8", windowsHide: true, timeout: 5000, maxBuffer: 5*1024*1024 });
    assert.equal(run.status, 0, run.error?.message ?? run.stderr);
    const response = JSON.parse(run.stdout);
    assert.equal(response.error, null, basename(id) + ": " + response.error);
    assert(response.width > 0 && response.height > 0);
    const pixels = Buffer.from(response.payload, "base64");
    assert.equal(pixels.length, response.width * response.height * 4);
    assert(pixels.some((value, at) => at % 4 === 3 && value > 0), "folder icon must contain visible pixels");
    results.push({ name: basename(id), size, width: response.width, height: response.height, elapsedMs: Date.now()-started });
  }
  const stale = spawnSync(exe, ["--saura-shell-image-helper"], { input: JSON.stringify({
    protocol: 1, requestId: "stale-folder-version", id, size: 48, mode: "raw", version: "stale:" + version }),
    encoding: "utf8", windowsHide: true, timeout: 5000, maxBuffer: 5*1024*1024 });
  assert.equal(stale.status, 0);
  assert.match(JSON.parse(stale.stdout).error, /source changed/, "real version checks must stay active");
}
writeFileSync(resolve(directory, "results.json"), JSON.stringify({ exe, results }, null, 2));
console.log("Folder icon version checks passed for " + paths.length + " real folders at 48/72 px; stale versions remain rejected.");
