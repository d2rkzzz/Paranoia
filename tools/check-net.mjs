// Network guard: only src/lib/net.ts may import the Tauri HTTP plugin.
// Every other file goes through net.ts, so the allowed hosts stay in one
// place (src-tauri/capabilities/default.json). Plain Node, no deps.
//   node tools/check-net.mjs
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
const rootFlag = args.indexOf("--root");
const root =
  rootFlag >= 0 ? args[rootFlag + 1] : join(dirname(fileURLToPath(import.meta.url)), "..");
const allowed = join("src", "lib", "net.ts");
const needle = "@tauri-apps/plugin-http";

const bad = [];
const walk = (dir) => {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const path = join(dir, entry.name);
    if (entry.isDirectory()) walk(path);
    else if (/\.(ts|tsx|js|jsx|mjs)$/.test(entry.name)) {
      const rel = relative(root, path);
      if (rel !== allowed && readFileSync(path, "utf8").includes(needle)) bad.push(rel);
    }
  }
};
walk(join(root, "src"));
walk(join(root, "tests"));

if (bad.length) {
  for (const file of bad)
    console.error(`mismatch: ${file} imports ${needle}, only src/lib/net.ts may`);
  process.exit(1);
}
console.log(`only src/lib/net.ts imports ${needle}`);
