# AtomicMC Architecture & Research Findings

## 1. Why Conventional & Single-Tenant Rust Minecraft Hosting Is Structurally Wasteful

Before designing AtomicMC, we performed a source-level architectural audit of **PaperMC 1.21.8** (Java) and four leading Rust Minecraft server rewrites — **Pumpkin**, **FerrumC**, **SteelMC**, and **Sunrise** — to identify every assumption that limits server density.

### Upstream Audit Summary (December 6, 2026)

The table is a snapshot from before AtomicMC was built. The other projects have moved on since. For example, Pumpkin now targets Minecraft 26.4.1, and FerrumC says that it is no longer actively maintained.

| Server | Language / License | MC / Protocol | OS Threads / Server | Idle 0-Player Behavior | Storage & Persistence | 1,000+ Server Multi-Tenancy Blockers |
|---|---|---|---|---|---|---|
| **PaperMC 1.21.8** | Java 21 (GPL) | 1.21.8 (772) | ~56 threads | Always ticks 20 TPS; ~1,090 MB RAM | Anvil `.mca`, 3.63 MB world + 245 MB instance dir | 1 JVM/server; max ~22 empty servers on 32 GB host |
| **Pumpkin** (`Pumpkin-MC/Pumpkin`) | Rust (GPL-3.0, MSRV 1.97) | 26.3 (777) + Bedrock | ~52 threads (`simulation_pool`, `compute_pool`, per-dim `generation_pool`, `Server-Ticker`) | Always ticks 20 TPS; unloads chunks when empty | `.pump` / Anvil / Linear; saves freshly generated unmodified chunks (`dirty=true`); no section dedup | ~52k OS threads for 1k servers; 1:1 `TcpListener`; global statics (`SHOULD_STOP`, `RECENT_TOGGLES`, `CURRENT_ID`); `std::process::exit(1)` |
| **FerrumC** (`ferrumc-rs/ferrumc`) | Rust Nightly (MIT) | 1.21.8 (772) | ~18 threads + 1 Tokio RT | Always ticks 20 TPS; eagerly generates 625 spawn chunks; 15s LMDB fsync storms | LMDB (`heed`, **1 TB mmap default per world**); persists every generated chunk; no dedup | 1,000 worlds request **1,000 TB virtual address space** (>128 TB x86-64 user VA!); `OnceCell` global config/whitelist/commands/MQ; discards `Handshake.server_address` |
| **SteelMC** (`Steel-Foundation/SteelMC`) | Rust Nightly (AGPL-3.0) | 26.3 (777) | 5 thread pools + 1 OS thread/world | Always ticks 20 TPS across 2 loops | Custom `.srg` (`STLR` + Zstd); open FDs per region; no CoW/dedup | ~100k OS threads for 1k servers; global `SERVER: OnceLock`; 1 port/server; drops handshake hostname |
| **Sunrise** (`sunrise-org/sunrise`) | Rust (PolyForm-Shield-1.0) | 26.3 (777) | **2 OS processes/server** + job/io pools + 1 thread/pre-play conn | Vanilla `pause-when-empty-seconds`, but 20 Hz loop stays alive | Vanilla Anvil `.mca` + per-save `Writer` thread (has in-RAM uniform section interning) | 2,000 processes for 1k servers; single-player engine swap model (`enter_level`/`as_guest`); 1 port/server; requires Mojang JAR + Java 25 asset prep |

### The Core Insight
Even the fastest Rust rewrites inherited Mojang's 2009 architectural dogma:
> **1 Minecraft Server = 1 OS Process = 1 TCP Port = N Thread Pools = 1 Always-On 20 Hz Loop = Full-Chunk Mutable Persistence**

Replacing Java with Rust improves single-server RAM by ~5–20×, but does **not** break the linear `O(N)` scaling of processes, threads, sockets, idle wakeups, duplicate registries, and unmodified chunk storage. To make Minecraft hosting effectively free, we must replace the single-tenant process model with a **single-process, multi-tenant, procedural-first, copy-on-write serverless hypervisor**.

---

## 2. The Eight Architectural Breakthroughs of AtomicMC

1. **Protocol-Level Virtual-Host (SNI) Multiplexing on One Socket** (`crates/atomic-core/src/conn.rs`)
   - Every player comes in over **one single TCP listener** (with a `4,096` accept backlog). With hostname routing (`--data-dir`, or an existing `atomic_data/`), the `server_address` in the `Handshake (0x00)` packet selects the isolated tenant (e.g., `alice.atomic.local`, `t000042.atomic.local`).
   - The [standalone and Network layouts](server_architecture.md#standalone-and-network-folder-layouts) (`server.toml`, `network.toml`) do not look at the hostname. New players come into the entry Service, and `/instance` or `/server` moves them on.
   - Zero per-server sockets, zero per-server OS processes, zero per-server thread pools.

2. **Shared Immutable Protocol & Registry Runtime** (`crates/atomic-protocol/src/shared.rs`)
   - All 21 Minecraft 1.21.8 (Protocol 772) `RegistryData` packets, `SelectKnownPacks`, `UpdateTags`, `Brand`, and `GameEvent` packets are encoded **once globally** into immutable `Bytes` buffers (~40 KB total with compression) and sent zero-copy across unlimited tenants.

3. **Three-Tier Serverless Lifecycle (`Frozen ↔ Hot`) with Sub-Millisecond Wake-on-Join** (`crates/atomic-core/src/hypervisor.rs`)
   - **Frozen**: Dormant worlds hold **0 chunks, 0 entities, 0 CPU cycles, and 0 file descriptors** — only a 16-byte `(tenant_hash -> WAL offset)` index entry. With 1,000,000 worlds that nobody has visited yet, that is ~50 bytes of RAM and ~89 bytes of disk each. Worlds with players and changes need more disk, and index entries for their records.
   - **Status Ping Without Waking**: `Status (intent=1)` reads tenant metadata directly from disk without activating the world.
   - **Wake-on-Join**: On `LoginAcknowledged`, the tenant rehydrates metadata + sparse block deltas + offline player positions via O(1) offset seeks, usually in well under a millisecond. If the terrain around the player is already cached, the world is playable a few milliseconds later. In a world that nobody has visited, the terrain has to be generated first, which takes seconds (see the [density benchmarks](README.md#density-benchmarks)).
   - **Aggressive Zero-Idle Hibernation**: Once the last player leaves and the configurable grace period elapses, what changed is saved and the entire `TenantRuntime` is dropped. The shared terrain cache stays in memory.

4. **Procedural-First Delta-Only Copy-on-Write (CoW) Worlds** (`crates/atomic-world/src/overlay.rs`)
   - Terrain follows from the seed alone, so tenants only keep what differs from it. The generator (`crates/atomic-world/src/worldgen`) implements vanilla 1.21.8's: density functions, biomes, aquifers, surface rules, carvers, features and structures.
   - **Tier 0 (Unmodified chunks)**: **0 bytes per tenant.** They come from a `WorldSource` that is shared by all tenants with the same seed, dimension and level type. Finished chunks are kept in two bounded caches for the whole process: in memory (`--chunk-cache`, 8,192 chunks of about 25 KB by default) and on disk (`--chunk-disk-mb`, 4,096 MB by default). Terrain that a plugin [generated ahead](docs/plugins.md#chunky) is in `state/pregenerated` instead, without a limit and for good; threads of its own make it, which begin nothing new while players wait for chunks. Their encoded packets are in the bounded global `SharedChunkWireCache`.
   - **Tier 1 (Sparse Overlay, 1–4,096 edits/chunk)**: Stored as a compact `FxHashMap<u32, u16>`.
   - **Tier 2 (Dense Overlay, >4,096 edits/chunk and bulk edits)**: One `Patch` for each section with changes: an `Arc<ChunkSection>` with bit-packed palettes (`1/2/4/8` bits/entry) and a bit for every changed block. Everything else is still read from the shared terrain. Sections of generated terrain are deduplicated across tenants by their `xxh3` hash (`SectionInterner`).

5. **Sharded Fixed-FD Copy-on-Write Delta WAL** (`crates/atomic-storage/src/lib.rs`)
   - All tenants share a fixed pool of 16 CRC32-checksummed WAL shard files (`shard_00.awal`..`shard_15.awal`). They hold the metadata of each tenant, the changed Overworld blocks of its first World, and player positions. Inventories, entities, containers and the changes in the Nether and the End are in a `survival.json` for each tenant that has any, and [additional Worlds](docs/worlds.md) have folders of their own.
   - Split index (`meta_offsets: FxHashMap<u64, u64>` + `history: FxHashMap<u64, TenantHistory>` allocated only for mutated worlds) plus 256 KiB buffered WAL recovery allows **1,000,000 independent persistent worlds** to recover from disk in about **0.1 s** using **47 MiB RAM** and **89 MB disk** (4-core Linux VM, December 30, 2026).

6. **Single-Task Connection Loop & Progressive Two-Phase Chunk Streaming** (`crates/atomic-core/src/conn.rs`)
   - Each player uses **1 Tokio task** (`tokio::select!`) instead of 2, with dynamic 512 B read buffers and a send queue that is limited by its size: a client that is more than 32 MiB behind is disconnected (`crates/atomic-core/src/net.rs`).
   - **Phase 1**: Encodes center `3×3 = 9` chunks off-lock and coalesces with `LoginPlay` + `SynchronizePlayerPosition`. Joining ten worlds one after the other took 1.6 s on average until playable with new terrain, and about 7 ms on the second visit (4-core Linux VM, December 30, 2026).
   - **Phase 2**: The tick sends the outer rings through `ChunkSender`, which follows vanilla's `PlayerChunkSender`: nearest chunks first, at the pace that the client acknowledges. Chunks whose terrain is not there yet are requested in the background.

7. **Separate Thread Pools for Ticks and Terrain** (`crates/atomic-core/src/hypervisor.rs`, `crates/atomic-world/src/source.rs`)
   - `2` Tokio I/O threads (`--io-threads`), half of the CPU's, from `2` to `8`, for `tick_pool` (`--tick-threads`), and `2` to `4` for `chunk_pool`, depending on the CPU (`--chunk-threads`). `chunk_pool` wakes worlds and prepares the first chunks of players who join.
   - Terrain that players walk into is generated by a pool of its own (`atomic-gen`) with one thread less than the CPU has. A chunk needs steps of the chunks around it. Its thread makes those that no other thread is making, goes on with another chunk while it would have to wait, and helps with the chunks of others when the queue is empty. World edits have a pool too, and saving has a thread. These numbers do not grow with the number of worlds.
   - A tick never waits for terrain: chunks that are missing are requested in the background. It does encode and compress the chunks that it sends, unless their packets are in the `SharedChunkWireCache`.
   - With fewer than `2` active worlds (`--parallel-tick-min`), worlds tick one after the other, and `tick_pool` only shares the chunks to encode.

8. **Strict Tenant Isolation & Genuine Gameplay** (`crates/atomic-core/src/tenant.rs`)
   - Each tenant has isolated block overlays, entity ID spaces, player lists, tab lists, chat channels, commands (`/tp`, `/gamemode`, `/time`, `/seed`, `/setblock`, `/getblock`, `/who`), seeds, world clocks, scheduled gravity block ticks (falling sand/gravel), ambient wandering entities, player inventory/held-slot persistence, and `max_players` quotas.

---

## 3. Iterative Profiling & Optimization Journey

This is the history of the first builds, from December 6 and 7, 2026. The numbers describe those builds, which had a much simpler terrain generator and much less gameplay than today's. See the [density benchmarks](README.md#density-benchmarks) for newer results.

Every optimization was driven by real profiling measurements on our test host (**Intel Core i5-9400F @ 2.90 GHz, 6 cores / 6 threads, 32 GB RAM, Windows 11, Rust 1.93.1, JDK 21.0.12**):

| Iteration | Bottleneck Discovered | Architectural Fix | Measured Impact |
|---|---|---|---|
| **Round 1 → Round 2** | `add_player()` generated & compressed 81 chunks synchronously while holding `tenant.inner.lock()` → capped at **65 joins/sec**, **43.6 ms** cold-start, **31.8 ms** MSPT spikes during joins. | Lock-free `PlayerJoinPlan`, progressive 3×3 core + background outer-ring streaming, direct zero-alloc wire encoder (reusing `surf_map`, eliminating 952k transient `SectionInterner` allocations & 5× noise recomputation). | Cold-start dropped **43.6 ms → 2.85–5.5 ms** (**8× faster**); joins/sec jumped **65 → 697–1,518/sec** (**11–23× faster**). |
| **Round 1 → Round 2** | `TenantOffsets` held two empty `Vec<u64>` headers per dormant world (**171 B RAM/world**) and unbuffered recovery (**1,037 ms** for 100k worlds). | Split `meta_offsets` (`u64 -> u64`) from lazy `history` map + 256 KiB buffered WAL scan/bulk write. | Dormant RAM dropped **171 B → 43.3 B/world** (**4× smaller**); **1,000,000 worlds** recover in **519 ms** (**41.3 MB RAM**). |
| **Round 2 → Round 3** | Sharing `tick_pool` with Phase-2 background outer-ring chunk compression caused head-of-line priority inversion (**MSPT spiked to 984–1,637 ms / 0.6 TPS** at 2k–6k unique-seed worlds). Default OS TCP backlog (`128`) dropped 504 connections under 600/s churn. | Isolated dedicated `tick_pool` (2 threads) from `chunk_pool` (2 threads) + backpressure semaphore on outer rings + `TcpSocket::listen(4096)`. | At **6,000 active worlds**, MSPT dropped **1,637 ms → 4.92 ms (333× faster)**, restoring **20.00 TPS**; churn errors dropped **504 → 0** (`598.3 wakes/sec`). |
| **Round 3 → Ceiling** | At 10,000 loopback clients from `127.0.0.1`, Windows's single-IP 16,384 ephemeral port table exhausted `TIME_WAIT` ports at 6,278 connections. | Multi-IP loopback client binding (`127.0.0.2..127.0.0.17`) simulating real distinct remote player IPs. | Unlocked **10,000/10,000 (0 errors)** at **10.0 ms MSPT / 20.0 TPS / 178.6 MB RAM** and **14,943–15,786 peak active worlds** at **20.0 TPS / 234–246 MB RAM** (hitting Windows's global 16,384 handle/port pool while 18+ GB host RAM remained free!). |
| **Round 4 (Survival Parity)** | Adding full survival fluids + 3D caves caused `fluids_us` to hit **2,525 ms/tick (0.71 TPS)** at 2,167 active worlds: `SPARSE_PROMOTION_THRESHOLD=128` triggered synchronous chunk generation inside the tick loop, followed by 4,096-block `ChunkSection` cloning & global `SectionInterner` DashMap contention on every fluid mutation + `O(N)` `VecDeque` tick scanning. | Raised `SPARSE_PROMOTION_THRESHOLD` to `4,096`, replaced materialized mutations with lock-free in-place `Arc::make_mut`, replaced `VecDeque` with `O(1)` `BTreeMap<due_tick, _>` + `FxHashSet` dedup, added vanilla shortest-path-to-drop water flow & air/cave short-circuits. | `fluids_us` dropped **2,525,124 µs → 425 µs (5,934× faster)**; **2,000/2,000 full-survival worlds** hit **20.00 TPS / 8.28 mspt / 99.71 MB RAM (`51.1 KB/world`)** and **3,078 active full-survival worlds** (of 4,000 requested; 598 joins failed) hit **20.00 TPS / 6.20 mspt / 170.35 MB RAM (`56.7 KB/world`)**, hibernating cleanly back to `0` active! |
| **Round 5 (Data-Driven Compositional Engine)** | Hardcoded 8-mob `MobKind` enum, ~100 hand-written crafting recipes, and ~60-block loot/item match tables could not scale to all 1,105 blocks, 1,416 items, 151 entities, and 1,345 recipes without code bloat or per-tenant heap overhead. | Built offline compiler (`tools/gen_vanilla_data.py`) + `crates/atomic-data` compiling official MC 1.21.8 JSON registries & PaperMC JAR loot tables into immutable `.rodata` slices, binary state LUTs (`include_bytes!`), `[u64; WORDS]` tag bitsets, stack-allocated bipartite shapeless matcher, 16-byte `Copy` `ItemStack` (packed durability + 4 enchants + potion), and compositional AI bitflags/goals + tiny `MobExtra` union. | **Zero-regression economics**: 100k dormant worlds stay at **58.62 B/world** private RAM & **86.89 B/world** disk (`0` active); **20/20 vs 20/20** differential parity against PaperMC 1.21.8 (including catching & fixing innate mob armor); **2,000/2,000** active worlds sustain **20.00 TPS / 10.09 mspt / 57.0 KB/world** and **2,965 active** (of 4,000 requested; 485 joins failed) sustain **20.00 TPS / 7.98 mspt / 63.7 KB/world**! |

---

## 4. Honest Scope, Trade-Offs & Next Frontiers

This is what AtomicMC does today, and where it still falls short. The [roadmap](ROADMAP.md) tracks the open work.

- **What works today**:
  - **Compared with PaperMC 1.21.8**: The [parity suite](parity-tests/README.md) passed **13,137 of 13,164 checks (99.79%)** in the [report of December 30, 2026](parity/REPORT.md). Paper itself passed 99.72% against the same goldens.
  - **Data-Driven `atomic-data` Registries (`0 B/tenant` RAM)**: Offline-compiled MC 1.21.8 registries covering **1,105 blocks / 27,946 states**, **1,416 items**, **151 entity types**, **1,345 numeric recipes** (673 shaped, 295 shapeless, 114 cooking, 254 stonecutting, 9 smithing), **412 `[u64; WORDS]` tag bitsets**, **42 enchantments**, **39 status effects**, **46 potions**, **63 brewing recipes**, **49 damage types**, and **1,332 compiled block/entity loot entries**.
  - **Mobs & Combat**: All 151 entity types can be summoned. Mobs find their way with vanilla's A\* (`mob/path.rs`). Villagers have professions, trades, gossip and daily schedules, and there are raids, the Warden, the Wither, and the Ender Dragon with its phases. Combat covers armor, status effects, enchantments, shields, totems and durability.
  - **Protocol & Online-Mode Crypto**: Mojang online-mode authentication (shared 1024-bit RSA keypair, Mojang signed SHA-1 `hasJoined`, continuous AES-128-CFB8 stream cipher).
  - **World**: Vanilla's terrain generation in the Overworld, **The Nether** and **The End** (the latter two take no memory until visited), sky and block light, fluids, redstone in vanilla's update order, workstations including the enchanting table, and boats, minecarts and elytra.
  - **Plugins (experimental)**: Sandboxed WebAssembly plugins with commands, events, menus, storage and live reload. See the [SDK documentation](docs/sdk/README.md).
  - **Density**: Dormant worlds stay cheap (see above). For active worlds, the [newest published runs](README.md#density-benchmarks) on the test host sustained **20** pre-generated Survival worlds with a player each, and **10** with new terrain. The runs with thousands of active worlds in section 3 are from the first builds and do not describe the current one.
- **Known gaps**:
  - The client movement scenarios, including swimming, Elytra and Riptide, and the End fight scenarios pass in the latest report. A fresh Survival playthrough through the End fight still needs verification.
  - World generation and some mob behavior still have differences or need verification. The [parity report](parity/REPORT.md) lists the failing checks.
  - Generating new terrain is the limiting phase when many new worlds are joined at once.
- **Next frontiers**:
  - **Higher-concurrency I/O & Linux `io_uring` + `SO_REUSEPORT`** for very many connections.
  - **Cold Object-Storage Tiering (S3/R2)** for the sharded CoW WAL, so that dormant world capacity scales beyond the local SSD.
