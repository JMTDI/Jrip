#!/usr/bin/env node
// Measures startup time, memory and size of a built Jrip. Usage:
//   node scripts/bench.mjs <app executable> [--runs N] [--json out.json]
//       [--installed <file or folder>]... [--download <installer>]...
//   node scripts/bench.mjs <app executable> --check
// Uses the mock drive and unreachable metadata servers, so no disc or network is needed.
// Memory covers the app and its webview processes: PSS on Linux, RSS on macOS,
// private working set on Windows.
// --check instead starts the app with the real drive library and fails unless it
// finds its bundled FFmpeg and libcdio.

import { execFileSync, spawn } from "node:child_process";
import { existsSync, lstatSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, join } from "node:path";

const args = process.argv.slice(2);
const option = (name, fallback) => {
  const i = args.indexOf(name);
  return i < 0 ? fallback : args.splice(i, 2)[1];
};
const values = (name) => {
  const found = [];
  while (args.includes(name)) found.push(option(name));
  return found;
};
const runs = Number(option("--runs", 5));
const jsonPath = option("--json", null);
const installed = values("--installed");
const downloads = values("--download");
const check = args.includes("--check");
if (check) args.splice(args.indexOf("--check"), 1);
const app = args[0];
if (!app || !existsSync(app)) {
  console.error("usage: node scripts/bench.mjs <app executable> [--runs N] [--json out.json] [--check]");
  process.exit(2);
}

function size(path) {
  const info = lstatSync(path);
  if (info.isSymbolicLink()) return 0;
  if (!info.isDirectory()) return info.size;
  return readdirSync(path).reduce((sum, name) => sum + size(join(path, name)), 0);
}
const toMiB = (bytes) => Math.round((bytes / 1024 / 1024) * 10) / 10;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const median = (values) => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.floor(sorted.length / 2)];
};

function processTable() {
  if (process.platform === "linux") {
    return readdirSync("/proc")
      .filter((d) => /^\d+$/.test(d))
      .flatMap((pid) => {
        try {
          const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
          const ppid = Number(stat.slice(stat.lastIndexOf(")") + 2).split(" ")[1]);
          return [{ pid: Number(pid), ppid, name: stat.slice(stat.indexOf("(") + 1, stat.lastIndexOf(")")) }];
        } catch {
          return [];
        }
      });
  }
  if (process.platform === "darwin") {
    return execFileSync("ps", ["-axo", "pid=,ppid=,rss=,comm="], { encoding: "utf8" })
      .split("\n")
      .filter(Boolean)
      .map((line) => {
        const [pid, ppid, rss, ...comm] = line.trim().split(/\s+/);
        return { pid: Number(pid), ppid: Number(ppid), kib: Number(rss), name: comm.join(" ") };
      });
  }
  const script =
    "$p = @{}; Get-CimInstance Win32_PerfRawData_PerfProc_Process | ForEach-Object { $p[[int]$_.IDProcess] = $_.WorkingSetPrivate }; " +
    "Get-CimInstance Win32_Process | ForEach-Object { '{0} {1} {2} {3}' -f $_.ProcessId, $_.ParentProcessId, $p[[int]$_.ProcessId], $_.Name }";
  return execFileSync("powershell", ["-NoProfile", "-Command", script], { encoding: "utf8" })
    .split(/\r?\n/)
    .filter(Boolean)
    .map((line) => {
      const [pid, ppid, bytes, ...name] = line.trim().split(" ");
      return { pid: Number(pid), ppid: Number(ppid), kib: Number(bytes) / 1024, name: name.join(" ") };
    });
}

function memory(root, before) {
  const table = processTable();
  const ids = new Set([root]);
  for (let grew = true; grew; ) {
    grew = false;
    for (const p of table) {
      if (!ids.has(p.pid) && ids.has(p.ppid)) {
        ids.add(p.pid);
        grew = true;
      }
    }
  }
  // macOS starts WebKit helpers through launchd, so they are not descendants.
  if (process.platform === "darwin") {
    for (const p of table) {
      if (p.name.includes("com.apple.WebKit") && !before.has(p.pid)) ids.add(p.pid);
    }
  }
  const used = table.filter((p) => ids.has(p.pid));
  const processes = used.map((p) => {
    let kib = p.kib || 0;
    if (process.platform === "linux") {
      try {
        kib = Number(/^Pss:\s+(\d+)/m.exec(readFileSync(`/proc/${p.pid}/smaps_rollup`, "utf8"))?.[1] ?? 0);
      } catch {
        // Exited between listing and reading.
        kib = 0;
      }
    }
    return { name: p.name, mib: Math.round(kib / 1024) };
  });
  return { mib: processes.reduce((sum, p) => sum + p.mib, 0), processes };
}

function stop(child) {
  try {
    if (process.platform === "win32") {
      execFileSync("taskkill", ["/pid", String(child.pid), "/t", "/f"], { stdio: "ignore" });
    } else {
      process.kill(-child.pid, "SIGKILL");
    }
  } catch {
    // Already gone.
  }
}

async function once() {
  const dir = mkdtempSync(join(tmpdir(), "jrip-bench-"));
  const result = join(dir, "bench.json");
  const before = new Set(process.platform === "darwin" ? processTable().map((p) => p.pid) : []);
  const offline = "http://127.0.0.1:9";
  const env = {
    ...process.env,
    JRIP_DATA_DIR: join(dir, "data"),
    JRIP_BENCH_FILE: result,
    JRIP_REJOICE_BASE: offline,
    JRIP_MB_BASE: offline,
    JRIP_CAA_BASE: offline,
    JRIP_CTDB_BASE: offline,
    JRIP_DISCOGS_BASE: offline,
    ...(check ? { JRIP_CHECK_TOOLS: "1" } : { JRIP_MOCK_DRIVE: "default" }),
  };
  const started = performance.now();
  const child = spawn(app, [], { detached: process.platform !== "win32", stdio: "ignore", env });
  let exited = null;
  child.on("exit", (code) => (exited = code));
  child.on("error", (e) => (exited = e.message));
  try {
    let report;
    for (;;) {
      if (existsSync(result)) {
        const text = readFileSync(result, "utf8");
        if (text.endsWith("\n")) {
          report = JSON.parse(text);
          break;
        }
      }
      if (exited !== null) throw new Error(`the app exited early (${exited})`);
      if (performance.now() - started > 60_000) throw new Error("the app did not draw within 60 s");
      await sleep(5);
    }
    if (check) return report;
    const wall = performance.now() - started;
    await sleep(4000);
    return { startupMs: Math.round(wall), inAppMs: report.startupMs, ...memory(child.pid, before) };
  } finally {
    stop(child);
    await sleep(500);
    rmSync(dir, { recursive: true, force: true, maxRetries: 10, retryDelay: 200 });
  }
}

if (check) {
  const report = await once();
  console.log(JSON.stringify(report, null, 2));
  const problems = [];
  if (!report.ffmpegPath?.includes("jrip-ffmpeg")) {
    problems.push(`bundled FFmpeg not used: ${report.ffmpegError ?? report.ffmpegPath}`);
  }
  if (report.driveError) problems.push(`CD library: ${report.driveError}`);
  if (problems.length > 0) {
    console.error(problems.join("\n"));
    process.exit(1);
  }
} else {
  const samples = [];
  for (let i = 0; i < runs; i++) {
    samples.push(await once());
  }
  const summary = {
    platform: `${process.platform}-${process.arch}`,
    runs,
    firstStartupMs: samples[0].startupMs,
    startupMs: median(samples.map((s) => s.startupMs)),
    inAppStartupMs: median(samples.map((s) => s.inAppMs)),
    memoryMiB: median(samples.map((s) => s.mib)),
    installedMiB: installed.length > 0 ? toMiB(installed.reduce((sum, p) => sum + size(p), 0)) : null,
    downloads: downloads.map((file) => ({ name: basename(file), mib: toMiB(size(file)) })),
    processes: samples[samples.length - 1].processes,
  };
  console.log(JSON.stringify(summary, null, 2));
  if (jsonPath) writeFileSync(jsonPath, `${JSON.stringify(summary, null, 2)}\n`);
}
