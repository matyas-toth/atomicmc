<p align="center"><img src="assets/icon.svg" width="72" alt="AtomicMC logo"></p>

# AtomicMC

**Minecraft, rewritten to run thousands of worlds on one server.**

AtomicMC is a from-scratch Rust server for **Minecraft Java Edition 1.21.8**. One process and one port serve isolated, persistent worlds. Worlds wake when players join and hibernate when empty.

[Quick start](#quick-start) · [Roadmap](ROADMAP.md) · [Architecture](ARCHITECTURE.md) · [Contributing](CONTRIBUTING.md)

## Project status

AtomicMC is in active development. You can try it with a vanilla Java client today. The current target is faithful Java 1.21.8 Survival and predictable operation across many worlds.

| Snapshot | Result |
| --- | ---: |
| Paper 1.21.8 behavioral checks | **12,626 / 12,680 (99.57%)** |
| Scenarios passing every check | **1,076 / 1,101** |
| Registry checks | **4,291 / 4,291** |
| Paper self-test against the same goldens | **12,633 / 12,674 (99.68%)** |

These numbers come from the full suite at [checkpoint `b760ef1`](https://github.com/matyas-toth/atomicmc/commit/b760ef1). The suite samples gameplay and protocol behavior. The Paper self-test reproduced 28 of AtomicMC’s 54 check mismatches. Client movement, world generation, and the complete End fight and respawn sequence still need verification or fixes. See the [parity harness](parity-tests/README.md) to reproduce the run.

## Features

- **Isolated worlds on a shared listener.** A hostname selects the world. Players can share a world by joining with the same hostname.
- **Wake on join.** Empty worlds can hibernate. Chunk, packet, and storage resources are shared where the engine can safely reuse them.
- **Survival gameplay.** Overworld, Nether, and End generation, mobs and raids, combat, crafting, villagers, enchanting, redstone, and an implemented Ender Dragon fight.
- **Persistent world state.** AtomicMC stores world changes in its own sharded storage engine.
- **Hosting tools.** A local metrics endpoint, a REST control plane, an optional [dashboard](dashboard/README.md), and a [benchmark suite](benchmarks/bench_suite.py).

## Quick start

Install a current stable Rust toolchain. On Windows, install the Visual Studio C++ Build Tools and run these commands from a Developer PowerShell.

```sh
cargo build --release -p atomic-server
cargo run --release -p atomic-server -- --bind 127.0.0.1:25565 --metrics-bind 127.0.0.1:25580 --data-dir ./atomic_data
```

Open **Minecraft Java Edition 1.21.8**, choose **Multiplayer → Direct Connection**, and enter **`127.0.0.1:25565`**. Joining creates the world on first use. The example uses loopback listeners and the server’s default offline mode. For available binding, authentication, and control-plane options, run `cargo run -p atomic-server -- --help`.

To try multiple worlds, point multiple local hostnames at the server and connect using each hostname. Keep using the same address for a world you want to revisit.

## Density benchmarks

A historical Windows 11 run on a six-core Intel i5-9400F recorded **4,000 connected players across 4,000 worlds at 20 TPS**, using **110.53 MB** of resident process memory. A separate SMP workload recorded **1,000 connected players across 100 worlds at 20 TPS**. These numbers describe those workloads and builds. World activity, exploration, view distance, and hardware affect the result.

[Density results](benchmarks/results_round3.json) · [SMP results](benchmarks/results_smp.json) · [Reproduce the benchmark](benchmarks/bench_suite.py)

## Roadmap and contributions

The [roadmap](ROADMAP.md) tracks AtomicMC’s gameplay, hosting, and release milestones. See [Contributing](CONTRIBUTING.md) for development and AI-assisted contribution rules, [Code of Conduct](CODE_OF_CONDUCT.md) for community expectations, and [Security](SECURITY.md) for private vulnerability reporting.

AtomicMC is available under either the [MIT license](LICENSE-MIT) or [Apache License 2.0](LICENSE-APACHE). See [third-party notices](THIRD_PARTY_NOTICES.md) for attribution.
