# AtomicMC — Breaking the Economics of Minecraft Server Hosting

**AtomicMC** is an open-source (MIT / Apache-2.0), clean-room **multi-tenant serverless Minecraft Java Edition 1.21.8 (Protocol 772) hypervisor & engine** written in pure stable Rust.

Instead of running one heavy OS process, one TCP port, 50+ threads, an always-on 20 TPS tick loop, and gigabytes of duplicated RAM per Minecraft server, AtomicMC multiplexes **up to 1,000,000 independent persistent worlds** and **15,000+ simultaneously active worlds at 20.00 TPS** inside a **single ~245 MB native process** on a commodity 6-core desktop PC.

---

## Headline Benchmarks (Intel i5-9400F 6-Core, 32 GB RAM, Windows 11)

All measurements are real, reproducible, and verified using the exact same Minecraft 1.21.8 (Protocol 772) wire protocol (`compression_threshold = 256`, real movement, block mutations, chat, ambient entities, and persistence).

| Metric | PaperMC 1.21.8 (Conventional) | AtomicMC (Round 3) | Improvement |
|---|---|---|---|
| **Cold-Start to Playable** | **16,531 ms** (15.88s boot + 651ms join) | **2.85 – 6.36 ms** (wake-on-join p50) | **2,600× – 5,800× faster** |
| **RAM / Active Server** | **1,089.95 MB** (1,116,109 KB) | **16.01 – 18.29 KB** (at 10k–15k active) | **~60,000× – 68,000× less RAM** |
| **RAM / Dormant Persistent Server** | **814 – 1,095 MB** (always-on) | **43.3 bytes** (41.3 MB for 1,000,000 worlds) | **~25,000,000× less RAM** |
| **Disk / Fresh Persistent World** | **3.63 MB** world (**245 MB** instance) | **87.9 bytes** (83.8 MB for 1,000,000 worlds) | **~43,000× less world disk** |
| **Idle CPU (0 players)** | **4.68% – 7.2% core / server** | **0.000%** across 1,000,000 worlds | **Zero idle tax** |
| **OS Threads** | **56 threads / server** | **7 – 10 threads TOTAL** (at 15,000 servers!) | **O(CPU cores), not O(servers)** |
| **Max Active Servers (this 6-core PC)** | **~22 empty servers** (24 GB RAM cap) | **10,000 (0% err) – 15,786 peak @ 20.00 TPS** | **~680× – 715× denser active** |
| **Max Persistent Worlds (this PC)** | **~22 servers** | **1,000,000+ worlds** (41.3 MB RAM, 83.8 MB disk) | **45,000×+ server capacity** |
| **Est. Infra Cost ($40/mo bare-metal)** | **$1.82 / server / mo** | **$0.0026 / active** · **$0.00004 / persistent** | **Effectively free infrastructure** |

### Full Density Scaling Results (Unique Seeds, Zlib Compression = 256, 20.00 TPS)

| Simultaneous Active Worlds | Live Players | Join Errors | Server RAM (WS) | KB / Active World | Avg MSPT | TPS | Host Free RAM |
|---:|---:|---:|---:|---:|---:|---:|---:|
| **1,000** | 1,000 | 0 (0.00%) | 46.34 MB | 47.45 KB | 0.99 ms | **20.00** | 19.20 GB |
| **2,000** | 2,000 | 0 (0.00%) | 70.56 MB | 36.13 KB | 1.85 ms | **20.00** | 19.18 GB |
| **4,000** | 4,000 | 0 (0.00%) | 110.53 MB | 28.30 KB | 3.26 ms | **20.00** | 19.17 GB |
| **6,000** | 6,000 | 0 (0.00%) | 147.32 MB | 25.14 KB | 4.92 ms | **20.00** | 19.08 GB |
| **8,000** | 8,000 | 0 (0.00%) | 162.20 MB | 20.76 KB | 7.12 ms | **20.00** | 19.03 GB |
| **10,000** | 10,000 | 0 (0.00%) | 178.62 MB | 18.29 KB | 10.03 ms | **20.00** | 18.95 GB |
| **15,000** | 14,943 | 57 (0.38%) | 233.69 MB | 16.01 KB | 11.06 ms | **20.00** | 18.71 GB |
| **20,000** *(OS port cap)* | 15,786 | OS 16,384 cap | 245.71 MB | 15.94 KB | 17.84 ms | **20.00** | 18.19 GB |

- **Shared-Template CoW (4,000 simultaneous active worlds)**: **4,000/4,000** joined in **2.64 s** (**1,517.7 joins/sec**), **116.36 MB RAM**, **20.00 TPS**, **99.97% wire-cache hit rate** (`323,903 hits / 97 misses`).
- **Multiplayer SMP (100 worlds × 10 players = 1,000 live players)**: **1,000/1,000** joined in **0.67 s** (**1,492.6 joins/sec**), **40.82 MB RAM**, **20.00 TPS**, **510,335 play packets**, **87.5% intra-world chunk wire-cache hit rate**.
- **Serverless Wake/Hibernate Churn (10,000 dormant worlds)**: **598.3 cold wakes/sec** with **0 errors**, **24.8 µs** hypervisor wake latency, **20.00 TPS**, automatic hibernation back to `0` active tenants.

---

## Workspace Layout

- [`crates/atomic-protocol`](crates/atomic-protocol): Zero-copy Minecraft 1.21.8 (Protocol 772) codec, framing, Zlib compression, network NBT, and globally shared pre-encoded `RegistryData` assets.
- [`crates/atomic-world`](crates/atomic-world): Deterministic Overworld generator, zero-allocation direct wire chunk encoder, two-tier Sparse → CoW Materialized `ChunkOverlay`, global `xxh3` `SectionInterner`, bounded `SharedChunkWireCache`, and falling-block scheduled ticks.
- [`crates/atomic-storage`](crates/atomic-storage): Sharded 16-file CRC32-checksummed CoW delta WAL with split dormant index (~43 B RAM / ~88 B disk per world) and buffered crash recovery.
- [`crates/atomic-core`](crates/atomic-core): Multi-tenant serverless hypervisor, Handshake `server_address` SNI router, single-task connection handler, progressive 2-phase chunk streaming, isolated `tick_pool`/`chunk_pool`, strict tenant isolation, and gameplay simulation.
- [`crates/atomic-server`](crates/atomic-server): Standalone multi-tenant server binary + Pterodactyl-grade REST v1 Control Plane API (`--api-key`, CORS, power/console/logs, sandboxed file manager & binary uploads, `server.properties` live sync, whitelist/ops/bans, CoW backups, recurring schedules, SNI domain aliases, audit trail).
- [`crates/atomic-bench`](crates/atomic-bench): High-concurrency MC 1.21.8 protocol bot swarm, correctness verifier, and density/churn harness (verified against both PaperMC 1.21.8 and AtomicMC).
- [`dashboard`](dashboard): Next.js + TypeScript + Tailwind + shadcn/ui Pterodactyl-grade Control Plane UI (Fleet manager, full-page Server Workspace with Console, File Manager + Code Editor + Drag-Drop Upload, Players/Access, CoW Backups, Schedules, SNI Domains, Properties, Activity Audit, Settings, Economics calculator, and interactive Hosting API workbench).
- [`ARCHITECTURE.md`](ARCHITECTURE.md): Deep technical report covering our Pumpkin/FerrumC/SteelMC/Sunrise audits, AtomicMC's 8 breakthroughs, and our 3-round profiling/optimization journey.

---

## Quickstart & Reproducing Benchmarks

Requires stable Rust (`1.85+`, tested on `1.93.1`), Node.js `20+`, and Python `3.10+` (plus Java 21 if running the PaperMC baseline).

```bash
# 1. Run all unit tests and build release binaries
cargo test --workspace
cargo build --release

# 2. Start AtomicMC serving unlimited virtual Minecraft 1.21.8 servers on port 25565
#    (REST v1 Control Plane on :25580; pass --api-key <secret> for hosting deployments)
./target/release/atomic-server --bind 127.0.0.1:25565 --metrics-bind 127.0.0.1:25580 --provision-tenants 1000

# 3. Launch the Next.js + shadcn/ui Control Plane Dashboard on http://localhost:3000
cd dashboard && npm install && npm run dev

# 4. Verify tenant isolation, gravity ticks, zero-wake status ping, hibernation & persistence
./target/release/atomic-bench verify --addr 127.0.0.1:25565 --metrics-addr 127.0.0.1:25580

# 5. Run full reproducible benchmark suite
python benchmarks/bench_suite.py
```

Connect with any Minecraft Java Edition `1.21.8` client (offline mode) using any virtual hostname (e.g. `myworld.local:25565`, `friends.local:25565`) to automatically provision and wake an isolated persistent world on join!

---

## License & Attribution

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE). See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for protocol data attribution.
