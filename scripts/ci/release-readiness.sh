#!/usr/bin/env bash
# Evaluate the seven release gates over real executable evidence.
#
# The gate is intentionally allowed to say UNVERIFIED. A signed production
# artifact or a Windows/macOS/Android runtime run cannot be inferred from a
# Linux source build, so those gates stay blocked until evidence exists.
#
# Usage:
#   scripts/ci/release-readiness.sh
#   scripts/ci/release-readiness.sh --evidence target/validation/evidence.json --no-run
#   scripts/ci/release-readiness.sh --platform-evidence platform-evidence.json
#
# Platform evidence shape (only actual runs belong here):
#   {"platforms": [
#     {"name": "linux", "build": "passed", "runtime": "passed", "evidence": "..."},
#     {"name": "windows", ...}, {"name": "macos", ...}, {"name": "android", ...}
#   ]}

set -uo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
cd "$root"

evidence="$root/target/validation/evidence.json"
report="$root/target/validation/release-readiness.json"
platform_evidence=""
run=1

while [ "$#" -gt 0 ]; do
  case "$1" in
    --evidence) evidence="${2:-}"; shift ;;
    --report) report="${2:-}"; shift ;;
    --platform-evidence) platform_evidence="${2:-}"; shift ;;
    --no-run) run=0 ;;
    -h|--help)
      sed -n '2,18p' "$0"
      exit 0
      ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done

if command -v python3 >/dev/null 2>&1; then py=python3; else py=python; fi

if [ "$run" = "1" ]; then
  bash "$here/test-all.sh" --evidence "$evidence"
  rc=$?
  if [ "$rc" -ne 0 ]; then
    printf '\nThe executable suite failed; readiness is evaluated from the recorded evidence.\n' >&2
  fi
fi

[ -s "$evidence" ] || {
  echo "no evidence at $evidence; run scripts/ci/test-all.sh first" >&2
  exit 2
}
if [ -n "$platform_evidence" ] && [ ! -s "$platform_evidence" ]; then
  echo "no platform evidence at $platform_evidence" >&2
  exit 2
fi

mkdir -p "$(dirname "$report")"
"$py" - "$evidence" "$report" "$root" "$platform_evidence" <<'PY'
import json
import os
import subprocess
import sys
from datetime import datetime, timezone

evidence_path, report_path, root, platform_path = sys.argv[1:5]
try:
    evidence = json.load(open(evidence_path, encoding="utf-8"))
except Exception as error:
    print(f"release-readiness: cannot read evidence: {error}", file=sys.stderr)
    raise SystemExit(2)
if evidence.get("schema") != "sarthi.validation.evidence/v1":
    print("release-readiness: evidence has an unknown schema", file=sys.stderr)
    raise SystemExit(2)

stages = {row.get("name"): row for row in evidence.get("stages") or []}

def stage_status(name):
    row = stages.get(name)
    if not row:
        return "unverified", f"{name}: no evidence"
    status = row.get("status")
    if status == "failed":
        return "failed", f"{name}: failed (exit {row.get('exitCode')})"
    if status == "skipped":
        return "unverified", f"{name}: skipped"
    if status != "passed":
        return "unverified", f"{name}: {status or 'unknown'}"
    return "passed", ""

def gate(name, required=(), notes=()):
    problems = []
    status = "passed"
    for item in required:
        value, reason = stage_status(item)
        if value == "failed":
            status = "failed"
            problems.append(reason)
        elif value != "passed" and status != "failed":
            status = "unverified"
            problems.append(reason)
    for note in notes:
        if note:
            if status == "passed":
                status = "unverified"
            problems.append(note)
    return {"name": name, "status": status, "blockers": problems}

# Gate 4 requires runtime evidence from every supported target. A source build
# on this host is not a Windows, macOS or Android runtime run.
platforms = []
if platform_path:
    try:
        raw = json.load(open(platform_path, encoding="utf-8"))
        platforms = raw.get("platforms") or []
    except Exception as error:
        print(f"release-readiness: cannot read platform evidence: {error}", file=sys.stderr)
        raise SystemExit(2)
by_platform = {row.get("name"): row for row in platforms if isinstance(row, dict)}
local_linux, _ = stage_status("e2e")
platform_blockers = []
for target in ("linux", "windows", "macos", "android"):
    row = by_platform.get(target)
    if not row:
        if target == "linux" and local_linux == "passed":
            platform_blockers.append("linux: runtime proven by local e2e; release build unverified")
        else:
            platform_blockers.append(f"{target}: no build/runtime evidence")
        continue
    for field in ("build", "runtime"):
        value = row.get(field)
        if value not in ("passed", "verified"):
            platform_blockers.append(f"{target}: {field} is {value or 'missing'}")
    if not row.get("evidence"):
        platform_blockers.append(f"{target}: evidence source is not named")

docs_problems = []
for relative in ("README.md", "docs/KNOWN-ISSUES.md", "docs/release/VERSIONING_STRATEGY.md"):
    if not os.path.isfile(os.path.join(root, relative)) or os.path.getsize(os.path.join(root, relative)) == 0:
        docs_problems.append(f"{relative}: missing or empty")
readme = open(os.path.join(root, "README.md"), encoding="utf-8", errors="replace").read()
if "## Install a release" not in readme:
    docs_problems.append("README.md: no installation section")
try:
    subprocess.run(
        ["bash", os.path.join(root, "scripts/ci/release-notes.sh"),
         evidence.get("application", {}).get("version", "")],
        cwd=root, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
except Exception:
    docs_problems.append("release notes: no notes for the current version")

perf_stages = ["performance"]
perf_notes = []
if "performance-baseline" in stages:
    perf_stages.append("performance-baseline")
else:
    perf_notes.append(
        "performance-gate records measurements but no baseline-threshold evidence was supplied"
    )

distribution_stages = [
    "version-matrix", "release-contract", "release-metadata",
    "release-gate-fixtures", "artifact-gate-fixtures",
    "linux-metadata", "deb-assets",
    "packaging-macos", "packaging-windows",
]
distribution_notes = []
if "release-signing" in stages:
    distribution_stages.append("release-signing")
else:
    distribution_notes.append(
        "no signed release bundle was supplied; signing and publication are unverified"
    )

gates = [
    gate("Gate 1 — Functional correctness", ["rust-tests", "frontend", "e2e"]),
    gate("Gate 2 — Security", ["security", "rust-clippy", "dependency-audit"]),
    gate("Gate 3 — Performance", perf_stages, perf_notes),
    gate("Gate 4 — Compatibility", ["e2e"], platform_blockers),
    gate("Gate 5 — Data integrity", ["rust-tests", "e2e"]),
    gate("Gate 6 — Distribution", distribution_stages, distribution_notes),
    gate("Gate 7 — Documentation", ["release-metadata"], docs_problems),
]

overall = "PASS" if all(item["status"] == "passed" for item in gates) else "BLOCKED"
payload = {
    "schema": "sarthi.release-readiness/v1",
    "generatedAt": datetime.now(timezone.utc).isoformat(),
    "evidence": evidence_path,
    "platformEvidence": platform_path or None,
    "repository": evidence.get("repository"),
    "application": evidence.get("application"),
    "overall": overall,
    "gates": gates,
    "blockers": [f"{item['name']}: {reason}" for item in gates for reason in item["blockers"]],
}
with open(report_path, "w", encoding="utf-8") as handle:
    json.dump(payload, handle, indent=2)
    handle.write("\n")

print("\nRELEASE READINESS")
for item in gates:
    print(f"  {item['status'].upper():10} {item['name']}")
    for reason in item["blockers"]:
        print(f"             - {reason}")
print(f"\nOverall: {overall}")
print(f"Report: {report_path}")
raise SystemExit(0 if overall == "PASS" else 1)
PY
