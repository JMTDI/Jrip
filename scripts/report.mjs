#!/usr/bin/env node
// Prints a Markdown table from bench.mjs results: node scripts/report.mjs bench-*.json

import { readFileSync } from "node:fs";

const names = {
  "linux-x64": "Linux x86_64",
  "linux-arm64": "Linux ARM64",
  "darwin-arm64": "macOS Apple Silicon",
  "darwin-x64": "macOS Intel",
  "win32-x64": "Windows x64",
};
const order = Object.keys(names);
const results = process.argv
  .slice(2)
  .map((file) => JSON.parse(readFileSync(file, "utf8")))
  .sort((a, b) => order.indexOf(a.platform) - order.indexOf(b.platform));

const seconds = (ms) => `${(ms / 1000).toFixed(1)} s`;
const download = ({ name, mib }) => `${mib} MiB ${name.replace(/^jrip-[a-z]+-[a-z0-9_]+[.-]/, "")}`;

console.log("| System | Download | Installed | Memory | Startup (first launch) |");
console.log("|---|---|---|---|---|");
for (const r of results) {
  console.log(
    `| ${names[r.platform] ?? r.platform} | ${r.downloads.map(download).join(", ")} | ${r.installedMiB} MiB ` +
      `| ${r.memoryMiB} MiB | ${seconds(r.startupMs)} (${seconds(r.firstStartupMs)}) |`,
  );
}
