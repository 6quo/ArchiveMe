/**
 * Builds the installer without the name of whoever builds it. The compiler
 * writes the path of each source file in the program, and those of the
 * dependencies are below the home folder: `C:\Users\<name>\.cargo`.
 */
import { spawnSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dirname, "..");
const hidden = { [homedir()]: "home", [root]: "archiveme" };

const flags = Object.entries(hidden).map(([path, name]) => `--remap-path-prefix=${path}=${name}`);
const { status } = spawnSync(process.execPath, [join(root, "node_modules/@tauri-apps/cli/tauri.js"), "build"], {
  cwd: root,
  stdio: "inherit",
  // This separator allows spaces in paths, unlike RUSTFLAGS.
  env: { ...process.env, CARGO_ENCODED_RUSTFLAGS: flags.join("\x1f") },
});
if (status !== 0) process.exit(status ?? 1);

const program = join(process.env.CARGO_TARGET_DIR ?? join(root, "target"), "release", "archiveme.exe");
const content = readFileSync(program).toString("latin1").toLowerCase();
const written = (path) => [path, path.replaceAll("\\", "/"), path.replaceAll("\\", "\\\\")];
const found = Object.keys(hidden)
  .flatMap(written)
  .filter((path) => content.includes(Buffer.from(path).toString("latin1").toLowerCase()));
if (found.length > 0) {
  console.error(`Do not publish this installer: the program contains ${found.join(", ")}`);
  process.exit(1);
}
console.log("The program does not contain the paths of this computer.");
