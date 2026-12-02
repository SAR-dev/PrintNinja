#!/usr/bin/env node
// Preflight guard for the heavy local checks. It fails fast when the machine
// is already saturated or nearly out of disk, so a build cannot push CPU or
// the filesystem over the edge. Node built-ins only; no platform-specific
// shell commands.
//
//   pnpm check:resources                       run the guard on its own
//   pnpm check                                 runs it as the first step
//   pnpm check:resources --max-cpu=80          override a threshold
//
// Thresholds can also be set with env vars:
//   CHECK_MAX_CPU_PERCENT=90       fail above this CPU usage
//   CHECK_MAX_LOAD_PER_CORE=2      fail above this load(1m) per core
//   CHECK_MIN_FREE_DISK_GB=10      fail below this free disk on the repo volume
//   CHECK_DISK_PATH=.              filesystem to inspect (relative to the repo)
//   CHECK_SAMPLE_MS=750            CPU sampling window

import { statfsSync } from "node:fs";
import { cpus, loadavg } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const args = new Set(process.argv.slice(2));

if (args.has("--help") || args.has("-h")) {
  console.log(
    [
      "Usage: pnpm check:resources [--max-cpu=N] [--max-load-per-core=N] [--min-disk-gb=N] [--disk-path=PATH] [--sample-ms=N]",
      "",
      "Every threshold may also be set with its CHECK_* environment variable.",
      "Defaults: CPU 90%, load 2.0 per core, 10 GB free disk on the repo volume.",
    ].join("\n"),
  );
  process.exit(0);
}

/** Flags win over env vars, which win over the defaults. */
const flags = new Map();
for (const arg of process.argv.slice(2)) {
  const match = /^--([\w-]+)=(.*)$/.exec(arg);
  if (match) flags.set(match[1], match[2]);
}
function numberFlag(key, envName, fallback) {
  const raw = flags.get(key) ?? process.env[envName];
  if (raw === undefined || raw === "") return fallback;
  const value = Number(raw);
  if (!Number.isFinite(value) || value < 0) {
    console.error(`FAIL resources: --${key} / ${envName} must be a non-negative number, got "${raw}"`);
    process.exit(2);
  }
  return value;
}

const maxCpu = numberFlag("max-cpu", "CHECK_MAX_CPU_PERCENT", 90);
const maxLoadPerCore = numberFlag("max-load-per-core", "CHECK_MAX_LOAD_PER_CORE", 2);
const minFreeDiskGb = numberFlag("min-disk-gb", "CHECK_MIN_FREE_DISK_GB", 10);
const sampleMs = numberFlag("sample-ms", "CHECK_SAMPLE_MS", 750);
const diskPath = resolve(ROOT, flags.get("disk-path") ?? process.env.CHECK_DISK_PATH ?? ".");

// Synchronous wait so this stays a plain top-level script (no async main).
function sleep(ms) {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

function cpuSnapshot() {
  let idle = 0;
  let total = 0;
  for (const cpu of cpus()) {
    const t = cpu.times;
    idle += t.idle;
    total += t.user + t.nice + t.sys + t.idle + t.irq;
  }
  return { idle, total };
}

const cores = cpus().length;
const before = cpuSnapshot();
sleep(sampleMs);
const after = cpuSnapshot();

const totalDelta = after.total - before.total;
const idleDelta = after.idle - before.idle;
// os.cpus() counters are cumulative since boot; the delta is the usage over
// the sampling window. Guard against a zero/negative delta on odd platforms.
const cpuPercent =
  totalDelta > 0 ? Math.min(100, Math.max(0, (1 - idleDelta / totalDelta) * 100)) : 0;

// Windows reports a constant loadavg of [0, 0, 0]; the CPU sample above is
// the useful signal there. On Unix this also catches queued work that the
// instantaneous sample would miss.
const load1 = loadavg()[0];
const loadPerCore = cores > 0 ? load1 / cores : 0;

let stats;
try {
  stats = statfsSync(diskPath);
} catch (error) {
  console.error(`FAIL resources: cannot inspect disk ${diskPath}: ${error.message}`);
  process.exit(2);
}
const freeGb = (stats.bavail * stats.bsize) / 1024 ** 3;
const totalGb = (stats.blocks * stats.bsize) / 1024 ** 3;

console.log("=== resources");
console.log(
  `  cpu:  ${cpuPercent.toFixed(0)}% (load ${load1.toFixed(2)} on ${cores} cores = ${loadPerCore.toFixed(2)} per core)`,
);
console.log(`  disk: ${freeGb.toFixed(1)} GB free of ${totalGb.toFixed(1)} GB on ${diskPath}`);

const problems = [];
if (cpuPercent > maxCpu) problems.push(`CPU ${cpuPercent.toFixed(0)}% > ${maxCpu}%`);
if (loadPerCore > maxLoadPerCore)
  problems.push(`load ${loadPerCore.toFixed(2)} per core > ${maxLoadPerCore}`);
if (freeGb < minFreeDiskGb)
  problems.push(`free disk ${freeGb.toFixed(1)} GB < ${minFreeDiskGb} GB`);

if (problems.length > 0) {
  console.error(`FAIL resources: ${problems.join("; ")}.`);
  console.error(
    "Wait for the load to drop or free some disk space (e.g. cargo clean), " +
      "or raise the limit with CHECK_MAX_CPU_PERCENT / CHECK_MAX_LOAD_PER_CORE / CHECK_MIN_FREE_DISK_GB.",
  );
  process.exit(1);
}

console.log("ok    resources: within limits");
