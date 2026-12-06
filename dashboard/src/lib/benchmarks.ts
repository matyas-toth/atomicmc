// Verified measurements from benchmarks/results_paper_baseline.json,
// results_round3.json, results_ceiling.json, and results_smp.json
// Host: Intel Core i5-9400F (6C/6T @ 2.90GHz), 32 GB RAM, Windows 11

export const DENSITY_SCALING_DATA = [
  { worlds: 1000, label: "1k", ramMb: 46.34, mspt: 0.99, tps: 20.0, kbPerWorld: 47.45 },
  { worlds: 2000, label: "2k", ramMb: 70.56, mspt: 1.85, tps: 20.0, kbPerWorld: 36.13 },
  { worlds: 4000, label: "4k", ramMb: 110.53, mspt: 3.26, tps: 20.0, kbPerWorld: 28.30 },
  { worlds: 6000, label: "6k", ramMb: 147.32, mspt: 4.92, tps: 20.0, kbPerWorld: 25.14 },
  { worlds: 8000, label: "8k", ramMb: 162.20, mspt: 7.12, tps: 20.0, kbPerWorld: 20.76 },
  { worlds: 10000, label: "10k", ramMb: 178.62, mspt: 10.03, tps: 20.0, kbPerWorld: 18.29 },
  { worlds: 14943, label: "14.9k", ramMb: 233.69, mspt: 11.06, tps: 20.0, kbPerWorld: 16.01 },
  { worlds: 15786, label: "15.8k", ramMb: 245.71, mspt: 17.84, tps: 20.0, kbPerWorld: 15.94 },
];

export const DORMANT_SCALING_DATA = [
  { worlds: 100_000, label: "100k", ramMb: 9.41, diskMb: 8.29, wakeP50Ms: 5.68, bytesRam: 98.7 },
  { worlds: 500_000, label: "500k", ramMb: 24.25, diskMb: 41.86, wakeP50Ms: 6.26, bytesRam: 50.9 },
  { worlds: 1_000_000, label: "1M", ramMb: 41.30, diskMb: 83.82, wakeP50Ms: 6.36, bytesRam: 43.3 },
];

export const ENGINE_COMPARISON = [
  { metric: "Cold-Start Playable", paper: "16,531 ms", atomic: "2.85–6.36 ms", factor: "2,600×–5,800×" },
  { metric: "RAM / Active World", paper: "1,090 MB", atomic: "16.0 KB", factor: "68,000×" },
  { metric: "RAM / Dormant World", paper: "814 MB", atomic: "43.3 B", factor: "19,700,000×" },
  { metric: "Disk / Fresh World", paper: "3.63 MB", atomic: "87.9 B", factor: "43,000×" },
  { metric: "Idle CPU (0 Players)", paper: "4.68% / srv", atomic: "0.000%", factor: "∞" },
  { metric: "OS Threads", paper: "56 / srv", atomic: "7–10 total", factor: "O(cores)" },
];

// Measured per-core / per-GB capacities from benchmarks (with safety headroom)
export const PAPER_RAM_GB_PER_SERVER = 1.09;
export const ATOMIC_ACTIVE_WORLDS_PER_CORE = 2500; // 15,000 active @ 20 TPS on 6 cores
export const ATOMIC_ACTIVE_KB_PER_WORLD = 20;
export const ATOMIC_DORMANT_BYTES_PER_WORLD = 44;
