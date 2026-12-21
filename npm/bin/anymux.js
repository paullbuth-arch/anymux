#!/usr/bin/env node
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { resolveBinary } from '../lib/binary.js';

const binary = resolveBinary();
if (!binary) {
  console.error('anymux: native binary not found.');
  console.error('Reinstall the package (`npm i -g anymux`) or set ANYMUX_BIN to an anymux executable.');
  process.exit(1);
}

const child = spawn(binary, process.argv.slice(2), { stdio: 'inherit', windowsHide: false });
child.on('error', (err) => {
  console.error(`anymux: failed to launch ${binary}: ${err.message}`);
  process.exit(1);
});
child.on('exit', (code, signal) => {
  if (signal) process.kill(process.pid, signal);
  else process.exit(code ?? 1);
});
