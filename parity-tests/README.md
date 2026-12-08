# AtomicMC Behavioral Parity Verification Oracle (`parity-tests/`)

Self-contained Protocol 772 (Minecraft Java Edition 1.21.8) behavioral parity verification suite comparing **AtomicMC** directly against live **PaperMC 1.21.8** goldens.

## Philosophy

- **Zero gameplay shortcuts or target-specific normalization**: `harness/normalize.py` defines ONE target-agnostic `normalize_value()` applied identically to PaperMC and AtomicMC.
- **No hand-edited goldens**: Every golden in `parity-tests/golden/` is recorded strictly from `.research/paper-baseline/paper-1.21.8.jar` and cryptographically stamped with `paper_version`, `paper_jar_sha256`, `scenario_sha256`, and `content_sha256`. Tampering or stale scenarios fail loudly before execution.
- **Mandatory Paper-vs-Paper Oracle Self-Test**: Two fresh PaperMC runs must match recorded goldens **100.00% (0 flaky checks)** before AtomicMC numbers are trusted.
- **Honest Failure Reporting**: AtomicMC failing checks is the expected measurement — checks are never skipped, xfailed, weakened, or widened because AtomicMC fails them.

---

## Quickstart Commands

### 1. Record PaperMC 1.21.8 Goldens
```powershell
python parity-tests/run.py --target paper --record --jobs 4
```
- Only `--target paper` is permitted with `--record`.
- Writes verified goldens to `parity-tests/golden/<category>/<scenario_id>.json` and `parity-tests/golden/manifest.json`.

### 2. Run Mandatory Paper-vs-Paper Oracle Self-Test
```powershell
python parity-tests/run.py --target paper --compare --jobs 4
```
- Runs every scenario on fresh PaperMC 1.21.8 instances and compares against recorded goldens.
- Writes `parity/selftest_paper.json` and exits non-zero if **any** check differs.

### 3. Run Full AtomicMC Comparison & Generate Reports
```powershell
python parity-tests/run.py --target atomic --compare --jobs 4
python tools/parity_audit.py
```
- Compares `target/release/atomic-server.exe` against the PaperMC goldens.
- Writes:
  - `parity/results.json` (full structured results)
  - `parity/REPORT.md` (human-readable breakdown, worldgen percentages, top 50 mismatches with repro commands, unsupported commands)
  - `parity/parity_matrix.json` (derived strictly from `parity/results.json`)

### 4. Filter to a Single Category or Scenario
```powershell
# Run one category
python parity-tests/run.py --target atomic --compare --filter "combat/*" --jobs 2

# Run one exact scenario
python parity-tests/run.py --target atomic --compare --filter "redstone_piston_qc" --jobs 1

# Run only hand-written scenarios (skip generated registry batches)
python parity-tests/run.py --target atomic --compare --no-generated --jobs 4
```

---

## Architecture

| Path | Responsibility |
|---|---|
| `parity-tests/run.py` | Parallel CLI runner (`--target`, `--record`, `--compare`, `--filter`, `--jobs`) |
| `parity-tests/harness/mc_protocol.py` | Pure-Python Protocol 772 (MC 1.21.8) client, Slot+component decoder, chunk & event capture |
| `parity-tests/harness/mca_reader.py` | Pure-Python Anvil `.mca` region & entity NBT reader |
| `parity-tests/harness/registries.py` | Official extracted MC 1.21.8 registry tables (27,946 block states, 1,416 items, 151 entities, 1,407 recipes, 42 enchants, 39 effects, 49 damage types) |
| `parity-tests/harness/normalize.py` | Single shared target-agnostic normalizer (see `NORMALIZATION.md`) |
| `parity-tests/harness/comparator.py` | `exact`, `tolerance`, `tick_window`, `distribution` (Chi-Square/KS), and `worldgen` percentage comparators |
| `parity-tests/harness/golden.py` | Golden persistence + SHA-256 jar/scenario/content integrity checks |
| `parity-tests/harness/servers.py` | Fresh-world lifecycle manager for PaperMC 1.21.8 and AtomicMC |
| `parity-tests/harness/dsl.py` | `Scenario` & `ScenarioContext` (`/tick freeze`, `/tick step N`, deterministic arenas, `.mca` & worldgen capture) |
| `parity-tests/scenarios/` | 185 hand-written scenarios across 12 gameplay categories |
| `parity-tests/generators/registry_gen.py` | 68 batched registry sweeps generating 4,300+ individual behavioral checks |
| `parity-tests/golden/` | Recorded PaperMC 1.21.8 goldens (never hand-edit) |
| `parity-tests/NORMALIZATION.md` | Specification of canonical normalization and check types |

---

## Adding a New Scenario

1. Add a `run(ctx: ScenarioContext) -> None` function to the appropriate module under `parity-tests/scenarios/` and register a `Scenario(...)` in its `get_scenarios()` list.
2. Always keep scenarios deterministic:
   - Use `ctx.step_ticks(N)` (never wall-clock `time.sleep`).
   - Pass `{NoAI:1b}` when testing combat/physics/attributes on mobs so random wandering cannot cause jitter.
   - Use `kind="distribution"` with `>= 20` trials for genuine Minecraft RNG (Fortune drops, loot tables, crits with random spread).
3. Record its golden from PaperMC and verify determinism with Paper-vs-Paper:
   ```powershell
   python parity-tests/run.py --target paper --record --filter "<your_scenario_id>" --jobs 1
   python parity-tests/run.py --target paper --compare --filter "<your_scenario_id>" --jobs 1
   ```

---

## How to Work Through AtomicMC Failures

1. Open `parity/REPORT.md` and start with **Unsupported Commands** — implementing `/tick freeze`, `/tick step`, `/data get`, `/attribute`, `/damage`, `/item replace`, and `/execute` unblocks deterministic inspection across hundreds of scenarios at once.
2. Pick one failing category (e.g., `combat`, `redstone`, `blocks`, `crafting`, `fluids`) and reproduce a single failure tightly:
   ```powershell
   python parity-tests/run.py --target atomic --compare --filter "<scenario_id>" --jobs 1
   ```
3. Inspect the exact `expected` (PaperMC 1.21.8) vs `actual` (AtomicMC) diff in the output or `parity/results.json`.
4. Implement the true vanilla mechanic in `crates/`, rebuild `cargo build --release -p atomic-server`, and re-run that `--filter` until it matches PaperMC identically.
5. **Never** edit `parity-tests/golden/` or weaken a check's `kind`/`eps` to make AtomicMC pass. If you ever suspect a test bug, verify it on `--target paper --compare` first!
6. After fixing a subsystem, re-run the full comparison (`--target atomic --compare --jobs 4`) and `python tools/parity_audit.py` to track exact parity percentage progress over time.
