"""Hand-written World Generation & Seed Parity scenarios (15 scenarios: 5 seeds x 3 dimensions).

Every scenario emits a `kind="worldgen"` check reporting exact block-state match %,
biome match %, heightmap match %, heightmap MAE in blocks, and a separate structures
comparison — never collapsed into binary pass/fail.
"""

from __future__ import annotations

from harness.dsl import Scenario, ScenarioContext

WORLDGEN_SEEDS: list[int] = [1, 42, 1337, 42424242, -123456789]

# 4 fixed chunk coordinates per dimension (sampled identically on PaperMC and AtomicMC)
DIM_CHUNKS: dict[str, list[tuple[int, int]]] = {
    "overworld": [(0, 0), (1, 0), (0, 1), (-1, -1)],
    "the_nether": [(0, 0), (1, 0), (0, 1), (-1, -1)],
    "the_end": [(0, 0), (1, 0), (0, 1), (-1, -1)],
}

DIM_STRUCTURES: dict[str, list[str]] = {
    "overworld": ["village_plains", "ruined_portal", "mineshaft", "stronghold"],
    "the_nether": ["fortress", "bastion_remnant"],
    "the_end": ["end_city"],
}


def _make_worldgen_scenario(seed: int, dim: str) -> Scenario:
    seed_slug = f"neg{abs(seed)}" if seed < 0 else str(seed)
    sid = f"worldgen_seed_{seed_slug}_{dim}"

    def run(ctx: ScenarioContext) -> None:
        data = ctx.capture_worldgen_chunks(
            dimension=dim,
            chunk_coords=DIM_CHUNKS[dim],
            structure_queries=DIM_STRUCTURES[dim],
        )
        ctx.record_check("worldgen_snapshot", data, kind="worldgen")

    return Scenario(
        id=sid,
        category="worldgen",
        description=f"Seed {seed} {dim} worldgen parity (blocks, biomes, heightmaps, structures)",
        run_fn=run,
        seed=seed,
        level_type="normal",
        difficulty="normal",
        needs_fresh_server=True,
        use_tick_freeze=False,
        meta={"seed": seed, "dimension": dim},
    )


def get_scenarios() -> list[Scenario]:
    out: list[Scenario] = []
    for seed in WORLDGEN_SEEDS:
        for dim in ("overworld", "the_nether", "the_end"):
            out.append(_make_worldgen_scenario(seed, dim))
    return out
