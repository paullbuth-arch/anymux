// Downloads the matching anymux release binary into vendor/ unless one is already present.
// Mirrors how @deepseek-ai/dsh installs: npm global package + one command to launch the web UI.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const pkgRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const pkg = JSON.parse(readFileSync(join(pkgRoot, 'package.json'), 'utf8'));
const exe = process.platform === 'win32' ? 'anymux.exe' : 'anymux';
const dest = join(pkgRoot, 'vendor', exe);

if (existsSync(dest) || process.env.ANYMUX_SKIP_DOWNLOAD === '1') process.exit(0);

const targets = {
  'win32-x64': { target: 'x86_64-pc-windows-msvc', legacy: 'x86_64-windows', ext: 'tar.gz' },
  'linux-x64': { target: 'x86_64-unknown-linux-gnu', legacy: 'x86_64-linux', ext: 'tar.gz' },
  'darwin-arm64': { target: 'aarch64-apple-darwin', legacy: 'aarch64-macos', ext: 'tar.gz' },
  'darwin-x64': { target: 'x86_64-apple-darwin', legacy: 'x86_64-macos', ext: 'tar.gz' },
};
const key = `${process.platform}-${process.arch}`;
const info = targets[key];
if (!info) {
  console.warn(`anymux: no prebuilt binary for ${key}; install Rust and run 'cargo install --path crates/cli' instead.`);
  process.exit(0);
}

// On Windows, npm scripts inherit the caller's PATH; under Git Bash `tar` resolves to
// GNU tar (which cannot read zip). Use the system bsdtar explicitly.
function resolveTar() {
  if (process.platform === 'win32') {
    const sysTar = join(process.env.SystemRoot || process.env.windir || 'C:\\Windows', 'System32', 'tar.exe');
    if (existsSync(sysTar)) return sysTar;
  }
  return 'tar';
}

const version = pkg.version;
const base = `https://github.com/paullbuth-arch/anymux/releases/download/v${version}`;
const names = [`anymux-v${version}-${info.target}.${info.ext}`, `anymux-v${version}-${info.legacy}.${info.ext}`];
const TIMEOUT_MS = 60_000;

function fail(message) {
  console.warn(`anymux: ${message}`);
  process.exit(1);
}

const work = mkdtempSync(join(tmpdir(), 'anymux-install-'));
try {
  let archive = null;
  let archiveName = null;
  for (const name of names) {
    const file = join(work, name);
    const res = await fetch(`${base}/${name}`, { redirect: 'follow', signal: AbortSignal.timeout(TIMEOUT_MS) });
    if (!res.ok) continue;
    const buf = Buffer.from(await res.arrayBuffer());
    if (!buf.length) continue;

    // Verify against the per-asset `.sha256` sidecar when the release provides one.
    let expected = null;
    try {
      const sumRes = await fetch(`${base}/${name}.sha256`, { redirect: 'follow', signal: AbortSignal.timeout(TIMEOUT_MS) });
      if (sumRes.ok) expected = (await sumRes.text()).trim().split(/\s+/)[0]?.toLowerCase() ?? null;
    } catch {
      // Sidecar is optional; skip verification if it is unavailable.
    }
    if (expected) {
      const actual = createHash('sha256').update(buf).digest('hex');
      if (actual !== expected) fail(`checksum mismatch for ${name} (expected ${expected}, got ${actual})`);
    }

    writeFileSync(file, buf);
    archive = file;
    archiveName = name;
    break;
  }
  if (!archive) fail(`could not download a prebuilt binary from ${base}; set ANYMUX_BIN or install from source.`);

  // System tar (bsdtar on Windows, GNU tar elsewhere); we always publish tar.gz,
  // which both can extract.
  const unpack = join(work, 'unpack');
  mkdirSync(unpack, { recursive: true });
  const r = spawnSync(resolveTar(), ['-xf', archive, '-C', unpack], { stdio: 'inherit' });
  if (r.status !== 0) fail(`failed to unpack ${archiveName} (tar returned ${r.status}).`);
  const found = [];
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const p = join(dir, name);
      if (statSync(p).isDirectory()) walk(p);
      else if (name === exe) found.push(p);
    }
  };
  walk(unpack);
  if (!found.length) fail(`${exe} not found in ${archiveName}.`);
  mkdirSync(dirname(dest), { recursive: true });
  copyFileSync(found[0], dest);
  if (process.platform !== 'win32') chmodSync(dest, 0o755);
  console.log(`anymux: installed ${exe} ${version} for ${key}`);
} catch (err) {
  fail(`binary download failed (${err?.message ?? err}); set ANYMUX_BIN or install from source.`);
} finally {
  rmSync(work, { recursive: true, force: true });
}
