import { existsSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const pkgRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const exe = process.platform === 'win32' ? 'anymux.exe' : 'anymux';

/** Locate the native anymux executable for this platform. */
export function resolveBinary() {
  const candidates = [
    process.env.ANYMUX_BIN,
    join(pkgRoot, 'vendor', exe),
    // Development checkout when the npm folder is installed in place.
    join(pkgRoot, '..', 'target', 'release', exe),
    join(pkgRoot, '..', 'target', 'debug', exe),
  ];
  return candidates.find((p) => p && existsSync(p)) ?? null;
}

export { pkgRoot, exe };
