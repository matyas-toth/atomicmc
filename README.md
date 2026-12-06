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

## Data-Driven Vanilla 1.21.8 Survival Parity & Automated Differential Testing

AtomicMC compiles official Minecraft 1.21.8 (Protocol 772) registries, recipes, tags, combat tables, and loot tables offline (`tools/gen_vanilla_data.py`) into dense numeric `.rodata` slices inside `crates/atomic-data` (**0 bytes RAM per tenant**, zero runtime JSON or string lookups), preserving dormant zero-idle economics (`58.62 B` private RAM / `86.89 B` disk per dormant world, `0` active tenants on idle):

- **Compiled Official MC 1.21.8 Registries (`atomic-data`)**: **1,105 blocks / 27,946 states** (O(1) binary LUTs + 1,220 compiled block loot entries with Silk Touch/Fortune/tool-tier), **1,416 items** (durability, food + 13 consume effects, armor, tools, 269 fuels), **151 entity types** (attributes, hitboxes, flags, compositional AI goals, 112 entity loot entries), **1,345 compiled numeric recipes** (673 shaped, 295 shapeless via stack-allocated bipartite matcher, 114 cooking, 254 stonecutting, 9 smithing), **412 `[u64; WORDS]` tag bitsets** (2-instruction O(1) membership tests), **42 enchantments**, **39 status effects**, **46 potions**, **63 brewing recipes**, and **49 damage types**.
- **Compositional AI Engine (All 151 Entities)**: Replaces hardcoded `MobKind` match bloat with composable trait bitflags (`BURNS_IN_DAYLIGHT`, `WATER_SENSITIVE`, `FIRE_IMMUNE`, `FLYING`, `AQUATIC`, `UNDEAD`, `ARTHROPOD`) + reusable AI goals (`PANIC_FLEE`, `TEMPT_FOOD` via `breed_tag`, `MELEE_ATTACK`, `RANGED_BOW/CROSSBOW/TRIDENT/FIREBALL/WIND`, `NEUTRAL_ANGER`, `SWELL_EXPLODE`, `ENDERMAN_TELEPORT`, `SLIME_HOP_SPLIT`, `IRON_GOLEM_DEFEND`, `SONIC_BOOM`, `BOSS_WITHER/DRAGON`), innate mob armor, animal feeding/breeding, and compiled Looting/Fire-Aspect entity loot drops.
- **Protocol & Online-Mode Crypto**: Shared 1024-bit RSA keypair, Mojang signed SHA-1 `hasJoined` verification (`--online-mode`, `--session-server`), transparent AES-128-CFB8 stream cipher, and 16-byte zero-alloc `ItemStack` wire serialization for `minecraft:damage (3)` & `minecraft:enchantments (10)`.
- **World Generation, Redstone & Physics**: Multi-biome Overworld with 3D caves & stratified ores; lazily allocated **The Nether** & **The End** (`0 B` until entered); vanilla shortest-path-to-drop water flow & Overworld/Nether lava mixing; connected wire-graph BFS redstone (`0..=15`, torches, levers, buttons, repeaters, comparators, observers, lamps, doors, pistons, sticky pistons with retraction, TNT), mining-time crack stages (`BLOCK_DESTRUCTION`), hoe tilling, wheat/sapling/bone meal growth, Nether & End portals.
- **Workstations, Enchanting, Effects & Brewing**: 46-slot player inventories + 27-slot Ender Chest, all **968 crafting recipes** (2×2 & 3×3 Crafting Table with Mode 0–6 clicks), **Furnace / Blast Furnace (100t) / Smoker (100t)**, **Brewing Stand** (63 recipes), **Stonecutter** (254), **Smithing Table** (Netherite upgrades), **Anvil** (repair/combine), ticking **Hoppers**, Shield blocking, Totem of Undying, 39 synced status effects (`UPDATE_MOB_EFFECT` / `REMOVE_MOB_EFFECT`), 42 enchantments (Sharpness, Smite, Bane, Knockback, Fire Aspect, Looting, Protection, Thorns, Efficiency, Unbreaking, Silk Touch, Fortune), and `/enchant`, `/effect`, `/fill`, `/summon` (all 151 entities).

### Automated Wire-Level Differential Suite (`python benchmarks/diff_vanilla.py`)

Identical Protocol 772 test client executed side-by-side against **AtomicMC** and **official PaperMC 1.21.8**:

| Target | Passed | Verified Subsystems |
|---|---:|---|
| **AtomicMC (Offline Survival)** | **20 / 20** | Handshake/chunks, block break/place/ACK, falling sand, water spread + lava->obsidian + fizz, lever->wire(15)->lamp, 2×2 crafting, 3×3 Crafting Table Mode-5 drag (`iron_pickaxe`), chest + furnace smelting progress, Mode-4 `Q` drop (`ItemEntity 69`), 2-client PvP + 10-tick i-frames + death/respawn, Cow summon + PvE sword combat + loot drop, hoe tilling + bone meal growth, data-driven Blast Furnace crafting, Blast Furnace 100-tick smelting, compositional 151-entity summon (`blaze`/`enderman`/`iron_golem` exact IDs), status effects (`UPDATE_MOB_EFFECT`/`REMOVE_MOB_EFFECT`) + Smite V undead combat with innate mob armor, tool durability (`minecraft:damage`) + mining loot, `/fill` + Observer 2-tick pulse, Overworld->Nether, Nether->The End |
| **AtomicMC (Online-Mode Crypto)** | **PASS** | 1024-bit RSA key exchange + Mojang SHA-1 `hasJoined` (`session_calls=1`) + continuous AES-128-CFB8 encrypted chunks & chat echo (`26.13 ms` playable) |
| **PaperMC 1.21.8 (Vanilla Baseline)** | **20 / 20** | Exact same 20 wire-level test suites passing 1:1 (`boot=59.33s`, `playable=264–642 ms`) |

### Per-Subsystem Resource Cost Ablation (500 Simultaneous Survival Worlds, `results_survival.json`)

| Workload (500 Active Worlds) | Joined | TPS | Avg MSPT | Server RAM (KB/world) | CPU Cores | `fluids_us` | `vitals_us` | `mob_ai_us` | `items_us` | Post-Hib |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| `baseline` (move + mine + caves + vitals + mobs) | 500/500 | **20.00** | 7.63 ms | 46.26 MB (94.7 KB) | 1.82c | 0 µs | 706 µs | 1,126 µs | 0 µs | **0** |
| `+fluids` (water flow + lava/water obsidian) | 500/500 | **20.00** | 7.21 ms | 48.34 MB (99.0 KB) | 1.79c | 1,876 µs | 623 µs | 867 µs | 0 µs | **0** |
| `+redstone` (continuous lever->wire->lamp) | 500/500 | **20.00** | 6.71 ms | 46.43 MB (95.1 KB) | 1.77c | 0 µs | 681 µs | 1,136 µs | 0 µs | **0** |
| `+crafting` (968 data-driven recipes + furnaces) | 500/500 | **20.00** | 9.48 ms | 45.96 MB (94.1 KB) | 1.93c | 0 µs | 742 µs | 1,265 µs | 0 µs | **0** |
| `+combat` (151-entity AI + effects + enchants) | 500/500 | **20.00** | 9.23 ms | 45.25 MB (92.7 KB) | 1.69c | 0 µs | 717 µs | 1,213 µs | 15 µs | **0** |
| **`full` (ALL survival subsystems active)** | 500/500 | **20.00** | **17.39 ms** | **47.51 MB (97.3 KB)** | 1.83c | 1,565 µs | 1,200 µs | 1,328 µs | 70 µs | **0** |
| **`full_online` (ALL + RSA-1024 + AES-128-CFB8)** | 499/500 | **20.00** | **10.24 ms** | **50.45 MB (103.5 KB)** | 1.87c | 2,415 µs | 805 µs | 1,339 µs | 48 µs | **0** |

### Sustained Full-Survival Density Scaling (All Data-Driven Subsystems Active Simultaneously)

| Target Worlds | Active Joined (Failed) | Ramp Time | TPS | Avg / Max MSPT | Server RAM (KB/world) | Client RAM | Total System RAM | CPU Cores | Disk | Post-Hib |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **100** | 100 / 100 (0) | 1.11 s | **20.00** | 2.45 / 93.36 ms | 33.98 MB (348.0 KB) | 10.30 MB | 44.28 MB | 1.06c | 0.28 MB | **0** |
| **500** | 500 / 500 (0) | 5.48 s | **20.00** | 8.96 / 142.11 ms | 49.07 MB (100.5 KB) | 21.04 MB | 70.11 MB | 1.91c | 1.45 MB | **0** |
| **1,000** | **1,000 / 1,000 (0)** | 11.71 s | **20.00** | **8.11 / 28.68 ms** | **65.35 MB (66.9 KB)** | 31.43 MB | **96.78 MB** | 1.88c | 3.04 MB | **0** |
| **2,000** | **2,000 / 2,000 (0)** | 29.17 s | **20.00** | **10.09 / 46.58 ms** | **111.27 MB (57.0 KB)** | 55.61 MB | **166.88 MB** | 1.93c | 7.53 MB | **0** |
| **4,000** | **2,965** ok (485 join timeout) | 200.0 s | **20.00** | **7.98 / 21.41 ms** | **184.45 MB (63.7 KB)** | 152.58 MB | **337.03 MB** | 1.92c | 32.19 MB | **0** |

---

## Workspace Layout

- [`tools/gen_vanilla_data.py`](tools/gen_vanilla_data.py): Offline compiler converting official MC 1.21.8 JSON registries, recipes, tags, and PaperMC JAR loot tables into `.rodata` Rust tables and binary state LUTs.
- [`crates/atomic-data`](crates/atomic-data): Zero-per-tenant-RAM compiled MC 1.21.8 registries (1,105 blocks / 27,946 states, 1,416 items, 151 entities, 1,345 numeric recipes, 412 `[u64; WORDS]` tag bitsets, 42 enchantments, 39 status effects, 46 potions, 63 brewing recipes, 49 damage types, 1,332 compiled loot entries).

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
