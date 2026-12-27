// Version agreement check. No dependencies, plain Node.
//   node tools/check-versions.mjs            every version spot agrees
//   node tools/check-versions.mjs v0.4.2     every spot matches the tag
//   node tools/check-versions.mjs --core     package/lock/tauri/Cargo only
// Packaging manifests lag between releases, so main and PR builds use
// --core. Tag builds check everything and fail before anything is built.
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const args = process.argv.slice(2);
const rootFlag = args.indexOf("--root");
const root =
  rootFlag >= 0 ? args[rootFlag + 1] : join(dirname(fileURLToPath(import.meta.url)), "..");
const rest =
  rootFlag >= 0
    ? args.filter((a, i) => a !== "--root" && i !== rootFlag + 1)
    : args;
const coreOnly = rest.includes("--core");
const tag = rest.find((a) => a !== "--core");

const read = (p) => readFileSync(join(root, p), "utf8");
const jsonVersion = (p) => JSON.parse(read(p)).version;
const matchVersion = (p, re) => {
  const m = read(p).match(re);
  if (!m) throw new Error(`no version found in ${p}`);
  return m[1];
};

const lock = JSON.parse(read("package-lock.json"));
const bucket = JSON.parse(read("bucket/paranoia.json"));
const all = [
  ["package.json", jsonVersion("package.json")],
  ["package-lock.json", lock.version],
  ["package-lock.json packages[\"\"]", lock.packages[""].version],
  ["src-tauri/tauri.conf.json", jsonVersion("src-tauri/tauri.conf.json")],
  ["src-tauri/Cargo.toml", matchVersion("src-tauri/Cargo.toml", /^version\s*=\s*"([^"]+)"/m)],
  ["packaging/chocolatey/paranoia.nuspec", matchVersion("packaging/chocolatey/paranoia.nuspec", /<version>([^<]+)<\/version>/)],
  ["bucket/paranoia.json", bucket.version],
];
// Full/tag mode also pins the public copy: README badge, What's new
// heading and download filename, plus the Chocolatey install URL.
// These lag on main between releases (released features only), so
// --core skips them; a tag build fails until they catch up.
if (!coreOnly) {
  all.push(
    ["README.md badge", matchVersion("README.md", /badge\/version-([0-9][^-]*)-/)],
    ["README.md what's new", matchVersion("README.md", /## What's new in ([0-9][^\s]*)/)],
    ["README.md download", matchVersion("README.md", /Paranoia_([0-9][^_]*)_x64-setup\.exe/)],
    ["packaging/chocolatey/tools/chocolateyInstall.ps1", matchVersion("packaging/chocolatey/tools/chocolateyInstall.ps1", /releases\/download\/v([^/]+)\//)],
    ["packaging/chocolatey/tools/VERIFICATION.txt", matchVersion("packaging/chocolatey/tools/VERIFICATION.txt", /releases\/download\/v([^/]+)\//)],
    ["nuspec iconUrl", matchVersion("packaging/chocolatey/paranoia.nuspec", /Paranoia@v([^/]+)\//)],
    ["nuspec releaseNotes", matchVersion("packaging/chocolatey/paranoia.nuspec", /releases\/tag\/v([^<]+)</)],
    ["bucket/paranoia.json url", bucket.architecture["64bit"].url.match(/releases\/download\/v([^/]+)\//)[1]],
  );
}
const checked = coreOnly ? all.slice(0, 5) : all;
const expected = tag ? tag.replace(/^v/, "") : checked[0][1];

for (const [file, version] of checked) console.log(`${file}=${version}`);
console.log(`expected=${expected}${tag ? ` (tag ${tag})` : ""}`);

const bad = checked.filter(([, version]) => version !== expected);
if (bad.length) {
  for (const [file, version] of bad)
    console.error(`mismatch: ${file} is ${version}, expected ${expected}`);
  process.exit(1);
}
console.log("versions agree");
