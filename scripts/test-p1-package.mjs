// Run with: node --test scripts/test-p1-package.mjs
import assert from "node:assert/strict";
import { after, mock, test } from "node:test";
import nativeFs from "node:fs";
import childProcess from "node:child_process";
import { syncBuiltinESMExports } from "node:module";
import { dirname, relative, resolve, sep } from "node:path";

// Fail closed even if a regression accidentally runs packaging during import.
const nativeCalls = [];
for (const [module, methods] of [
  [nativeFs, ["cpSync", "copyFileSync", "mkdirSync", "mkdtempSync", "writeFileSync", "renameSync", "rmSync", "rmdirSync", "unlinkSync"]],
  [childProcess, ["execSync", "execFileSync", "spawnSync", "exec", "execFile", "spawn"]],
]) {
  for (const method of methods) {
    mock.method(module, method, () => {
      nativeCalls.push(method);
      throw new Error(`native ${method} is forbidden in packaging tests`);
    });
  }
}
syncBuiltinESMExports();
const { packagePortable } = await import("./package-portable.mjs");
after(() => {
  mock.restoreAll();
  syncBuiltinESMExports();
  assert.deepEqual(nativeCalls, [], "tests must never mutate real files or launch native processes");
});

const within = (directory, path) => path === directory || path.startsWith(directory + sep);
const ioError = (code, path) => Object.assign(new Error(`${code}: ${path}`), { code });
const expectedReadme = (version) => [
  `s-Aura v${version} — lightweight desktop icon fences for Windows 10/11`,
  "",
  "双击 s-Aura.exe 启动（绿色便携，配置保存在本目录 config/）。",
  "Run s-Aura.exe. Portable: all config stays in this folder.",
  "",
  "详细说明见 deployment.md / See deployment.md for details.",
].join("\r\n");

function fixture({ version = "1.2.1", activeExe = false } = {}) {
  const projectRoot = resolve("/virtual/s-Aura [packaging]'s");
  const outDir = resolve(projectRoot, "dist-portable");
  const liveDir = resolve(outDir, "s-Aura");
  const exe = resolve(projectRoot, "src-tauri/target/release/s-aura.exe");
  const manifest = resolve(projectRoot, "package.json");
  const zipName = `s-Aura-${version}-portable.zip`;
  const zip = resolve(outDir, zipName);
  const otherZip = resolve(outDir, "s-Aura-1.0.0-portable.zip");
  const entries = new Map();
  const calls = [];
  const stages = [];
  let nextIno = 1;

  function addDirectory(path) {
    if (entries.has(path)) return;
    if (dirname(path) !== path) addDirectory(dirname(path));
    entries.set(path, { type: "directory", ino: nextIno++ });
  }
  function putFile(path, data) {
    addDirectory(dirname(path));
    entries.set(path, { type: "file", ino: nextIno++, data: Buffer.from(data) });
  }
  function entry(path) {
    if (!entries.has(path)) throw ioError("ENOENT", path);
    return entries.get(path);
  }
  function record(method, ...paths) {
    calls.push({ method, paths });
    if (activeExe && paths.some((path) => within(liveDir, path))) {
      throw ioError("EBUSY", "running portable application");
    }
  }
  function stat(path) {
    const value = entry(path);
    return {
      dev: 1, ino: value.ino, size: value.data?.length ?? 0,
      isDirectory: () => value.type === "directory",
      isFile: () => value.type === "file",
      isSymbolicLink: () => value.type === "symlink",
    };
  }
  function snapshotLive() {
    return [...entries].filter(([path]) => within(liveDir, path)).map(([path, value]) => [
      path, value.data ? { ...value, data: Buffer.from(value.data) } : { ...value },
    ]);
  }

  putFile(exe, "new release executable");
  putFile(manifest, JSON.stringify({ version }));
  putFile(resolve(liveDir, "s-Aura.exe"), "running old executable");
  putFile(resolve(liveDir, "README.txt"), "existing README");
  for (const name of ["settings", "rules", "layout"]) {
    putFile(resolve(liveDir, `config/${name}.json`), `{"name":"${name}","user":"原有配置"}`);
    putFile(resolve(liveDir, `config/${name}.json.bak`), Buffer.from([0, 255, 13, 10, 42]));
  }
  putFile(resolve(liveDir, "cache/icon.bin"), Buffer.from([1, 2, 3]));
  putFile(resolve(liveDir, "logs/app.log"), "private log data");
  putFile(zip, "previous versioned archive");
  putFile(otherZip, "unrelated older archive");
  const liveBefore = snapshotLive();
  const previousZip = Buffer.from(entry(zip).data);
  const previousOtherZip = Buffer.from(entry(otherZip).data);

  const fs = {
    existsSync(path) { record("existsSync", path); return entries.has(path); },
    realpathSync(path) { record("realpathSync", path); return entry(path).target ?? path; },
    lstatSync(path) { record("lstatSync", path); return stat(path); },
    statSync(path) { record("statSync", path); return stat(path); },
    readFileSync(path, encoding) {
      record("readFileSync", path);
      return encoding ? entry(path).data.toString(encoding) : Buffer.from(entry(path).data);
    },
    mkdtempSync(prefix) {
      record("mkdtempSync", prefix);
      assert.equal(dirname(prefix), projectRoot);
      const path = prefix + String(stages.length + 1).padStart(6, "0");
      assert.equal(entries.has(path), false);
      addDirectory(path);
      stages.push(path);
      return path;
    },
    mkdirSync(path, options = {}) {
      record("mkdirSync", path);
      if (entries.has(path)) {
        if (options.recursive && entry(path).type !== "file") return;
        throw ioError("EEXIST", path);
      }
      if (!options.recursive) assert.equal(entry(dirname(path)).type, "directory");
      addDirectory(path);
    },
    copyFileSync(source, destination) {
      record("copyFileSync", source, destination);
      assert.equal(entry(dirname(destination)).type, "directory");
      putFile(destination, entry(source).data);
    },
    writeFileSync(path, data) {
      record("writeFileSync", path);
      assert.equal(entry(dirname(path)).type, "directory");
      putFile(path, data);
    },
    renameSync(source, destination) {
      record("renameSync", source, destination);
      assert.ok(stages.some((stage) => within(stage, source)));
      assert.equal(destination, zip, "publish only the versioned zip");
      assert.equal(entry(source).type, "file");
      if (entries.has(destination) && entry(destination).type === "directory") {
        throw ioError("EISDIR", destination);
      }
      entries.set(destination, entry(source));
      entries.delete(source);
    },
    rmSync(path, options) {
      record("rmSync", path);
      assert.ok(stages.includes(path), "cleanup must target an exclusively created staging directory");
      assert.deepEqual(options, { recursive: true, force: true });
      for (const key of entries.keys()) {
        if (within(path, key)) entries.delete(key);
      }
    },
  };

  function execFile(command, args, options) {
    record("execFile");
    const stage = stages.at(-1);
    const appDir = resolve(stage, "s-Aura");
    const stagedZip = resolve(stage, zipName);
    const quote = (value) => `'${value.replaceAll("'", "''")}'`;
    assert.equal(command, "powershell");
    assert.deepEqual(args, [
      "-NoProfile", "-NonInteractive", "-Command",
      `$ErrorActionPreference = 'Stop'; Compress-Archive -LiteralPath ${quote(appDir)} -DestinationPath ${quote(stagedZip)} -CompressionLevel Optimal`,
    ]);
    assert.deepEqual(options, { windowsHide: true });
    // A serialized manifest stands in for a zip; no archive utility is invoked.
    const contents = [...entries].filter(([path, value]) => within(appDir, path) && value.type === "file")
      .map(([path, value]) => ({ name: relative(stage, path).split(sep).join("/"), data: value.data.toString("base64") }))
      .sort((a, b) => a.name.localeCompare(b.name));
    fs.writeFileSync(stagedZip, JSON.stringify(contents));
  }

  return {
    projectRoot, outDir, liveDir, exe, manifest, zip, zipName, entries, calls, stages, fs, execFile, previousZip,
    run: (overrides = {}) => packagePortable({ projectRoot, fs, execFile, ...overrides }),
    contents: () => new Map(JSON.parse(entry(zip).data.toString()).map(({ name, data }) => [name, Buffer.from(data, "base64")])),
    assertPreserved() {
      assert.deepEqual(snapshotLive(), liveBefore, "live files, directories and bytes must remain untouched");
      assert.deepEqual(entry(otherZip).data, previousOtherZip, "other release archives must remain untouched");
    },
    assertCleaned() {
      assert.deepEqual(calls.filter(({ method }) => method === "rmSync").map(({ paths }) => paths[0]), stages);
      assert.ok(stages.every((stage) => ![...entries.keys()].some((path) => within(stage, path))));
    },
  };
}

function assertUnpublished(f) {
  f.assertPreserved();
  assert.deepEqual(f.entries.get(f.zip).data, f.previousZip);
  assert.equal(f.calls.some(({ method }) => method === "renameSync"), false);
}

test("import is inert and never launches packaging", () => {
  assert.deepEqual(nativeCalls, []);
});

test("preserves existing config and packages only the release exe and unchanged README", () => {
  const f = fixture();
  const result = f.run();
  const contents = f.contents();
  assert.equal(result.zip, f.zip);
  assert.deepEqual([...contents.keys()], ["s-Aura/README.txt", "s-Aura/s-Aura.exe"]);
  assert.deepEqual(contents.get("s-Aura/s-Aura.exe"), f.entries.get(f.exe).data);
  assert.equal(contents.get("s-Aura/README.txt").toString(), expectedReadme("1.2.1"));
  assert.equal(result.exeSize, f.entries.get(f.exe).data.length);
  assert.equal(result.zipSize, f.entries.get(f.zip).data.length);
  f.assertPreserved();
  f.assertCleaned();
});

test("a locked running executable does not prevent packaging and is never accessed", () => {
  const f = fixture({ activeExe: true });
  f.run();
  assert.equal(f.calls.some(({ paths }) => paths.some((path) => within(f.liveDir, path))), false);
  f.assertPreserved();
  f.assertCleaned();
});

test("repeated packaging uses unique staging and replaces only the completed versioned zip", () => {
  const f = fixture({ version: "1.2.1-rc.1+build.42" });
  f.run();
  f.run();
  assert.equal(new Set(f.stages).size, 2);
  assert.ok(f.stages.every((stage) => dirname(stage) === f.projectRoot && !within(f.outDir, stage)));
  assert.equal(f.contents().get("s-Aura/README.txt").toString(), expectedReadme("1.2.1-rc.1+build.42"));
  f.assertPreserved();
  f.assertCleaned();
});

test("missing release exe fails before creating staging or changing output", () => {
  const f = fixture();
  f.entries.delete(f.exe);
  assert.throws(() => f.run(), /release exe not found/);
  assert.equal(f.stages.length, 0);
  assertUnpublished(f);
  f.assertCleaned();
});

test("malformed package metadata fails before creating staging", () => {
  const f = fixture();
  f.entries.get(f.manifest).data = Buffer.from("{");
  assert.throws(() => f.run(), SyntaxError);
  assert.equal(f.stages.length, 0);
  assertUnpublished(f);
});

test("unsafe versions cannot escape the artifact directory or enter PowerShell syntax", () => {
  for (const version of ["../s-Aura/config", "..\\s-Aura\\config", "1.2.1'", "1.2.1\n", "", null, 123]) {
    const f = fixture();
    f.entries.get(f.manifest).data = Buffer.from(JSON.stringify({ version }));
    assert.throws(() => f.run(), /invalid package version/);
    assert.equal(f.stages.length, 0);
    assertUnpublished(f);
  }
});

for (const method of ["mkdtempSync", "mkdirSync", "copyFileSync", "writeFileSync", "renameSync"]) {
  test(`${method} failure preserves live data and the previous archive`, () => {
    const f = fixture({ activeExe: true });
    const failure = ioError("EACCES", method);
    f.fs[method] = () => { throw failure; };
    assert.throws(() => f.run(), (error) => error === failure);
    assertUnpublished(f);
    f.assertCleaned();
  });
}

test("archive failure cleans only owned staging, including a partial archive", () => {
  const f = fixture({ activeExe: true });
  const failure = new Error("Compress-Archive failed");
  assert.throws(() => f.run({ execFile() {
    f.fs.writeFileSync(resolve(f.stages.at(-1), f.zipName), "partial archive");
    throw failure;
  } }), (error) => error === failure);
  assertUnpublished(f);
  f.assertCleaned();
});

test("archive success without an output file cannot replace a previous zip", () => {
  const f = fixture();
  assert.throws(() => f.run({ execFile() {} }), { code: "ENOENT" });
  assertUnpublished(f);
  f.assertCleaned();
});

test("an empty archive cannot replace a previous zip", () => {
  const f = fixture();
  assert.throws(() => f.run({ execFile() {
    f.fs.writeFileSync(resolve(f.stages.at(-1), f.zipName), "");
  } }), /portable archive is empty/);
  assertUnpublished(f);
  f.assertCleaned();
});

for (const type of ["symlink", "redirected realpath"]) {
  test(`a ${type} output directory is never used to publish`, () => {
    const f = fixture();
    f.entries.get(f.outDir).target = f.liveDir;
    if (type === "symlink") f.entries.get(f.outDir).type = "symlink";
    assert.throws(() => f.run(), /unsafe portable output directory/);
    assertUnpublished(f);
    f.assertCleaned();
  });
}

test("an invalid staging path is neither used nor recursively removed", () => {
  for (const target of ["root", "output", "live", "prefix only", "outside"]) {
    const f = fixture();
    const path = {
      root: f.projectRoot,
      output: f.outDir,
      live: f.liveDir,
      "prefix only": resolve(f.projectRoot, ".s-aura-portable-"),
      outside: resolve(dirname(f.projectRoot), ".s-aura-portable-foreign"),
    }[target];
    f.fs.mkdtempSync = () => path;
    assert.throws(() => f.run(), /unsafe portable staging path/);
    assert.equal(f.calls.some(({ method }) => method === "rmSync" || method === "execFile"), false);
    assertUnpublished(f);
  }
});

for (const change of ["symlink", "redirected realpath", "replaced identity"]) {
  test(`staging with ${change} is not published or recursively removed`, () => {
    const f = fixture();
    assert.throws(() => f.run({ execFile(...args) {
      f.execFile(...args);
      const stage = f.entries.get(f.stages.at(-1));
      if (change === "replaced identity") stage.ino++;
      else stage.target = f.liveDir;
      if (change === "symlink") stage.type = "symlink";
    } }), /staging directory is no longer owned/);
    assert.equal(f.calls.some(({ method }) => method === "rmSync"), false);
    assertUnpublished(f);
  });
}

test("cleanup failure retains both the packaging error and the cleanup error", () => {
  const f = fixture();
  const archiveFailure = new Error("archive failed");
  const cleanupFailure = ioError("EACCES", "staging cleanup");
  f.fs.rmSync = (path) => {
    assert.ok(f.stages.includes(path));
    throw cleanupFailure;
  };
  assert.throws(() => f.run({ execFile() { throw archiveFailure; } }), (error) => {
    assert.ok(error instanceof AggregateError);
    assert.deepEqual(error.errors, [archiveFailure, cleanupFailure]);
    return true;
  });
  assert.ok(f.entries.has(f.stages[0]), "failed cleanup must not escalate to deleting the output directory");
  assertUnpublished(f);
});
