"""AtomicMC Vanilla 1.21.8 (Protocol 772) Parity Matrix Auditor.

Derives `parity/parity_matrix.json` STRICTLY from the behavioral oracle's
`parity/results.json` (produced by `parity-tests/run.py --target atomic --compare`).

The legacy smoke-test `diff_verified` label and source-file grepping have been
retired. Every category reports honest exact-match percentages against live
PaperMC 1.21.8 goldens.
"""

from __future__ import annotations

import json
import os
import sys
from datetime import datetime, timezone
from typing import Any

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RESULTS_PATH = os.path.join(ROOT, "parity", "results.json")
OUT_PATH = os.path.join(ROOT, "parity", "parity_matrix.json")


def _status_from_pct(match_pct: float, total: int) -> str:
    if total == 0:
        return "unmeasured"
    if match_pct >= 99.99:
        return "exact_parity"
    if match_pct >= 90.0:
        return "high_parity"
    if match_pct >= 50.0:
        return "partial_parity"
    if match_pct > 0.0:
        return "early_parity"
    return "unimplemented_or_failing"


def build_matrix() -> int:
    if not os.path.exists(RESULTS_PATH):
        print(
            f"ERROR: {RESULTS_PATH} not found. Run:\n"
            f"  python parity-tests/run.py --target atomic --compare --jobs 4",
            file=sys.stderr,
        )
        return 1

    with open(RESULTS_PATH, "r", encoding="utf-8") as f:
        res: dict[str, Any] = json.load(f)

    summary = res.get("summary", {})
    categories = res.get("categories", {})
    wg_rows = res.get("worldgen", [])
    selftest = res.get("paper_selftest")

    category_entries: list[dict[str, Any]] = []
    for cat_name in sorted(categories.keys()):
        c = categories[cat_name]
        pct = float(c.get("match_pct", 0.0))
        tot = int(c.get("checks_total", 0))
        category_entries.append({
            "category": cat_name,
            "status": _status_from_pct(pct, tot),
            "exact_match_pct": round(pct, 2),
            "checks_passed": int(c.get("checks_passed", 0)),
            "checks_failed": int(c.get("checks_failed", 0)),
            "checks_total": tot,
            "scenarios_passed": int(c.get("scenarios_passed", 0)),
            "scenarios_total": int(c.get("scenarios_total", 0)),
        })

    # Worldgen summary per dimension
    wg_by_dim: dict[str, list[dict[str, Any]]] = {}
    for row in wg_rows:
        dim = str(row.get("dimension", "unknown"))
        wg_by_dim.setdefault(dim, []).append(row)

    worldgen_summary: dict[str, Any] = {}
    for dim, rows in sorted(wg_by_dim.items()):
        n = len(rows)
        worldgen_summary[dim] = {
            "seeds_tested": n,
            "avg_block_state_match_pct": round(sum(float(r.get("block_state_match_pct", 0.0)) for r in rows) / n, 3),
            "avg_biome_match_pct": round(sum(float(r.get("biome_match_pct", 0.0)) for r in rows) / n, 3),
            "avg_heightmap_match_pct": round(sum(float(r.get("heightmap_match_pct", 0.0)) for r in rows) / n, 3),
            "avg_heightmap_mae_blocks": round(sum(float(r.get("heightmap_mae_blocks", 0.0)) for r in rows) / n, 3),
            "per_seed": rows,
        }

    matrix = {
        "schema_version": 2,
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "source_results": "parity/results.json",
        "oracle_reference": f"PaperMC {res.get('paper_version', '1.21.8')}",
        "paper_jar_sha256": res.get("paper_jar_sha256", ""),
        "protocol_version": 772,
        "legacy_diff_verified_retired": True,
        "paper_selftest": selftest,
        "overall": {
            "exact_match_pct": summary.get("overall_match_pct", 0.0),
            "checks_passed": summary.get("checks_passed", 0),
            "checks_failed": summary.get("checks_failed", 0),
            "checks_total": summary.get("checks_total", 0),
            "hand_written_match_pct": summary.get("hand_written_match_pct", 0.0),
            "hand_written_checks_passed": summary.get("hand_written_checks_passed", 0),
            "hand_written_checks_total": summary.get("hand_written_checks_total", 0),
            "generated_match_pct": summary.get("generated_match_pct", 0.0),
            "generated_checks_passed": summary.get("generated_checks_passed", 0),
            "generated_checks_total": summary.get("generated_checks_total", 0),
            "scenarios_passed": summary.get("scenarios_passed", 0),
            "scenarios_total": summary.get("scenarios_total", 0),
        },
        "categories": category_entries,
        "worldgen": worldgen_summary,
        "unsupported_commands": res.get("unsupported_commands", []),
    }

    os.makedirs(os.path.dirname(OUT_PATH), exist_ok=True)
    with open(OUT_PATH, "w", encoding="utf-8") as f:
        json.dump(matrix, f, indent=2)

    print(
        f"Parity Matrix updated -> {OUT_PATH}\n"
        f"  Overall Exact Match: {matrix['overall']['exact_match_pct']:.2f}% "
        f"({matrix['overall']['checks_passed']}/{matrix['overall']['checks_total']} checks)\n"
        f"  Hand-Written:        {matrix['overall']['hand_written_match_pct']:.2f}% "
        f"({matrix['overall']['hand_written_checks_passed']}/{matrix['overall']['hand_written_checks_total']})\n"
        f"  Registry-Generated:  {matrix['overall']['generated_match_pct']:.2f}% "
        f"({matrix['overall']['generated_checks_passed']}/{matrix['overall']['generated_checks_total']})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(build_matrix())
