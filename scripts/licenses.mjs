// Writes THIRD_PARTY_LICENSES.md from the Cargo and npm dependency graphs.
// Usage: node scripts/licenses.mjs [--check]
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");
const out = join(root, "THIRD_PARTY_LICENSES.md");

// Components built by scripts/build-deps.sh and shipped next to the app.
const native = [
  ["FFmpeg", "9.1", "LGPL-2.1-or-later", "https://ffmpeg.org", "Minimal build, run as a separate program (jrip-ffmpeg)"],
  ["LAME", "3.101", "LGPL-2.0-or-later", "https://lame.sourceforge.io", "MP3 encoder inside jrip-ffmpeg"],
  ["libopus", "1.6.1", "BSD-3-Clause", "https://opus-codec.org", "Opus codec inside jrip-ffmpeg"],
  ["libvorbis", "1.3.7", "BSD-3-Clause", "https://xiph.org/vorbis/", "Vorbis codec inside jrip-ffmpeg"],
  ["libogg", "1.3.6", "BSD-3-Clause", "https://xiph.org/ogg/", "Ogg container inside jrip-ffmpeg"],
  ["libcdio", "2.4.0", "GPL-3.0-or-later", "https://www.gnu.org/software/libcdio/", "CD drive access (jripcdio library)"],
  ["libcdio-paranoia", "10.2+2.0.2", "GPL-3.0-or-later", "https://github.com/libcdio/libcdio-paranoia", "Error-correcting reads (jripcdio library)"],
  ["libiconv", "1.19.1", "LGPL-2.1-or-later", "https://www.gnu.org/software/libiconv/", "CD-TEXT decoding (Windows jripcdio library only)"],
  ["MinGW-w64 runtime", "from MSYS2", "ZPL-2.1, public domain and BSD-style", "https://www.mingw-w64.org", "C runtime code in the Windows jripcdio and jrip-ffmpeg"],
];

function cargoCrates() {
  const meta = JSON.parse(
    execFileSync("cargo", ["metadata", "--format-version", "1", "--locked"], {
      cwd: root,
      maxBuffer: 64 * 1024 * 1024,
    }),
  );
  const packages = new Map(meta.packages.map((p) => [p.id, p]));
  const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
  const queue = meta.workspace_members.slice();
  const seen = new Set(queue);
  while (queue.length) {
    for (const dep of nodes.get(queue.pop()).deps) {
      const shipped = dep.dep_kinds.some((k) => k.kind !== "dev");
      if (shipped && !seen.has(dep.pkg)) {
        seen.add(dep.pkg);
        queue.push(dep.pkg);
      }
    }
  }
  return [...seen]
    .filter((id) => !meta.workspace_members.includes(id))
    .map((id) => packages.get(id))
    .map((p) => [p.name, p.version, p.license ?? `see ${p.license_file}`, p.repository ?? ""]);
}

function npmPackages() {
  const lock = JSON.parse(readFileSync(join(root, "package-lock.json")));
  return Object.entries(lock.packages)
    .filter(([path, info]) => path.startsWith("node_modules/") && !info.dev && !info.devOptional)
    .map(([path, info]) => {
      const pkg = JSON.parse(readFileSync(join(root, path, "package.json")));
      const repo = typeof pkg.repository === "string" ? pkg.repository : (pkg.repository?.url ?? "");
      return [pkg.name, info.version, pkg.license ?? "UNKNOWN", repo.replace(/^git\+|\.git$/g, "")];
    });
}

const table = (rows) =>
  rows
    .sort((a, b) => a[0].localeCompare(b[0]) || a[1].localeCompare(b[1]))
    .map(([name, version, license, url]) => `| ${name} | ${version} | ${license} | ${url} |`)
    .join("\n");

const crates = cargoCrates();
const packages = npmPackages();
const header = "| Component | Version | License | Source |\n| --- | --- | --- | --- |";

const text = `# Third-party licenses

Jrip itself is licensed under GPL-3.0-or-later (see LICENSE), which is required
because it ships libcdio and libcdio-paranoia. Every dependency below is
compatible with that.

## Bundled audio components

| Component | Version | License | Source | Use |
| --- | --- | --- | --- | --- |
${native.map((row) => `| ${row.join(" | ")} |`).join("\n")}

Each release attaches the exact source archives of these components, except the
MinGW-w64 runtime, whose licenses don't require it.

## System components (not shipped)

The user interface uses the operating system's web view: WebView2 on Windows
(Microsoft, installed by the system), WKWebView on macOS and WebKitGTK on Linux.

## Online services

- MusicBrainz data is CC0; Cover Art Archive images belong to their owners.
- Discogs (optional, with your own token): "This application uses Discogs' API
  but is not affiliated with, sponsored or endorsed by Discogs. 'Discogs' is a
  trademark of Zink Media, LLC."
- CUETools DB is queried read-only for verification.
- AccurateRip is not used: it needs the author's permission.

## Rust crates (${crates.length})

${header}
${table(crates)}

## npm packages in the app (${packages.length})

${header}
${table(packages)}
`;

if (process.argv.includes("--check")) {
  if (readFileSync(out, "utf8") !== text) {
    console.error("THIRD_PARTY_LICENSES.md is out of date; run node scripts/licenses.mjs");
    process.exit(1);
  }
} else {
  writeFileSync(out, text);
}
const copyleft = [...crates, ...packages].filter(([, , license]) =>
  /(^|[^L])GPL|SSPL|BUSL|UNKNOWN/.test(license) && !/ OR /.test(license),
);
if (copyleft.length) {
  console.log("Review these licenses:", copyleft);
}
