// Builds the core as Wasm and the JavaScript that loads it into `wasm/`.
import { execFileSync } from 'node:child_process';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, '../../..');
const target = process.env.CARGO_TARGET_DIR ?? resolve(root, 'target');
const run = (command, args) => execFileSync(command, args, { cwd: root, stdio: 'inherit' });

run('cargo', ['build', '--release', '-p', 'folio-web', '--target', 'wasm32-unknown-unknown']);
run('wasm-bindgen', [
  '--target',
  'web',
  '--out-dir',
  resolve(here, '../wasm'),
  resolve(target, 'wasm32-unknown-unknown/release/folio_web.wasm')
]);
