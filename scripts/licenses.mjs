// Writes THIRD_PARTY_LICENSES.md (what ships) and THIRD_PARTY_NOTICES.txt (the copyright notices
// and license texts that must ship with it) from the Cargo and npm dependency graphs.
// Usage: node scripts/licenses.mjs [--check]
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

// Targets of the release builds; crates needed only elsewhere are not shipped.
const TARGETS = [
  "x86_64-unknown-linux-gnu",
  "aarch64-unknown-linux-gnu",
  "x86_64-apple-darwin",
  "aarch64-apple-darwin",
  "x86_64-pc-windows-msvc",
];

// Components built by scripts/build-deps.sh and shipped next to the app:
// name, version, license, source, use, copyright (if the license text has none), license text.
const native = [
  ["FFmpeg", "9.1", "LGPL-2.1-or-later", "https://ffmpeg.org", "Minimal build, run as a separate program (jrip-ffmpeg)",
    "Copyright (c) 2000-2026 the FFmpeg developers", "licenses/LGPL-2.1.txt"],
  ["LAME", "3.101", "LGPL-2.0-or-later", "https://lame.sourceforge.io", "MP3 encoder inside jrip-ffmpeg",
    "Copyright (c) 1999-2019 Mark Taylor, Takehiro Tominaga, Robert Hegemann, Gabriel Bouvigne, Alexander Leidinger and other LAME developers",
    "licenses/LGPL-2.0.txt"],
  ["libopus", "1.6.1", "BSD-3-Clause", "https://opus-codec.org", "Opus codec inside jrip-ffmpeg",
    null, "licenses/opus.txt"],
  ["libvorbis", "1.3.7", "BSD-3-Clause", "https://xiph.org/vorbis/", "Vorbis codec inside jrip-ffmpeg",
    null, "licenses/libvorbis.txt"],
  ["libogg", "1.3.6", "BSD-3-Clause", "https://xiph.org/ogg/", "Ogg container inside jrip-ffmpeg",
    null, "licenses/libogg.txt"],
  ["libcdio", "2.4.0", "GPL-3.0-or-later", "https://www.gnu.org/software/libcdio/", "CD drive access (jripcdio library)",
    "Copyright (C) Rocky Bernstein, Herbert Valerio Riedel, Thomas Schmitt and other libcdio authors", "LICENSE"],
  ["libcdio-paranoia", "10.2+2.0.2", "GPL-3.0-or-later", "https://github.com/libcdio/libcdio-paranoia",
    "Error-correcting reads (jripcdio library)", "Copyright (C) Monty (xiphmont@mit.edu), Rocky Bernstein and other authors",
    "LICENSE"],
  ["libiconv", "1.19.1", "LGPL-2.1-or-later", "https://www.gnu.org/software/libiconv/",
    "CD-TEXT decoding (Windows jripcdio library only)", "Copyright (C) 1999-2026 Free Software Foundation, Inc.",
    "licenses/LGPL-2.1.txt"],
  ["MinGW-w64 runtime", "from MSYS2", "ZPL-2.1, public domain and BSD-style", "https://www.mingw-w64.org",
    "C runtime code in the Windows jripcdio and jrip-ffmpeg", null, "licenses/mingw-w64-runtime.txt"],
  ["winpthreads", "from MSYS2", "MIT and BSD-style", "https://www.mingw-w64.org", "Threads in the Windows jrip-ffmpeg",
    null, "licenses/winpthreads.txt"],
];

// For packages that publish no license file of their own.
const STANDARD_TEXTS = [
  ["MIT", "licenses/MIT.txt"],
  ["Apache-2.0", "licenses/Apache-2.0.txt"],
  ["MPL-2.0", "licenses/MPL-2.0.txt"],
];
// Published from the same repository as a crate that does carry the license file.
const SHARED_LICENSE = { "alloc-stdlib": "alloc-no-stdlib" };

const byNameVersion = (a, b) => a.name.localeCompare(b.name) || a.version.localeCompare(b.version);

function licenseFiles(dir, extra) {
  const files = new Set();
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (!/^(licen[sc]e|copying|copyright|notice|unlicense)/i.test(entry.name) || entry.name.endsWith(".spdx")) continue;
    const path = join(dir, entry.name);
    if (entry.isDirectory()) readdirSync(path).forEach((name) => files.add(join(path, name)));
    else files.add(path);
  }
  if (extra && existsSync(join(dir, extra))) files.add(join(dir, extra));
  return [...files].sort();
}

function cargo(args) {
  return execFileSync("cargo", args, { cwd: root, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
}

function cargoCrates() {
  const meta = JSON.parse(cargo(["metadata", "--format-version", "1", "--locked"]));
  // `cargo tree` resolves features per target; the metadata graph also lists optional crates nothing enables.
  const shipped = new Set(
    TARGETS.flatMap((target) =>
      cargo(["tree", "--workspace", "--locked", "--target", target, "-e", "normal,build", "--prefix", "none"])
        .split("\n")
        .map((line) => line.split(" ", 2).join(" ")),
    ),
  );
  const crates = meta.packages
    .filter((p) => !meta.workspace_members.includes(p.id) && shipped.has(`${p.name} v${p.version}`))
    .sort(byNameVersion);
  return crates.map((p) => {
    let files = licenseFiles(dirname(p.manifest_path), p.license_file);
    const sibling = files.length === 0 && crates.find((c) => c.name === SHARED_LICENSE[p.name]);
    if (sibling) files = licenseFiles(dirname(sibling.manifest_path));
    return {
      name: p.name,
      version: p.version,
      license: p.license ?? `see ${p.license_file}`,
      url: p.repository ?? "",
      copyright: p.authors.join(", "),
      files,
    };
  });
}

function npmPackages() {
  const lock = JSON.parse(readFileSync(join(root, "package-lock.json")));
  return Object.entries(lock.packages)
    .filter(([path, info]) => path.startsWith("node_modules/") && !info.dev && !info.devOptional)
    .map(([path, info]) => {
      const dir = join(root, path);
      const pkg = JSON.parse(readFileSync(join(dir, "package.json")));
      const repo = typeof pkg.repository === "string" ? pkg.repository : (pkg.repository?.url ?? "");
      const spdx = join(dir, "LICENSE.spdx");
      const copyright = existsSync(spdx) && /^PackageCopyrightText: (.*)$/m.exec(readFileSync(spdx, "utf8"))?.[1];
      return {
        name: pkg.name,
        version: info.version,
        license: pkg.license ?? "UNKNOWN",
        url: repo.replace(/^git\+|\.git$/g, ""),
        copyright: copyright || (pkg.author?.name ?? pkg.author ?? ""),
        files: licenseFiles(dir),
      };
    })
    .sort(byNameVersion);
}

// License texts, each listed once with everything it covers.
const groups = new Map();
function addNotice(file, user) {
  const text = readFileSync(file, "utf8")
    .replace(/\r\n?/g, "\n")
    .replace(/[ \t]+$/gm, "")
    .replace(/^\n+|\s+$/g, "");
  const key = text.replace(/\s+/g, " ");
  if (!groups.has(key)) groups.set(key, { text, users: new Set() });
  groups.get(key).users.add(user);
}

const crates = cargoCrates();
const packages = npmPackages();

addNotice(join(root, "LICENSE"), "Jrip: Copyright (C) 2026 JMTDI");
for (const [name, version, , , , copyright, file] of native) {
  addNotice(join(root, file), `${name} ${version}${copyright ? `: ${copyright}` : ""}`);
}
for (const c of [...crates, ...packages]) {
  if (c.files.length) {
    c.files.forEach((file) => addNotice(file, `${c.name} ${c.version}`));
    continue;
  }
  const standard = STANDARD_TEXTS.find(([id]) => c.license.includes(id));
  if (!standard) throw new Error(`no license text for ${c.name} ${c.version} (${c.license})`);
  addNotice(join(root, standard[1]), `${c.name} ${c.version}: Copyright (c) ${c.copyright || `the ${c.name} developers`}`);
}

const table = (rows) => rows.map((c) => `| ${c.name} | ${c.version} | ${c.license} | ${c.url} |`).join("\n");
const header = "| Component | Version | License | Source |\n| --- | --- | --- | --- |";

const text = `# Third-party licenses

Jrip itself is licensed under GPL-3.0-or-later (see LICENSE), which is required
because it ships libcdio and libcdio-paranoia. Every dependency below is
compatible with that. Their copyright notices and license texts are in
THIRD_PARTY_NOTICES.txt, which the app also shows under About.

## Bundled audio components

| Component | Version | License | Source | Use |
| --- | --- | --- | --- | --- |
${native.map((row) => `| ${row.slice(0, 5).join(" | ")} |`).join("\n")}

Each release attaches the exact source archives of these components, except the
MinGW-w64 runtime and winpthreads, whose licenses don't require it.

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

const rule = (char) => char.repeat(78);
const notices = `Third-party notices for Jrip

The copyright notices and license texts of Jrip and the components in it, as
listed in THIRD_PARTY_LICENSES.md. Jrip's source is at
https://github.com/JMTDI/Jrip, and each release attaches the sources of the
bundled audio components. Rust crates are at https://crates.io and npm packages
at https://www.npmjs.com, in the versions named below.

${[...groups.values()]
  .map((g) => `${rule("=")}\n${[...g.users].join("\n")}\n${rule("-")}\n\n${g.text}\n`)
  .join("\n")}`;

const outputs = [
  ["THIRD_PARTY_LICENSES.md", text],
  ["THIRD_PARTY_NOTICES.txt", notices],
];
for (const [name, content] of outputs) {
  const path = join(root, name);
  if (!process.argv.includes("--check")) {
    writeFileSync(path, content);
  } else if (!existsSync(path) || readFileSync(path, "utf8") !== content) {
    console.error(`${name} is out of date; run node scripts/licenses.mjs`);
    process.exit(1);
  }
}
const copyleft = [...crates, ...packages].filter(
  (c) => /(^|[^L])GPL|SSPL|BUSL|UNKNOWN/.test(c.license) && !/ OR /.test(c.license),
);
if (copyleft.length) {
  console.log("Review these licenses:", copyleft.map((c) => `${c.name} ${c.version} ${c.license}`));
}
