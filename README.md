<p align="center"><img src="assets/readme-banner.webp" alt="AtomicMC" width="100%"></p>

# AtomicMC

[![Join our Discord](https://img.shields.io/badge/Discord-Join%20the%20chat-5865F2?logo=discord&logoColor=white)](https://dc.atomicmc.org)

**Minecraft, rewritten to run thousands of worlds on one server.**

AtomicMC is a from-scratch Rust server for **Minecraft Java Edition 1.21.8**. One process and one port serve isolated, persistent worlds. Worlds wake when players join and hibernate when empty.

[Discord](https://dc.atomicmc.org) · [Quick start](#quick-start) · [Documentation](docs/README.md) · [Plugins](docs/sdk/README.md) · [Roadmap](ROADMAP.md) · [Architecture](ARCHITECTURE.md) · [Contributing](CONTRIBUTING.md)

## Project status

AtomicMC is in active development. You can try it with a vanilla Java client today. The current target is faithful Java 1.21.8 Survival and predictable operation across many worlds.

| Snapshot | Result |
| --- | ---: |
| Paper 1.21.8 behavioral checks | **14,188 / 14,194 (99.96%)** |
| Scenarios passing every check | **1,233 / 1,238** |
| Registry checks | **4,291 / 4,291** |
| Paper self-test against the same goldens | **14,167 / 14,194 (99.81%)** |

These numbers come from the suite at [checkpoint `e5cf7cd`](https://github.com/matyas-toth/atomicmc/commit/e5cf7cd), without `bundles_wills`, which has no golden. The suite samples gameplay and protocol behavior. Four of AtomicMC’s 6 check mismatches are known differences. The other two are in scenarios that passed in most repeats: `flying_wills` depends on chance, and `rules_wither` can fail because a charging wither moves toward a target, which it does not do on Paper. Of the 27 mismatches of the Paper self-test, 21 come from one End fight that did not start, and that passed in both repeats on a fresh world. The client movement scenarios pass in this run, but a fresh playthrough still needs verification. World generation still has small differences. See the [parity harness](parity-tests/README.md) to reproduce the run.

## Features

- **[NPCs](docs/npcs.md) and [holograms](docs/holograms.md).** Built in, and only packets: skins from players or images, heads that follow who is near, actions on a click, text with gradients and animations, pages, items and pictures. [Plugins](docs/sdk/figures.md) can use both.
- **[Skins](docs/skins.md).** Players have their skins without online mode as well, and change them with `/skin`.
- **[Worlds](docs/worlds.md).** Any number in an Instance: normal, flat or empty, from a schematic (`.schem`, `.litematic`, `.schematic`, `.nbt`) or an imported vanilla world, each with its own rules, difficulty, time and weather.
- **Standalone and Network layouts.** Run one server from `server.toml`, or configure multiple isolated Instances behind one listener with `network.toml`. `network reload` applies changes to settings, Services and Instances [while everybody plays](docs/reload.md).
- **Instance transfers.** Players use `/instance` or `/server` to switch Instances on the same connection. Each Instance has its own worlds, inventory, and saved player positions.
- **[Instances made by plugins](docs/instances.md).** An arena for each match or an island for each player, out of a Template and in milliseconds. A plugin can also choose where players of a Service go.
- **[Switches for what you do not need](docs/features.md).** Terrain generation, combat, weather, the daylight cycle and the AI of mobs can be off in an Instance, and cost nothing then.
- **Ranks and permissions.** Built in for every server, with inheritance, scopes, temporary grants, and `/perm why` to explain a decision. [Guide](docs/permissions.md).
- **Plugins (experimental).** Sandboxed WebAssembly plugins with typed commands, events, menus, storage, transfers, and live reload. [SDK documentation](docs/sdk/README.md).
- **Wake on join.** Empty worlds can hibernate. Chunk, packet, and storage resources are shared where the engine can safely reuse them.
- **Survival gameplay.** Overworld, Nether, and End generation, mobs and raids, combat, crafting, villagers, enchanting, redstone, and an implemented Ender Dragon fight.
- **Persistent world state.** AtomicMC stores world changes in its own sharded storage engine.
- **Hosting tools.** A local metrics endpoint, a REST control plane, an optional [dashboard](dashboard/README.md), and a [benchmark suite](benchmarks/bench_suite.py).

## Quick start

Download the file for your system from the [releases](https://github.com/matyas-toth/atomicmc/releases), put it into an empty folder, and start it there. Files are named `atomicserver-{minecraft version}-{build}-{system}` and exist for Windows and Linux on x64 and ARM64. On Linux, run `chmod +x` on the file first. Pre-releases are published automatically from every change that passes the Rust, layout, and plugin tests.

For a lobby and a Survival server with a compass menu, a shop, spawn protection, and a scoreboard, download the example Network from the same release and follow [its guide](docs/example-network.md).

For a game to play right away, there is [The Bridge](docs/thebridge.md): one against one with a lobby, a queue, arenas that are made for each match, levels and leaderboards.

### Build from source

Install a current stable Rust toolchain. On Windows, install the Visual Studio C++ Build Tools and run these commands from a Developer PowerShell.

```sh
cargo build --release -p atomic-server
cargo run --release -p atomic-server -- --root ./my-server
```

Open **Minecraft Java Edition 1.21.8**, choose **Multiplayer → Direct Connection**, and enter **`127.0.0.1:25565`**. The first launch generates `my-server/server.toml` and the standard folders. Joining creates the world. Edit `server.toml` for settings such as the MOTD and difficulty. Type `op YourName` into the console to make yourself an admin. Enable `online_mode` before exposing the listener to players you don’t trust.

To grow into a Network, stop the server and run `atomic-server --root ./my-server upgrade`. The [layout guide](server_architecture.md#running-phase-1) shows how to add a lobby and switch between Instances. Existing hostname-routed deployments and fleet benchmarks use `--data-dir`.

## Density benchmarks

**Current cold-world run, December 27, 2026.** AtomicMC `f97fed2` ran on an **Intel Core i5-9400F (6 cores / 6 threads, 2.90 GHz base)** with **32 GiB DDR4-2400**, an **MSI M450 1 TB NVMe SSD**, and **Windows 11 Pro build 26300**. Each tier started a fresh AtomicMC process and data directory with unique seeds, one Java 1.21.8 protocol bot per world, view distance 4, and ambient mobs enabled.

| Worlds requested | Peak players online | Observed TPS at full load | Mean sampled MSPT at full load | Peak server RAM¹ | Outcome |
| ---: | ---: | ---: | ---: | ---: | --- |
| 5 | 5 | 19.95 | 7.11 | 686.80 MiB | Completed |
| 10 | 10 | 19.95 | 14.66 | 701.64 MiB | Completed |
| 20 | 16 | — | — | 1,074.09 MiB | Stopped after the cold-join run timed out |
| 20, retry | 6 | — | — | 615.83 MiB | Stopped during joins after eight consecutive host CPU samples at or above 92% |

¹ Peak resident memory of the shared server process across each run, including cold generation.

**Ten worlds is the highest fully verified tier in this run.** Startup was the limiting phase. The 20-world retry hit the CPU guard with at least 14.59 GiB of RAM still available, so the ladder stopped before 50. The maximum number of already-running worlds remains unmeasured.

[Method and detailed results](benchmarks/density_f97fed2.md) · [Raw samples](benchmarks/results_density_f97fed2.json) · [Windows benchmark runner](benchmarks/density_ladder.py)

### Pre-generated worlds

On the same host and server build, **20 pre-generated Survival worlds** completed a 45-second hold with one moving bot per world and ambient mobs enabled. In the final full-load window, the server averaged **19.79 observed TPS** and **28.62 sampled MSPT**, at **390.64 MiB** peak resident memory across the run.

| Worlds | Full-view join ramp | Observed TPS | Mean sampled MSPT | Peak resident RAM |
| ---: | ---: | ---: | ---: | ---: |
| 5 | 0.46 s | 20.05 | 7.56 | 305.39 MiB |
| 10 | 1.12 s | 19.95 | 14.87 | 348.54 MiB |
| 20 | 2.44 s | 19.79 | 28.62 | 390.64 MiB |
| 25, paced joins | — | 16.88¹ | 54.52¹ | 418.10 MiB |

¹ Eight seconds with all 25 players connected, ending at the host CPU guard. The 25- and 50-world burst-join attempts hit the tick guard before completing a hold. Twenty is the highest verified tier under the run’s limits.

[Warm-world method and results](benchmarks/density_warm_f97fed2.md) · [Raw warm-world samples](benchmarks/results_density_warm_f97fed2.json)

### Parallel-tick candidate

On the same host, lowering the tick-pool threshold from 32 to **2 active worlds** (working tree on `f97fed2`, uncommitted) changed the pre-generated results to:

| Worlds | Full-view join ramp | Observed TPS | Mean sampled MSPT | Peak resident RAM | Outcome |
| ---: | ---: | ---: | ---: | ---: | --- |
| 5 | 0.40 s | 20.04 | 4.02 | 237.63 MiB | Completed |
| 10 | 0.69 s | 20.00 | 7.98 | 322.65 MiB | Completed |
| 20 | 1.59 s | 19.62 | 18.22 | 479.93 MiB | Completed |
| 25, paced joins | 8.14 s | 19.58 | 22.63 | 454.81 MiB | Completed |
| 25, burst joins | 2.27 s | 19.47 | 22.29 | 457.48 MiB | Full hold; just under the 19.5 TPS steady gate |
| 50, burst joins | — | — | — | 375.04 MiB | Tick guard during joins after all 50 connected |

The candidate cold ladder completed 5 worlds at 19.98 TPS / 4.56 MSPT (9.38 s ramp) and 10 worlds at 20.00 TPS / 9.03 MSPT (43.60 s ramp); 20 worlds stopped with 16 joined and 4 failed. The candidate runs disabled the whole-host CPU guard (`--host-cpu-guard-pct 101`) because background desktop load tripped it on the baseline too; minimum available commit stayed above 9.17 GiB. Repeated parity checks attributed the three flagged full-suite mismatches to baseline flakiness; details and caveats are in the [parallel-tick report](benchmarks/scheduler_tick_parallelism.md) · [candidate cold samples](benchmarks/results_density_scheduler.json) · [candidate warm samples](benchmarks/results_density_warm_scheduler.json).

Earlier builds reached 4,000 connected players across 4,000 worlds in a historical density workload and 1,000 connected players across 100 worlds in a historical SMP workload. The results describe their respective builds and workloads. [Historical density results](benchmarks/results_round3.json) · [Historical SMP results](benchmarks/results_smp.json)

## Roadmap and contributions

The [roadmap](ROADMAP.md) tracks AtomicMC’s gameplay, hosting, and release milestones. See [Contributing](CONTRIBUTING.md) for development and AI-assisted contribution rules, [Code of Conduct](CODE_OF_CONDUCT.md) for community expectations, and [Security](SECURITY.md) for private vulnerability reporting.

AtomicMC is available under either the [MIT license](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE). See [third-party notices](THIRD_PARTY_NOTICES.md) for attribution.
