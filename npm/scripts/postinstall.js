// Downloads the matching anymux release binary into vendor/ unless one is already present.
// Mirrors how @deepseek-ai/dsh installs: npm global package + one command to launch the web UI.
import { spawnSync } from 'node:child_process';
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
  'win32-x64': { target: 'x86_64-pc-windows-msvc', legacy: 'x86_64-windows', ext: 'zip' },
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

const version = pkg.version;
const base = `https://github.com/paullbuth-arch/anymux/releases/download/v${version}`;
const names = [`anymux-v${version}-${info.target}.${info.ext}`, `anymux-v${version}-${info.legacy}.${info.ext}`];

const work = mkdtempSync(join(tmpdir(), 'anymux-install-'));
try {
  let archive = null;
  for (const name of names) {
    const file = join(work, name);
    const res = await fetch(`${base}/${name}`, { redirect: 'follow' });
    if (!res.ok) continue;
    const buf = Buffer.from(await res.arrayBuffer());
    writeFileSync(file, buf);
    archive = file;
    break;
  }
  if (!archive) {
    console.warn(`anymux: could not download a prebuilt binary from ${base}; set ANYMUX_BIN or install from source.`);
    process.exit(0);
  }
  // System tar (bsdtar on Windows 10+, GNU tar elsewhere) handles both zip and tar.gz.
  const unpack = join(work, 'unpack');
  mkdirSync(unpack, { recursive: true });
  const r = spawnSync('tar', ['-xf', archive, '-C', unpack], { stdio: 'inherit' });
  if (r.status !== 0) {
    console.warn('anymux: failed to unpack release archive (tar returned ' + r.status + ').');
    process.exit(0);
  }
  const found = [];
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const p = join(dir, name);
      if (statSync(p).isDirectory()) walk(p);
      else if (name === exe) found.push(p);
    }
  };
  walk(unpack);
  if (!found.length) {
    console.warn(`anymux: ${exe} not found in release archive.`);
    process.exit(0);
  }
  mkdirSync(dirname(dest), { recursive: true });
  copyFileSync(found[0], dest);
  if (process.platform !== 'win32') chmodSync(dest, 0o755);
  console.log(`anymux: installed ${exe} ${version} for ${key}`);
} catch (err) {
  console.warn(`anymux: binary download skipped (${err?.message ?? err}); set ANYMUX_BIN or install from source.`);
} finally {
  rmSync(work, { recursive: true, force: true });
}
