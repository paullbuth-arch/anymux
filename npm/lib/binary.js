import { existsSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const pkgRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const exe = process.platform === 'win32' ? 'anymux.exe' : 'anymux';

/** Locate the native anymux executable for this platform. */
export function resolveBinary() {
  if (process.env.ANYMUX_BIN) {
    // Explicit override: do not silently fall back to a different binary.
    return existsSync(process.env.ANYMUX_BIN) ? process.env.ANYMUX_BIN : null;
  }
  const candidates = [join(pkgRoot, 'vendor', exe)];
  // Development checkout when the npm folder is installed in place (not inside node_modules).
  if (existsSync(join(pkgRoot, '..', 'Cargo.toml'))) {
    candidates.push(join(pkgRoot, '..', 'target', 'release', exe));
    candidates.push(join(pkgRoot, '..', 'target', 'debug', exe));
  }
  return candidates.find((p) => existsSync(p)) ?? null;
}

export { pkgRoot, exe };
