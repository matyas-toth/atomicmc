# AtomicMC roadmap

AtomicMC aims to deliver a faithful Minecraft Java 1.21.8 Survival server that can host many isolated worlds efficiently. The first release milestone is a build people can install, play through, and operate with documented limits. Open items describe work and acceptance criteria. They have no scheduled release dates.

## Available today

- [x] Connect with a vanilla Java 1.21.8 client and select a persistent world by hostname.
- [x] Wake worlds on join and hibernate empty worlds on a shared server process.
- [x] Play across all three dimensions with crafting, combat, mobs, redstone, and Survival progression.
- [x] Implement the End fight and respawn mechanics and exercise them in the Paper differential harness.
- [x] Publish reproducible density workloads and run the full behavioral suite against Paper goldens.

## Stabilize Survival

- [ ] Verify a fresh Survival playthrough through the End fight and dragon respawn. Make the automated fight scenario repeat reliably on the reference server and AtomicMC.
- [ ] Resolve outstanding client movement differences, starting with swimming, Elytra, and Riptide.
- [ ] Reproduce and address remaining stable differences in world generation, portals, mob behavior, and machinery across representative seeds and saves.
- [ ] Expand coverage for unmeasured mechanics and document compatibility limits, including world import and datapack support.
- [ ] Publish parity snapshots with the build, game version, scenario totals, and Paper self-test outcome.

## Validate hosting at scale

- [ ] Repeat density benchmarks on the current gameplay build with explicit player activity, world settings, and duration. Publish RAM, disk growth, tick latency, and errors.
- [ ] Run sustained workloads that include exploration, world churn, and reconnects. Verify that memory stabilizes and saves reopen correctly after restart.
- [ ] Document configuration, monitoring, backups and recovery, and safe network exposure for hosted instances.

## Prepare a public preview

- [ ] Define a support matrix and verify build, boot, and client join on each supported platform.
- [ ] Publish versioned binaries and a changelog with known limitations and upgrade notes.
- [ ] Run a community playtest with a feedback channel and triage blockers before a stable release.
