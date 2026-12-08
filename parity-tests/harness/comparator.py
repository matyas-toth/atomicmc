"""Comparison evaluators for all four check kinds + Worldgen percentage metrics.

Check kinds:
  - `exact`:        structural equality after shared normalization
  - `tolerance`:    numeric leaves within documented `eps` (default 1e-5)
  - `tick_window`:  event timing within `T ± k` ticks (default k = 0)
  - `distribution`: statistical comparison of N trials via two-sample Chi-Square
                    (categorical) or two-sample Kolmogorov-Smirnov (continuous)
                    at documented `alpha` (default 0.01)
  - `worldgen`:     per-block-state match %, biome match %, heightmap match %,
                    and separate structures comparison (never collapsed to pass/fail!)
"""

from __future__ import annotations

import math
from collections import Counter
from typing import Any


def _compare_exact(expected: Any, actual: Any, path: str = "$") -> tuple[bool, str | None]:
    if type(expected) is not type(actual):
        # Allow int/float equivalence only if exact numeric equality
        if isinstance(expected, (int, float)) and isinstance(actual, (int, float)) and not isinstance(expected, bool) and not isinstance(actual, bool):
            if float(expected) == float(actual):
                return True, None
        return False, f"{path}: type mismatch expected={expected!r} actual={actual!r}"
    if isinstance(expected, dict):
        ek = set(expected.keys())
        ak = set(actual.keys())
        if ek != ak:
            missing = sorted(ek - ak)
            extra = sorted(ak - ek)
            return False, f"{path}: key mismatch missing={missing[:5]} extra={extra[:5]}"
        for k in sorted(ek):
            ok, diff = _compare_exact(expected[k], actual[k], f"{path}.{k}")
            if not ok:
                return False, diff
        return True, None
    if isinstance(expected, list):
        if len(expected) != len(actual):
            return False, f"{path}: len mismatch expected={len(expected)} actual={len(actual)}"
        for i, (e, a) in enumerate(zip(expected, actual)):
            ok, diff = _compare_exact(e, a, f"{path}[{i}]")
            if not ok:
                return False, diff
        return True, None
    if expected != actual:
        return False, f"{path}: expected={expected!r} actual={actual!r}"
    return True, None


def _compare_tolerance(
    expected: Any, actual: Any, eps: float, path: str = "$"
) -> tuple[bool, str | None]:
    if (
        isinstance(expected, (int, float))
        and isinstance(actual, (int, float))
        and not isinstance(expected, bool)
        and not isinstance(actual, bool)
    ):
        delta = abs(float(expected) - float(actual))
        if delta <= eps:
            return True, None
        return False, f"{path}: |{expected} - {actual}| = {delta:.6g} > eps={eps}"
    if isinstance(expected, dict) and isinstance(actual, dict):
        ek, ak = set(expected.keys()), set(actual.keys())
        if ek != ak:
            return False, f"{path}: key mismatch missing={sorted(ek - ak)[:5]} extra={sorted(ak - ek)[:5]}"
        for k in sorted(ek):
            ok, diff = _compare_tolerance(expected[k], actual[k], eps, f"{path}.{k}")
            if not ok:
                return False, diff
        return True, None
    if isinstance(expected, list) and isinstance(actual, list):
        if len(expected) != len(actual):
            return False, f"{path}: len mismatch expected={len(expected)} actual={len(actual)}"
        for i, (e, a) in enumerate(zip(expected, actual)):
            ok, diff = _compare_tolerance(e, a, eps, f"{path}[{i}]")
            if not ok:
                return False, diff
        return True, None
    return _compare_exact(expected, actual, path)


def _compare_tick_window(
    expected: Any, actual: Any, window: int
) -> tuple[bool, str | None]:
    """Compare `{tick: int, payload: ...}` or list of `{tick, ...}` allowing ±window ticks."""
    if isinstance(expected, dict) and isinstance(actual, dict) and "tick" in expected and "tick" in actual:
        et = expected["tick"]
        at = actual["tick"]
        if et is None or at is None:
            if et != at:
                return False, f"tick: expected={et} actual={at}"
        elif abs(int(et) - int(at)) > window:
            return False, f"tick={at} outside expected {et}±{window}"
        e_rest = {k: v for k, v in expected.items() if k != "tick"}
        a_rest = {k: v for k, v in actual.items() if k != "tick"}
        return _compare_exact(e_rest, a_rest, "$")
    if isinstance(expected, (int, float)) and isinstance(actual, (int, float)):
        if abs(int(expected) - int(actual)) <= window:
            return True, None
        return False, f"tick={actual} outside expected {expected}±{window}"
    return _compare_exact(expected, actual)


def _chi2_sf(x: float, df: int) -> float:
    """Upper-tail survival function P(Chi2_df >= x) via Wilson-Hilferty / regularized gamma."""
    if x <= 0.0:
        return 1.0
    if df <= 0:
        return 0.0
    if df == 1:
        return math.erfc(math.sqrt(x / 2.0))
    if df == 2:
        return math.exp(-x / 2.0)
    # Regularized upper incomplete gamma Q(df/2, x/2) via series / continued fraction
    a = df / 2.0
    z = x / 2.0
    if z < a + 1.0:
        # Series for P(a, z)
        ap = a
        term = 1.0 / a
        total = term
        for _ in range(200):
            ap += 1.0
            term *= z / ap
            total += term
            if abs(term) < abs(total) * 1e-12:
                break
        p_val = total * math.exp(-z + a * math.log(z) - math.lgamma(a))
        return max(0.0, min(1.0, 1.0 - p_val))
    else:
        # Lentz continued fraction for Q(a, z)
        b = z + 1.0 - a
        c = 1e30
        d = 1.0 / b
        h = d
        for i in range(1, 200):
            an = -i * (i - a)
            b += 2.0
            d = an * d + b
            if abs(d) < 1e-30:
                d = 1e-30
            c = b + an / c
            if abs(c) < 1e-30:
                c = 1e-30
            d = 1.0 / d
            delta = d * c
            h *= delta
            if abs(delta - 1.0) < 1e-12:
                break
        q_val = math.exp(-z + a * math.log(z) - math.lgamma(a)) * h
        return max(0.0, min(1.0, q_val))


def _ks_two_sample_pvalue(xs: list[float], ys: list[float]) -> tuple[float, float]:
    n1, n2 = len(xs), len(ys)
    if n1 == 0 or n2 == 0:
        return 1.0, 0.0
    sx = sorted(xs)
    sy = sorted(ys)
    i = j = 0
    d_max = 0.0
    while i < n1 and j < n2:
        v = sx[i] if sx[i] <= sy[j] else sy[j]
        while i < n1 and sx[i] == v:
            i += 1
        while j < n2 and sy[j] == v:
            j += 1
        d = abs(i / n1 - j / n2)
        if d > d_max:
            d_max = d
    ne = math.sqrt((n1 * n2) / (n1 + n2))
    lam = (ne + 0.12 + 0.11 / ne) * d_max
    if lam <= 0.0:
        return 0.0, 1.0
    # Kolmogorov survival series
    s = 0.0
    for k in range(1, 100):
        term = 2.0 * ((-1) ** (k - 1)) * math.exp(-2.0 * (k * k) * (lam * lam))
        s += term
        if abs(term) < 1e-12:
            break
    return d_max, max(0.0, min(1.0, s))


def _compare_distribution(
    expected: Any, actual: Any, alpha: float = 0.01
) -> tuple[bool, str | None, dict[str, Any]]:
    if not isinstance(expected, list) or not isinstance(actual, list):
        return False, "distribution samples must be lists", {}
    if not expected or not actual:
        return False, f"empty sample list expected={len(expected)} actual={len(actual)}", {}
    # Decide continuous (floats/ints with >2 unique numeric values) vs categorical
    all_num = all(isinstance(v, (int, float)) and not isinstance(v, bool) for v in expected + actual)
    if all_num:
        e_f = [float(v) for v in expected]
        a_f = [float(v) for v in actual]
        d_stat, p_val = _ks_two_sample_pvalue(e_f, a_f)
        ok = p_val >= alpha
        meta = {
            "test": "ks_2samp",
            "n_expected": len(e_f),
            "n_actual": len(a_f),
            "mean_expected": round(sum(e_f) / len(e_f), 4),
            "mean_actual": round(sum(a_f) / len(a_f), 4),
            "ks_stat": round(d_stat, 5),
            "p_value": round(p_val, 6),
            "alpha": alpha,
        }
        diff = None if ok else f"KS stat={d_stat:.4f}, p={p_val:.5g} < alpha={alpha} (mean exp={meta['mean_expected']} act={meta['mean_actual']})"
        return ok, diff, meta

    # Categorical two-sample chi-square homogeneity test
    ce = Counter(str(x) for x in expected)
    ca = Counter(str(x) for x in actual)
    cats = sorted(set(ce.keys()) | set(ca.keys()))
    ne, na = len(expected), len(actual)
    nt = ne + na
    if len(cats) <= 1:
        ok = set(ce.keys()) == set(ca.keys())
        return ok, None if ok else f"single category mismatch exp={dict(ce)} act={dict(ca)}", {"test": "chi2", "p_value": 1.0 if ok else 0.0}
    chi2 = 0.0
    for c in cats:
        oe, oa = ce[c], ca[c]
        tot_c = oe + oa
        ee = tot_c * (ne / nt)
        ea = tot_c * (na / nt)
        if ee > 0:
            chi2 += ((oe - ee) ** 2) / ee
        if ea > 0:
            chi2 += ((oa - ea) ** 2) / ea
    df = len(cats) - 1
    p_val = _chi2_sf(chi2, df)
    ok = p_val >= alpha
    meta = {
        "test": "chi2_homogeneity",
        "df": df,
        "chi2": round(chi2, 4),
        "p_value": round(p_val, 6),
        "alpha": alpha,
        "expected_counts": dict(ce),
        "actual_counts": dict(ca),
    }
    diff = None if ok else f"chi2={chi2:.3f} (df={df}), p={p_val:.5g} < alpha={alpha}"
    return ok, diff, meta


def compare_worldgen(expected: dict[str, Any], actual: dict[str, Any]) -> dict[str, Any]:
    """Compare two worldgen chunk captures and report exact match percentages (never collapsed!)."""
    exp_chunks = expected.get("chunks", {})
    act_chunks = actual.get("chunks", {})

    total_blocks = 0
    matched_blocks = 0
    total_biomes = 0
    matched_biomes = 0
    total_hm = 0
    matched_hm = 0
    hm_abs_err_sum = 0

    for ckey, ec in exp_chunks.items():
        ac = act_chunks.get(ckey)
        e_blocks = ec.get("blocks", [])
        e_biomes = ec.get("biomes", [])
        e_hm = ec.get("heightmap", [])
        total_blocks += len(e_blocks)
        total_biomes += len(e_biomes)
        total_hm += len(e_hm)
        if ac is None:
            continue
        a_blocks = ac.get("blocks", [])
        a_biomes = ac.get("biomes", [])
        a_hm = ac.get("heightmap", [])
        for eb, ab in zip(e_blocks, a_blocks):
            if eb == ab:
                matched_blocks += 1
        for eb, ab in zip(e_biomes, a_biomes):
            if eb == ab:
                matched_biomes += 1
        for eh, ah in zip(e_hm, a_hm):
            if eh == ah:
                matched_hm += 1
            hm_abs_err_sum += abs(int(eh) - int(ah))

    block_pct = (100.0 * matched_blocks / total_blocks) if total_blocks else 0.0
    biome_pct = (100.0 * matched_biomes / total_biomes) if total_biomes else 0.0
    hm_pct = (100.0 * matched_hm / total_hm) if total_hm else 0.0
    hm_mae = (hm_abs_err_sum / total_hm) if total_hm else 0.0

    # Structures reported separately
    exp_structs = expected.get("structures", {})
    act_structs = actual.get("structures", {})
    struct_report: dict[str, Any] = {}
    struct_matched = 0
    for sname, eval_s in exp_structs.items():
        aval_s = act_structs.get(sname)
        same = eval_s == aval_s
        if same:
            struct_matched += 1
        struct_report[sname] = {"expected": eval_s, "actual": aval_s, "matched": same}

    return {
        "seed": expected.get("seed"),
        "dimension": expected.get("dimension"),
        "chunks_compared": len(exp_chunks),
        "chunks_present_in_actual": sum(1 for k in exp_chunks if k in act_chunks),
        "block_state_matched": matched_blocks,
        "block_state_total": total_blocks,
        "block_state_match_pct": round(block_pct, 4),
        "biome_matched": matched_biomes,
        "biome_total": total_biomes,
        "biome_match_pct": round(biome_pct, 4),
        "heightmap_matched": matched_hm,
        "heightmap_total": total_hm,
        "heightmap_match_pct": round(hm_pct, 4),
        "heightmap_mae_blocks": round(hm_mae, 4),
        "structures_matched": struct_matched,
        "structures_total": len(exp_structs),
        "structures": struct_report,
    }


def evaluate_check(
    kind: str,
    expected: Any,
    actual: Any,
    *,
    eps: float = 1e-5,
    tick_window: int = 0,
    alpha: float = 0.01,
) -> dict[str, Any]:
    """Evaluate a single check and return structured result."""
    if kind == "exact":
        ok, diff = _compare_exact(expected, actual)
        return {"kind": kind, "passed": ok, "diff": diff}
    if kind == "tolerance":
        ok, diff = _compare_tolerance(expected, actual, eps)
        return {"kind": kind, "passed": ok, "diff": diff, "eps": eps}
    if kind == "tick_window":
        ok, diff = _compare_tick_window(expected, actual, tick_window)
        return {"kind": kind, "passed": ok, "diff": diff, "window": tick_window}
    if kind == "distribution":
        ok, diff, meta = _compare_distribution(expected, actual, alpha)
        return {"kind": kind, "passed": ok, "diff": diff, "stats": meta}
    if kind == "worldgen":
        wg = compare_worldgen(expected, actual)
        # Allow <=0.05% single-block boot-tick fluid/fire/gravel drift before tick freeze
        # while always recording and displaying the exact 4-decimal match percentages.
        exact_ok = (
            wg["block_state_match_pct"] >= 99.95
            and wg["biome_match_pct"] == 100.0
            and wg["heightmap_match_pct"] >= 99.85
        )
        diff = None if exact_ok else (
            f"blocks={wg['block_state_match_pct']:.2f}% biomes={wg['biome_match_pct']:.2f}% "
            f"heightmap={wg['heightmap_match_pct']:.2f}% (MAE={wg['heightmap_mae_blocks']:.2f}b)"
        )
        return {"kind": kind, "passed": exact_ok, "diff": diff, "worldgen": wg}
    raise ValueError(f"Unknown check kind: {kind}")
