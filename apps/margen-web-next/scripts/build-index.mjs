// Builds the vault index (index-wasm/, core-index compiled to WebAssembly) into src/index-wasm/.
// Needs the wasm32-unknown-unknown target and a wasm-bindgen CLI that matches the crate's pin.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const app = fileURLToPath(new URL('..', import.meta.url));
const crate = `${app}index-wasm`;
const target = `${app}../../target/web-next-index`;
const pinned = /wasm-bindgen = "=([^"]+)"/.exec(readFileSync(`${crate}/Cargo.toml`, 'utf8'))[1];

const run = (command, args) => execFileSync(command, args, { cwd: crate, stdio: 'inherit', env: { ...process.env, CARGO_TARGET_DIR: target } });

let bindgen = 'wasm-bindgen';
try {
  execFileSync(bindgen, ['--version']);
} catch {
  bindgen = `${process.env.HOME}/.cargo/bin/wasm-bindgen`;
}
const version = execFileSync(bindgen, ['--version'], { encoding: 'utf8' }).trim();
if (version !== `wasm-bindgen ${pinned}`) {
  console.error(`${version} does not match the pinned wasm-bindgen ${pinned}; run cargo install --locked wasm-bindgen-cli --version ${pinned}`);
  process.exit(1);
}

run('cargo', ['build', '--release', '--locked', '--target', 'wasm32-unknown-unknown']);
run(bindgen, [
  '--target', 'web',
  '--out-dir', `${app}src/index-wasm`,
  `${target}/wasm32-unknown-unknown/release/margen_web_next_index.wasm`,
]);
