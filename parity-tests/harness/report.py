"""Report generator producing `parity/results.json` and `parity/REPORT.md`."""

from __future__ import annotations

import json
import os
from collections import Counter, defaultdict
from datetime import datetime, timezone
from typing import Any

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
PARITY_DIR = os.path.join(REPO_ROOT, "parity")


def build_report_data(
    target: str,
    paper_version: str,
    paper_jar_sha256: str,
    scenario_results: list[dict[str, Any]],
    selftest_summary: dict[str, Any] | None = None,
) -> dict[str, Any]:
    by_cat: dict[str, dict[str, Any]] = defaultdict(
        lambda: {
            "scenarios_total": 0,
            "scenarios_passed": 0,
            "checks_total": 0,
            "checks_passed": 0,
            "checks_failed": 0,
            "generated_checks_total": 0,
            "generated_checks_passed": 0,
        }
    )

    total_checks = 0
    passed_checks = 0
    failed_checks = 0
    hand_checks_total = 0
    hand_checks_passed = 0
    gen_checks_total = 0
    gen_checks_passed = 0

    worldgen_reports: list[dict[str, Any]] = []
    mismatches: list[dict[str, Any]] = []
    unsupported_counter: Counter[str] = Counter()

    for sr in scenario_results:
        cat = sr["category"]
        is_gen = bool(sr.get("generated", False))
        c = by_cat[cat]
        c["scenarios_total"] += 1
        if sr.get("passed"):
            c["scenarios_passed"] += 1

        for ucmd in sr.get("unsupported_commands", []):
            unsupported_counter[ucmd] += 1

        if sr.get("error"):
            total_checks += 1
            failed_checks += 1
            c["checks_total"] += 1
            c["checks_failed"] += 1
            if is_gen:
                gen_checks_total += 1
                c["generated_checks_total"] += 1
            else:
                hand_checks_total += 1
            mismatches.append({
                "category": cat,
                "scenario_id": sr["scenario_id"],
                "check": "<scenario_runtime_error>",
                "kind": "exact",
                "expected": "scenario completes cleanly",
                "actual": sr["error"],
                "diff": sr["error"],
                "repro": f"python parity-tests/run.py --target {target} --compare --filter {sr['scenario_id']}",
            })
            continue

        for cname, cres in sr.get("checks", {}).items():
            if cres.get("kind") == "worldgen" and "worldgen" in cres:
                worldgen_reports.append({
                    "scenario_id": sr["scenario_id"],
                    **cres["worldgen"],
                })

            total_checks += 1
            c["checks_total"] += 1
            if is_gen:
                gen_checks_total += 1
                c["generated_checks_total"] += 1
            else:
                hand_checks_total += 1

            if cres.get("passed"):
                passed_checks += 1
                c["checks_passed"] += 1
                if is_gen:
                    gen_checks_passed += 1
                    c["generated_checks_passed"] += 1
                else:
                    hand_checks_passed += 1
            else:
                failed_checks += 1
                c["checks_failed"] += 1
                mismatches.append({
                    "category": cat,
                    "scenario_id": sr["scenario_id"],
                    "check": cname,
                    "kind": cres.get("kind", "exact"),
                    "expected": _brief(cres.get("expected")),
                    "actual": _brief(cres.get("actual")),
                    "diff": cres.get("diff"),
                    "repro": f"python parity-tests/run.py --target {target} --compare --filter {sr['scenario_id']}",
                })

    categories_out: dict[str, Any] = {}
    for cat in sorted(by_cat.keys()):
        d = by_cat[cat]
        pct = (100.0 * d["checks_passed"] / d["checks_total"]) if d["checks_total"] else 0.0
        categories_out[cat] = {
            **d,
            "match_pct": round(pct, 2),
        }

    overall_pct = (100.0 * passed_checks / total_checks) if total_checks else 0.0
    hand_pct = (100.0 * hand_checks_passed / hand_checks_total) if hand_checks_total else 0.0
    gen_pct = (100.0 * gen_checks_passed / gen_checks_total) if gen_checks_total else 0.0

    # Spread top 50 mismatches across categories so every failing subsystem is represented!
    top50 = _select_top_50_mismatches(mismatches)

    return {
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "target": target,
        "reference_server": f"PaperMC {paper_version}",
        "paper_jar_sha256": paper_jar_sha256,
        "oracle_selftest": selftest_summary,
        "summary": {
            "scenarios_total": len(scenario_results),
            "scenarios_passed": sum(1 for s in scenario_results if s.get("passed")),
            "checks_total": total_checks,
            "checks_passed": passed_checks,
            "checks_failed": failed_checks,
            "overall_match_pct": round(overall_pct, 2),
            "hand_written_checks_total": hand_checks_total,
            "hand_written_checks_passed": hand_checks_passed,
            "hand_written_match_pct": round(hand_pct, 2),
            "generated_checks_total": gen_checks_total,
            "generated_checks_passed": gen_checks_passed,
            "generated_match_pct": round(gen_pct, 2),
        },
        "categories": categories_out,
        "worldgen": worldgen_reports,
        "unsupported_commands": dict(unsupported_counter.most_common()),
        "top_50_mismatches": top50,
        "all_scenarios": [
            {
                "scenario_id": sr["scenario_id"],
                "category": sr["category"],
                "generated": sr.get("generated", False),
                "passed": sr.get("passed", False),
                "checks_total": len(sr.get("checks", {})),
                "checks_passed": sum(1 for v in sr.get("checks", {}).values() if v.get("passed")),
                "error": sr.get("error"),
            }
            for sr in scenario_results
        ],
    }


def _brief(val: Any, max_len: int = 240) -> Any:
    s = json.dumps(val, sort_keys=True, ensure_ascii=True)
    if len(s) <= max_len:
        return val
    return s[: max_len - 3] + "..."


def _select_top_50_mismatches(mismatches: list[dict[str, Any]]) -> list[dict[str, Any]]:
    by_cat: dict[str, list[dict[str, Any]]] = defaultdict(list)
    for m in mismatches:
        by_cat[m["category"]].append(m)
    out: list[dict[str, Any]] = []
    cats = sorted(by_cat.keys())
    idx = 0
    while len(out) < 50 and cats:
        rem_cats = []
        for c in cats:
            if idx < len(by_cat[c]) and len(out) < 50:
                out.append(by_cat[c][idx])
                if idx + 1 < len(by_cat[c]):
                    rem_cats.append(c)
        cats = rem_cats
        idx += 1
    return out


def write_reports(report_data: dict[str, Any]) -> tuple[str, str]:
    os.makedirs(PARITY_DIR, exist_ok=True)
    json_path = os.path.join(PARITY_DIR, "results.json")
    md_path = os.path.join(PARITY_DIR, "REPORT.md")

    with open(json_path, "w", encoding="utf-8") as f:
        json.dump(report_data, f, indent=2)

    s = report_data["summary"]
    lines: list[str] = [
        "# AtomicMC vs PaperMC 1.21.8 Behavioral Parity Report",
        "",
        f"- **Generated:** `{report_data['generated_at']}`",
        f"- **Target:** `{report_data['target']}`",
        f"- **Reference Oracle:** `{report_data['reference_server']}` (`sha256:{report_data['paper_jar_sha256'][:16]}...`)",
    ]
    st = report_data.get("oracle_selftest")
    if st:
        lines.append(
            f"- **Oracle Self-Test (Paper vs Paper):** `{st.get('checks_passed')}/{st.get('checks_total')}` "
            f"(`{st.get('overall_match_pct')}%`, clean={st.get('clean')})"
        )
    lines.extend([
        "",
        "## Headline Summary",
        "",
        "| Metric | Passed | Failed | Total | Exact Match % |",
        "| --- | ---: | ---: | ---: | ---: |",
        f"| **Overall (All Checks)** | {s['checks_passed']} | {s['checks_failed']} | {s['checks_total']} | **{s['overall_match_pct']:.2f}%** |",
        f"| Hand-Written Scenarios ({s['scenarios_total']} total) | {s['hand_written_checks_passed']} | {s['hand_written_checks_total'] - s['hand_written_checks_passed']} | {s['hand_written_checks_total']} | **{s['hand_written_match_pct']:.2f}%** |",
        f"| Registry-Generated Checks | {s['generated_checks_passed']} | {s['generated_checks_total'] - s['generated_checks_passed']} | {s['generated_checks_total']} | **{s['generated_match_pct']:.2f}%** |",
        "",
        "## Per-Category Breakdown",
        "",
        "| Category | Scenarios (Pass/Total) | Checks Passed | Checks Failed | Total Checks | Match % |",
        "| --- | ---: | ---: | ---: | ---: | ---: |",
    ])
    for cat, d in sorted(report_data["categories"].items()):
        lines.append(
            f"| `{cat}` | {d['scenarios_passed']}/{d['scenarios_total']} | {d['checks_passed']} | {d['checks_failed']} | {d['checks_total']} | **{d['match_pct']:.2f}%** |"
        )

    lines.extend([
        "",
        "## World Generation Parity (Per Seed & Dimension)",
        "",
        "Worldgen is reported as exact percentages (never collapsed to pass/fail).",
        "",
        "| Seed | Dimension | Chunks | Block-State Match % | Biome Match % | Heightmap Match % | Heightmap MAE | Structures Matched |",
        "| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |",
    ])
    for wg in report_data.get("worldgen", []):
        lines.append(
            f"| `{wg['seed']}` | `{wg['dimension']}` | {wg['chunks_present_in_actual']}/{wg['chunks_compared']} | "
            f"**{wg['block_state_match_pct']:.2f}%** ({wg['block_state_matched']}/{wg['block_state_total']}) | "
            f"**{wg['biome_match_pct']:.2f}%** | "
            f"**{wg['heightmap_match_pct']:.2f}%** | {wg['heightmap_mae_blocks']:.2f}b | "
            f"{wg['structures_matched']}/{wg['structures_total']} |"
        )

    lines.extend([
        "",
        "## Unsupported Commands & Missing Oracle Capabilities",
        "",
        "Scenarios that depend on these commands fail honestly on AtomicMC (never skipped or worked around):",
        "",
    ])
    ucmds = report_data.get("unsupported_commands", {})
    if ucmds:
        lines.append("| Command / Feature | Scenarios Impacted |")
        lines.append("| --- | ---: |")
        for cmd, cnt in ucmds.items():
            lines.append(f"| `/{cmd}` | {cnt} |")
    else:
        lines.append("_None detected._")

    lines.extend([
        "",
        "## Top 50 Mismatches (Distributed Across Categories)",
        "",
    ])
    for i, m in enumerate(report_data.get("top_50_mismatches", []), 1):
        exp_s = json.dumps(m["expected"], ensure_ascii=True)
        act_s = json.dumps(m["actual"], ensure_ascii=True)
        lines.extend([
            f"### {i}. `{m['category']}` / `{m['scenario_id']}` -> `{m['check']}` (`{m['kind']}`)",
            f"- **Diff:** `{m['diff']}`",
            f"- **Expected (Paper 1.21.8):** `{exp_s[:280]}`",
            f"- **Actual ({report_data['target']}):** `{act_s[:280]}`",
            f"- **Repro:** `{m['repro']}`",
            "",
        ])

    with open(md_path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))

    return json_path, md_path
