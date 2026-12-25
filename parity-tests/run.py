#!/usr/bin/env python3
"""Parity Oracle CLI Runner for AtomicMC vs PaperMC 1.21.8 (Protocol 772).

Usage:
  Record Paper 1.21.8 goldens:
    python parity-tests/run.py --target paper --record --jobs 4

  Mandatory Oracle Self-Test (Paper vs Paper, must be 100% clean):
    python parity-tests/run.py --target paper --compare --jobs 4

  Full AtomicMC comparison against Paper goldens (writes parity/results.json & parity/REPORT.md):
    python parity-tests/run.py --target atomic --compare --jobs 4

  Filter subset with glob:
    python parity-tests/run.py --target atomic --compare --filter "combat/*" --jobs 2
"""

from __future__ import annotations

import argparse
import concurrent.futures
import faulthandler
import fnmatch
import json
import os
import sys
import time
import traceback
from collections import defaultdict
from typing import Any

# Ensure parity-tests/ is on sys.path
SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
if SCRIPT_DIR not in sys.path:
    sys.path.insert(0, SCRIPT_DIR)

ROOT_OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")

from harness.comparator import evaluate_check
from harness.dsl import Scenario, ScenarioContext
from harness.golden import (
    GoldenIntegrityError,
    load_and_verify_golden,
    save_golden,
    write_manifest,
)
from harness.mc_protocol import ProtocolClient
from harness.report import PARITY_DIR, build_report_data, write_reports
from harness.servers import ManagedServer, PAPER_VERSION, get_paper_jar_sha256


def load_all_scenarios(include_generated: bool = True) -> list[Scenario]:
    from scenarios import get_handwritten_scenarios

    all_sc = list(get_handwritten_scenarios())
    if include_generated:
        from generators.registry_gen import get_generated_scenarios

        all_sc.extend(get_generated_scenarios())
    return all_sc


def matches_filter(sc: Scenario, pattern: str | None) -> bool:
    """Glob match on id, category or category/id; commas separate alternatives."""
    if not pattern:
        return True
    if "," in pattern:
        return any(matches_filter(sc, p.strip()) for p in pattern.split(",") if p.strip())
    full = f"{sc.category}/{sc.id}"
    return (
        fnmatch.fnmatch(sc.id, pattern)
        or fnmatch.fnmatch(full, pattern)
        or fnmatch.fnmatch(sc.category, pattern)
    )


def _run_scenario_on_server(
    sc: Scenario,
    srv: ManagedServer,
    bot: ProtocolClient,
    bot2: ProtocolClient | None,
    origin: tuple[int, int, int],
) -> dict[str, Any]:
    ctx = ScenarioContext(srv, bot, bot2, origin, sc)
    t0 = time.monotonic()
    err: str | None = None
    try:
        if sc.level_type == "flat" and not sc.needs_fresh_server:
            ctx.setup_arena()
        elif sc.level_type == "flat" and sc.needs_fresh_server:
            ctx.setup_arena()
        sc.run_fn(ctx)
        # If scenario requires tick freeze/step control, record an explicit check so
        # targets lacking `/tick freeze` or `/tick step` fail honestly!
        if sc.use_tick_freeze and not sc.generated:
            ctx.record_check("tick_freeze_supported", ctx.tick_freeze_worked, kind="exact")
            if not ctx.tick_freeze_worked and "paper" in str(srv.target):
                raise RuntimeError("Paper never confirmed the freeze: nothing measured here can be trusted")
    except Exception as exc:
        time.sleep(0.2)
        said = [x for x in list(srv._lines)[-60:] if "panicked" in x or "ERROR" in x or x.startswith(("called ", "index ", "attempt ")) or "crates" in x]
        err = f"{type(exc).__name__}: {exc}" + (" | " + " / ".join(said[-3:])[:600] if said else "")
    elapsed = round(time.monotonic() - t0, 3)
    return {
        "scenario_id": sc.id,
        "category": sc.category,
        "generated": sc.generated,
        "scenario_hash": sc.definition_hash(),
        "checks": ctx.checks,
        "unsupported_commands": sorted(set(ctx.unsupported_commands)),
        "elapsed_s": elapsed,
        "error": err,
    }


def _watched(worker: str, sc: Scenario, *args: Any) -> dict[str, Any]:
    """Run a scenario; one that takes minutes leaves behind where it hangs."""
    with open(os.path.join(ROOT_OUT, f"hang_{worker}.txt"), "w", encoding="utf8") as trace:
        trace.write(sc.id + chr(10))
        trace.flush()
        faulthandler.dump_traceback_later(240, file=trace)
        try:
            return _run_scenario_on_server(sc, *args)
        finally:
            faulthandler.cancel_dump_traceback_later()


def _worker_run_batch(
    worker_id: int,
    target: str,
    port: int,
    scenarios: list[Scenario],
    seed: int,
    level_type: str,
    difficulty: str,
) -> list[dict[str, Any]]:
    """Run a batch of scenarios inside a dedicated fresh server instance."""
    results: list[dict[str, Any]] = []
    srv = ManagedServer(
        target=target,
        port=port,
        seed=seed,
        level_type=level_type,
        difficulty=difficulty,
    )
    bot: ProtocolClient | None = None
    bot2: ProtocolClient | None = None
    try:
        srv.start(timeout=240.0)
        vhost = f"w{worker_id}.parity.local"
        srv.tenant_host = vhost
        for attempt in range(4):
            try:
                bot = ProtocolClient.connect("127.0.0.1", port, username="OracleA", virtual_host=vhost, view_distance=4)
                break
            except (OSError, TimeoutError, EOFError):
                # A server that has just started may still be too busy to let anyone in.
                if attempt == 3:
                    raise
                time.sleep(3.0)

        for idx, sc in enumerate(scenarios):
            # Fixed canonical sky arena origin (160, 120, 0) cleared fresh in setup_arena()
            # so coordinates are 100% invariant to --jobs or scenario batch ordering!
            origin = (160, 120, 0) if level_type == "flat" else (0, 100, 0)
            # Reconnect if previous scenario closed/restarted the connection
            if bot._closed:
                bot = ProtocolClient.connect("127.0.0.1", port, username="OracleA", virtual_host=vhost, view_distance=4)
            # Connect bot2 strictly on demand so idle KeepAlive timeouts never happen!
            sc_bot2: ProtocolClient | None = None
            if sc.needs_second_bot:
                sc_bot2 = ProtocolClient.connect("127.0.0.1", port, username="OracleB", virtual_host=vhost, view_distance=4)

            try:
                res = _watched(f"{target}_{worker_id}", sc, srv, bot, sc_bot2, origin)
            finally:
                if sc_bot2 is not None:
                    sc_bot2.close()

            # If a transient socket abort occurred, reconnect once and retry cleanly
            if res["error"] and ("Connection" in res["error"] or "EOF" in res["error"] or "WinError" in res["error"]):
                try:
                    bot.close()
                except Exception:
                    pass
                try:
                    bot = ProtocolClient.connect("127.0.0.1", port, username="OracleA", virtual_host=vhost, view_distance=4)
                    sc_bot2_retry = (
                        ProtocolClient.connect("127.0.0.1", port, username="OracleB", virtual_host=vhost, view_distance=4)
                        if sc.needs_second_bot
                        else None
                    )
                    try:
                        res = _run_scenario_on_server(sc, srv, bot, sc_bot2_retry, origin)
                    finally:
                        if sc_bot2_retry is not None:
                            sc_bot2_retry.close()
                except Exception:
                    pass

            results.append(res)
    except Exception as exc:
        tb = traceback.format_exc(limit=3)
        for sc in scenarios:
            if not any(r["scenario_id"] == sc.id for r in results):
                results.append({
                    "scenario_id": sc.id,
                    "category": sc.category,
                    "generated": sc.generated,
                    "scenario_hash": sc.definition_hash(),
                    "checks": {},
                    "unsupported_commands": [],
                    "elapsed_s": 0.0,
                    "error": f"WorkerBootError: {exc}\n{tb}",
                })
    finally:
        if bot2 is not None:
            bot2.close()
        if bot is not None:
            bot.close()
        srv.cleanup()
    return results


def _run_fresh_scenario_group(
    worker_id: int,
    target: str,
    port: int,
    scenarios: list[Scenario],
) -> list[dict[str, Any]]:
    """Run scenarios that require their own fresh server (worldgen seeds or persistence restarts)."""
    first = scenarios[0]
    return _worker_run_batch(
        worker_id=worker_id,
        target=target,
        port=port,
        scenarios=scenarios,
        seed=first.seed,
        level_type=first.level_type,
        difficulty=first.difficulty,
    )


def _process_entry(
    kind: str, uid: int, target: str, port: int, scenario_ids: list[str]
) -> list[dict[str, Any]]:
    """Worker-process entry: scenarios hold closures, so they are reloaded by id. One
    process per server keeps bots' packet decoding off a shared GIL."""
    by_id = {s.id: s for s in load_all_scenarios()}
    batch = [by_id[i] for i in scenario_ids]
    if kind == "fresh":
        return _run_fresh_scenario_group(uid, target, port, batch)
    return _worker_run_batch(uid, target, port, batch, 42424242, "flat", "normal")


def execute_scenarios(
    target: str, scenarios: list[Scenario], jobs: int, base_port: int = 26200
) -> list[dict[str, Any]]:
    """Schedule scenarios across `--jobs N` parallel fresh server workers."""
    # Group dedicated fresh-server scenarios:
    # - worldgen scenarios with the same (seed, level_type) share 1 fresh server (saves 10x boot time!)
    # - persistence scenarios each get their own dedicated fresh server
    fresh_groups: list[list[Scenario]] = []
    wg_by_seed: dict[tuple[int, str], list[Scenario]] = defaultdict(list)
    shared_flat: list[Scenario] = []

    for sc in scenarios:
        if sc.needs_fresh_server:
            if sc.category == "worldgen":
                wg_by_seed[(sc.seed, sc.level_type)].append(sc)
            else:
                fresh_groups.append([sc])
        else:
            shared_flat.append(sc)

    for key in sorted(wg_by_seed.keys()):
        fresh_groups.append(wg_by_seed[key])

    # Partition shared_flat into `jobs` balanced buckets (keeping needs_second_bot together)
    work_units: list[tuple[str, list[Scenario]]] = []
    for fg in fresh_groups:
        work_units.append(("fresh", fg))

    if shared_flat:
        n_buckets = max(1, min(jobs, len(shared_flat)))
        buckets: list[list[Scenario]] = [[] for _ in range(n_buckets)]
        for i, sc in enumerate(shared_flat):
            buckets[i % n_buckets].append(sc)
        for b in buckets:
            if b:
                work_units.append(("flat", b))

    all_results: list[dict[str, Any]] = []
    t0 = time.monotonic()
    total_sc = len(scenarios)
    done_sc = 0

    with concurrent.futures.ProcessPoolExecutor(max_workers=max(1, jobs)) as pool:
        futs = {}
        for uid, (kind, batch) in enumerate(work_units):
            port = base_port + uid * 2
            fut = pool.submit(_process_entry, kind, uid, target, port, [sc.id for sc in batch])
            futs[fut] = (uid, len(batch))

        for fut in concurrent.futures.as_completed(futs):
            uid, bsz = futs[fut]
            res_list = fut.result()
            all_results.extend(res_list)
            done_sc += len(res_list)
            errs = sum(1 for r in res_list if r.get("error"))
            print(
                f"  [{target}] worker {uid:02d} finished {len(res_list)} scenarios "
                f"(errors={errs}) | progress {done_sc}/{total_sc} ({time.monotonic() - t0:.1f}s)",
                flush=True,
            )

    # Restore deterministic scenario order
    order_map = {sc.id: i for i, sc in enumerate(scenarios)}
    all_results.sort(key=lambda r: order_map.get(r["scenario_id"], 999999))
    return all_results


def main() -> int:
    ap = argparse.ArgumentParser(description="AtomicMC vs PaperMC 1.21.8 Parity Oracle Runner")
    ap.add_argument("--target", required=True, choices=["paper", "atomic"], help="Server target to run")
    mode_grp = ap.add_mutually_exclusive_group(required=True)
    mode_grp.add_argument("--record", action="store_true", help="Record golden outputs (Paper only)")
    mode_grp.add_argument("--compare", action="store_true", help="Compare target outputs against Paper goldens")
    ap.add_argument("--filter", default=None, help="Glob filter on scenario id or category/id")
    ap.add_argument("--jobs", type=int, default=4, help="Parallel server workers (default: 4)")
    ap.add_argument("--no-generated", action="store_true", help="Run only hand-written scenarios")
    ap.add_argument("--base-port", type=int, default=26200, help="Starting TCP port for parallel workers")
    args = ap.parse_args()

    if args.record and args.target != "paper":
        print("ERROR: --record is ONLY permitted with --target paper (goldens must come from the reference server).", file=sys.stderr)
        return 2

    paper_sha = get_paper_jar_sha256()
    scenarios = [s for s in load_all_scenarios(include_generated=not args.no_generated) if matches_filter(s, args.filter)]
    if not scenarios:
        print(f"No scenarios matched filter={args.filter!r}", file=sys.stderr)
        return 2

    hand_n = sum(1 for s in scenarios if not s.generated)
    gen_n = sum(1 for s in scenarios if s.generated)
    print(
        f"Parity Oracle | target={args.target} | mode={'record' if args.record else 'compare'} "
        f"| scenarios={len(scenarios)} ({hand_n} hand-written, {gen_n} generated batches) "
        f"| jobs={args.jobs} | paper_sha={paper_sha[:12]}",
        flush=True,
    )

    # In --compare mode, verify ALL required goldens upfront before launching servers
    goldens: dict[str, dict[str, Any]] = {}
    if args.compare:
        for sc in scenarios:
            try:
                goldens[sc.id] = load_and_verify_golden(
                    sc.category, sc.id, sc.definition_hash(), expected_paper_jar_sha256=paper_sha
                )
            except GoldenIntegrityError as e:
                print(f"GOLDEN INTEGRITY ERROR: {e}", file=sys.stderr)
                return 3

    raw_results = execute_scenarios(args.target, scenarios, jobs=args.jobs, base_port=args.base_port)

    if args.record:
        total_checks = 0
        rec_errors = 0
        for r in raw_results:
            if r["error"]:
                rec_errors += 1
                print(f"  RECORD ERROR [{r['scenario_id']}]: {r['error']}", file=sys.stderr)
                continue
            save_golden(
                category=r["category"],
                scenario_id=r["scenario_id"],
                scenario_hash=r["scenario_hash"],
                paper_version=PAPER_VERSION,
                paper_jar_sha256=paper_sha,
                checks=r["checks"],
            )
            total_checks += len(r["checks"])
        if not args.filter:
            write_manifest(PAPER_VERSION, paper_sha, len(raw_results) - rec_errors, total_checks)
        print(
            f"\nRecorded {len(raw_results) - rec_errors}/{len(raw_results)} scenarios "
            f"({total_checks} total checks) from PaperMC {PAPER_VERSION}."
        )
        return 1 if rec_errors > 0 else 0

    # Compare mode
    compared_scenarios: list[dict[str, Any]] = []
    for r in raw_results:
        sid = r["scenario_id"]
        g_checks = goldens[sid]["checks"]
        a_checks = r["checks"]

        if r["error"]:
            compared_scenarios.append({
                "scenario_id": sid,
                "category": r["category"],
                "generated": r["generated"],
                "passed": False,
                "checks": {},
                "unsupported_commands": r["unsupported_commands"],
                "error": r["error"],
            })
            continue

        check_evals: dict[str, Any] = {}
        all_ok = True
        for cname, g_entry in g_checks.items():
            kind = g_entry.get("kind", "exact")
            exp_val = g_entry.get("value")
            if cname not in a_checks:
                res_c = {
                    "kind": kind,
                    "passed": False,
                    "expected": exp_val,
                    "actual": "<MISSING_CHECK>",
                    "diff": "check not emitted by target",
                }
            else:
                act_val = a_checks[cname].get("value")
                res_c = evaluate_check(
                    kind,
                    exp_val,
                    act_val,
                    eps=float(g_entry.get("eps", 1e-5)),
                    tick_window=int(g_entry.get("tick_window", 0)),
                    alpha=float(g_entry.get("alpha", 0.01)),
                )
                res_c["expected"] = exp_val
                res_c["actual"] = act_val
            if not res_c["passed"]:
                all_ok = False
            check_evals[cname] = res_c

        compared_scenarios.append({
            "scenario_id": sid,
            "category": r["category"],
            "generated": r["generated"],
            "passed": all_ok,
            "checks": check_evals,
            "unsupported_commands": r["unsupported_commands"],
            "error": None,
        })

    # Full per-check dump for engineering triage (gitignored; not part of the published report).
    _dump_dir = os.path.join(os.path.dirname(os.path.abspath(__file__)), "out")
    os.makedirs(_dump_dir, exist_ok=True)
    _suffix = "" if not args.filter else "_" + "".join(ch if ch.isalnum() else "_" for ch in args.filter)[:60]
    with open(os.path.join(_dump_dir, f"last_{args.target}_compare{_suffix}.json"), "w", encoding="utf-8") as f:
        json.dump(compared_scenarios, f, indent=1, default=str)

    # Load Paper-vs-Paper selftest summary if available
    selftest_path = os.path.join(PARITY_DIR, "selftest_paper.json")
    selftest_summary = None
    if args.target == "atomic" and os.path.exists(selftest_path):
        with open(selftest_path, "r", encoding="utf-8") as f:
            st_data = json.load(f)
            selftest_summary = {
                "checks_passed": st_data["summary"]["checks_passed"],
                "checks_total": st_data["summary"]["checks_total"],
                "overall_match_pct": st_data["summary"]["overall_match_pct"],
                "clean": st_data["summary"]["checks_failed"] == 0,
            }

    report = build_report_data(
        target=args.target,
        paper_version=PAPER_VERSION,
        paper_jar_sha256=paper_sha,
        scenario_results=compared_scenarios,
        selftest_summary=selftest_summary,
    )

    s = report["summary"]
    print(
        f"\n=== PARITY COMPARISON ({args.target} vs PaperMC {PAPER_VERSION}) ===\n"
        f"  Scenarios:    {s['scenarios_passed']}/{s['scenarios_total']} passed\n"
        f"  All Checks:   {s['checks_passed']}/{s['checks_total']} passed ({s['overall_match_pct']:.2f}%)\n"
        f"  Hand-Written: {s['hand_written_checks_passed']}/{s['hand_written_checks_total']} ({s['hand_written_match_pct']:.2f}%)\n"
        f"  Generated:    {s['generated_checks_passed']}/{s['generated_checks_total']} ({s['generated_match_pct']:.2f}%)",
        flush=True,
    )
    for cat, d in sorted(report["categories"].items()):
        print(f"    - {cat:22s}: {d['checks_passed']:5d}/{d['checks_total']:5d} ({d['match_pct']:6.2f}%)", flush=True)

    if args.target == "paper":
        os.makedirs(PARITY_DIR, exist_ok=True)
        with open(selftest_path, "w", encoding="utf-8") as f:
            json.dump(report, f, indent=2)
        print(f"\nSaved Paper-vs-Paper oracle self-test -> {selftest_path}")
        if s["checks_failed"] > 0:
            print(f"\nFLAKY CHECKS DETECTED IN PAPER-VS-PAPER ({s['checks_failed']}):", file=sys.stderr)
            for m in report["top_50_mismatches"][:20]:
                print(f"  - {m['category']}/{m['scenario_id']}.{m['check']}: {m['diff']}", file=sys.stderr)
            return 1
        return 0
    else:
        if not args.filter:
            jp, mp = write_reports(report)
            print(f"\nSaved full comparison -> {jp}\nSaved markdown report -> {mp}")
        else:
            print(f"\nFiltered comparison complete (full parity/results.json not overwritten).")
        return 0


if __name__ == "__main__":
    raise SystemExit(main())
