// T6-1: package the portable zip from the release build.
import * as nativeFs from "fs";
import { execFileSync } from "child_process";
import { basename, dirname, resolve } from "path";
import { fileURLToPath } from "url";

const script = fileURLToPath(import.meta.url);
const root = dirname(dirname(script));
const stagingPrefix = ".s-aura-portable-";
const psLiteral = (value) => `'${value.replaceAll("'", "''")}'`;

function checkStaging(fs, projectRoot, stagingDir, expected) {
  if (dirname(stagingDir) !== projectRoot ||
      !basename(stagingDir).startsWith(stagingPrefix) ||
      basename(stagingDir) === stagingPrefix) {
    throw new Error(`unsafe portable staging path: ${stagingDir}`);
  }
  const stat = fs.lstatSync(stagingDir);
  if (!stat.isDirectory() || stat.isSymbolicLink() ||
      fs.realpathSync(stagingDir) !== stagingDir ||
      (expected && (stat.dev !== expected.dev || stat.ino !== expected.ino))) {
    throw new Error(`portable staging directory is no longer owned: ${stagingDir}`);
  }
  return stat;
}

// Injectable I/O keeps regression tests away from the running portable app.
export function packagePortable({ projectRoot = root, fs = nativeFs, execFile = execFileSync } = {}) {
  projectRoot = fs.realpathSync(projectRoot);
  const exe = resolve(projectRoot, "src-tauri/target/release/s-aura.exe");
  if (!fs.existsSync(exe)) {
    throw new Error("release exe not found — run `pnpm tauri build --no-bundle` first");
  }

  // 版本号单一来源：package.json（与 Cargo.toml / tauri.conf.json 同步维护）
  const version = JSON.parse(fs.readFileSync(resolve(projectRoot, "package.json"), "utf8")).version;
  if (typeof version !== "string" || !version || /[^0-9A-Za-z.+-]/.test(version)) {
    throw new Error("invalid package version for portable zip filename");
  }
  const outDir = resolve(projectRoot, "dist-portable");
  const zipName = `s-Aura-${version}-portable.zip`;
  const zip = resolve(outDir, zipName);
  // Never use dist-portable/s-Aura as a build or cleanup directory.
  const stagingDir = fs.mkdtempSync(resolve(projectRoot, stagingPrefix));
  const stagingStat = checkStaging(fs, projectRoot, stagingDir);
  let failure;
  try {
    const appDir = resolve(stagingDir, "s-Aura");
    const stagedZip = resolve(stagingDir, zipName);
    fs.mkdirSync(appDir);
    fs.copyFileSync(exe, resolve(appDir, "s-Aura.exe"));
    fs.writeFileSync(
      resolve(appDir, "README.txt"),
      [
        `s-Aura v${version} — lightweight desktop icon fences for Windows 10/11`,
        "",
        "双击 s-Aura.exe 启动（绿色便携，配置保存在本目录 config/）。",
        "Run s-Aura.exe. Portable: all config stays in this folder.",
        "",
        "详细说明见 deployment.md / See deployment.md for details.",
      ].join("\r\n"),
    );

    execFile("powershell", [
      "-NoProfile", "-NonInteractive", "-Command",
      `$ErrorActionPreference = 'Stop'; Compress-Archive -LiteralPath ${psLiteral(appDir)} -DestinationPath ${psLiteral(stagedZip)} -CompressionLevel Optimal`,
    ], { windowsHide: true });

    checkStaging(fs, projectRoot, stagingDir, stagingStat);
    const exeSize = fs.statSync(resolve(appDir, "s-Aura.exe")).size;
    const zipStat = fs.statSync(stagedZip);
    if (!zipStat.isFile() || zipStat.size === 0) {
      throw new Error("portable archive is empty or not a file");
    }
    fs.mkdirSync(outDir, { recursive: true });
    const outStat = fs.lstatSync(outDir);
    if (!outStat.isDirectory() || outStat.isSymbolicLink() || fs.realpathSync(outDir) !== outDir) {
      throw new Error(`unsafe portable output directory: ${outDir}`);
    }
    // Same-volume rename publishes only the completed zip; other output stays intact.
    fs.renameSync(stagedZip, zip);
    return { zip, exeSize, zipSize: zipStat.size };
  } catch (error) {
    failure = error;
    throw error;
  } finally {
    try {
      checkStaging(fs, projectRoot, stagingDir, stagingStat);
      fs.rmSync(stagingDir, { recursive: true, force: true });
    } catch (error) {
      if (failure) {
        throw new AggregateError([failure, error], `${failure.message}; staging cleanup failed: ${error.message}`);
      }
      throw error;
    }
  }
}

if (process.argv[1] && resolve(process.argv[1]) === script) {
  try {
    const { zip, exeSize, zipSize } = packagePortable();
    const mb = (size) => (size / 1024 / 1024).toFixed(2);
    console.log(`exe:  ${mb(exeSize)} MB`);
    console.log(`zip:  ${mb(zipSize)} MB -> ${zip}`);
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}
