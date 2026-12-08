"""Golden recording storage & cryptographic integrity verification.

Every golden file is recorded EXCLUSIVELY by running the reference PaperMC 1.21.8 jar
and stores:
  - `paper_version` & `paper_jar_sha256`
  - `scenario_sha256` (hash of the scenario definition so edits invalidate stale goldens)
  - `content_sha256`  (hash of the normalized recorded payload to reject manual tampering)
"""

from __future__ import annotations

import hashlib
import json
import os
from datetime import datetime, timezone
from typing import Any

PARITY_TESTS_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
GOLDEN_DIR = os.path.join(PARITY_TESTS_DIR, "golden")


def canonical_json_bytes(obj: Any) -> bytes:
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode("utf-8")


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        while True:
            chunk = f.read(1 << 20)
            if not chunk:
                break
            h.update(chunk)
    return h.hexdigest()


def scenario_definition_hash(scenario_dict: dict[str, Any]) -> str:
    return sha256_bytes(canonical_json_bytes(scenario_dict))


def golden_path_for(category: str, scenario_id: str) -> str:
    safe_id = scenario_id.replace("/", "__").replace("\\", "__")
    return os.path.join(GOLDEN_DIR, category, f"{safe_id}.json")


def save_golden(
    category: str,
    scenario_id: str,
    scenario_hash: str,
    paper_version: str,
    paper_jar_sha256: str,
    checks: dict[str, Any],
) -> str:
    path = golden_path_for(category, scenario_id)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    content_hash = sha256_bytes(canonical_json_bytes(checks))
    record = {
        "schema_version": 1,
        "scenario_id": scenario_id,
        "category": category,
        "recorded_at": datetime.now(timezone.utc).isoformat(),
        "paper_version": paper_version,
        "paper_jar_sha256": paper_jar_sha256,
        "scenario_sha256": scenario_hash,
        "content_sha256": content_hash,
        "checks": checks,
    }
    with open(path, "w", encoding="utf-8") as f:
        json.dump(record, f, indent=2, sort_keys=True)
    return path


class GoldenIntegrityError(RuntimeError):
    """Raised when a golden file is missing, tampered with, or out of sync with its scenario."""


def load_and_verify_golden(
    category: str,
    scenario_id: str,
    expected_scenario_hash: str,
    expected_paper_jar_sha256: str | None = None,
) -> dict[str, Any]:
    path = golden_path_for(category, scenario_id)
    if not os.path.exists(path):
        raise GoldenIntegrityError(f"Missing golden file for {scenario_id}: {path}")
    with open(path, "r", encoding="utf-8") as f:
        rec = json.load(f)

    # 1. Verify payload has not been hand-edited
    actual_content_hash = sha256_bytes(canonical_json_bytes(rec.get("checks", {})))
    if actual_content_hash != rec.get("content_sha256"):
        raise GoldenIntegrityError(
            f"Golden content hash mismatch for {scenario_id} (file tampered?): "
            f"stored={rec.get('content_sha256')} computed={actual_content_hash}"
        )

    # 2. Verify scenario definition matches golden
    if rec.get("scenario_sha256") != expected_scenario_hash:
        raise GoldenIntegrityError(
            f"Scenario definition changed since golden was recorded for {scenario_id}: "
            f"golden={rec.get('scenario_sha256')} current={expected_scenario_hash}. Re-record with --target paper --record."
        )

    # 3. Verify reference Paper jar hash if supplied
    if expected_paper_jar_sha256 and rec.get("paper_jar_sha256") != expected_paper_jar_sha256:
        raise GoldenIntegrityError(
            f"Reference Paper jar hash mismatch for {scenario_id}: "
            f"golden={rec.get('paper_jar_sha256')} current={expected_paper_jar_sha256}"
        )

    return rec


def write_manifest(
    paper_version: str,
    paper_jar_sha256: str,
    scenario_count: int,
    check_count: int,
) -> str:
    os.makedirs(GOLDEN_DIR, exist_ok=True)
    path = os.path.join(GOLDEN_DIR, "manifest.json")
    data = {
        "schema_version": 1,
        "recorded_at": datetime.now(timezone.utc).isoformat(),
        "paper_version": paper_version,
        "paper_jar_sha256": paper_jar_sha256,
        "scenarios_recorded": scenario_count,
        "checks_recorded": check_count,
    }
    with open(path, "w", encoding="utf-8") as f:
        json.dump(data, f, indent=2, sort_keys=True)
    return path
