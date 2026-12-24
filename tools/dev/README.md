# Parity development guide

Goal: vanilla Minecraft Java 1.21.8 behaviour (reference: PaperMC 1.21.8), without losing the
multi-tenant density advantages.

## Reference material (`.research/`, gitignored, only in the main checkout)

`tools/dev/research_dir.py` resolves it from linked worktrees too. Never copy, link, junction or
delete it.

- `.research/mojmap-src`: decompiled Paper 1.21.8 with Mojang names (the source of truth).
- `.research/mojmap-classes/data/minecraft`: vanilla data pack (worldgen, loot, tags, recipes).
- `.research/paper-reports/gen/reports`: registries, blocks, packets.
- `.research/dumper/*.java` (sources mirrored in `tools/dumpers/`): run inside the Paper jar to dump
  runtime values. Classpath is in `.research/dumper/cp.txt` (relative to that directory):
  `cd .research/dumper; CP=$(cat cp.txt); javac -proc:none -cp "$CP" X.java; java -cp ".;$CP" X out.json`
- `.research/upstreams/`: ferrumc, pumpkin, steelmc sources for inspiration.

`python tools/dev/java_extract.py <Class,Class|@pkg/dir> <method,method|*> [--except m,m]` prints
decompiled methods in a compact form (e.g. `@level/block tick,updateShape`).

## Building (Windows, vcvars is required)

`cmd //c "tools\\dev\\cargo_vc.cmd build --profile fast -p atomic-server"` from the checkout root
(Git Bash). `--profile fast` is the development loop (incremental, no LTO); binary in
`target/fast/atomic-server.exe`. Set `CARGO_BUILD_JOBS=3` when other builds run on the machine.
Unit tests: `cmd //c "tools\\dev\\cargo_vc.cmd test --profile fast -p atomic-world"`.

## Differential harness

`PARITY_ATOMIC_BIN=<abs path to exe> python parity-tests/run.py --target atomic --compare --jobs 4 --base-port 29500 --filter "fluids/*,redstone/*"`

- Filters are comma separated globs over `id`, `category` or `category/id`. A filtered run writes
  `parity-tests/out/last_atomic_compare_<filter>.json` with expected/actual per check.
- Each parallel user needs its own `--base-port` range (ports `base .. base+2*units`, plus 1000 for metrics).
- `--target paper` runs the same scenarios on Paper (goldens are recorded only from Paper with `--record`).
- Every worker is its own process. Paper instances take about 1.5 GB each.

## Rules

- Never hardcode expected test outputs, weaken assertions, edit goldens by hand, skip failures or
  special-case the harness's coordinates/names. Port the real mechanism from the decompiled source.
- Goldens come only from Paper. Changing an existing scenario's source invalidates its golden.
- Data-oriented storage, shared immutable resources (`Arc`, interned sections, `.rodata` tables),
  zero work for dormant worlds, no per-tenant threads.
- Keep `cargo test` green for the crates you touch; add focused unit tests for ported algorithms.
- Heredocs in Git Bash lose a level of backslashes: write scripts with a file-writing tool instead.
