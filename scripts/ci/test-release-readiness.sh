#!/usr/bin/env bash
# Regression tests for the release-readiness evaluator.
#
# The evaluator must not pass evidence it did not receive, must name the gate a
# failure belongs to, and must distinguish a verified platform from a missing
# one. These fixtures prove those decisions without running the slow suite.
#
# Usage: scripts/ci/test-release-readiness.sh

set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
tool="$here/release-readiness.sh"
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

if command -v python3 >/dev/null 2>&1; then py=python3; else py=python; fi

passed=0
failed=0
pass() { passed=$((passed + 1)); printf 'ok   %s\n' "$1"; }
die() { failed=$((failed + 1)); printf 'FAIL %s\n' "$1" >&2; }

fixture() { # path, passed/failed stage name (or empty), include platform evidence
  "$py" - "$1" "$root/app/Cargo.toml" "$2" "$3" "$tmp/platform.json" <<'PY'
import json, sys
from datetime import datetime, timezone

path, manifest, failed_stage, platforms, platform_path = sys.argv[1:6]
version = ""
for line in open(manifest, encoding="utf-8"):
    if line.startswith("version = "):
        version = line.split("=", 1)[1].strip().strip('"')
        break
names = [
    "rust-format", "rust-clippy", "rust-tests", "frontend", "e2e", "vscode",
    "security", "dependency-audit", "version-matrix", "release-contract", "release-metadata",
    "release-gate-fixtures", "artifact-gate-fixtures", "linux-metadata",
    "installer-deps", "deb-assets", "packaging-macos", "packaging-windows",
    "performance", "performance-baseline", "release-readiness-fixtures",
    "release-signing",
]
rows = []
for name in names:
    rows.append({
        "name": name,
        "status": "failed" if name == failed_stage else "passed",
        "seconds": 1,
        "exitCode": 1 if name == failed_stage else 0,
        "command": f"fixture {name}",
    })
payload = {
    "schema": "sarthi.validation.evidence/v1",
    "generatedAt": datetime.now(timezone.utc).isoformat(),
    "quick": False,
    "repository": {"root": "/fixture", "branch": "test", "revision": "0" * 40},
    "application": {"version": version},
    "environment": {"os": "fixture", "release": "0", "machine": "test", "python": "3"},
    "summary": {"passed": len(rows) - (1 if failed_stage else 0),
                "failed": 1 if failed_stage else 0, "skipped": 0},
    "stages": rows,
}
json.dump(payload, open(path, "w", encoding="utf-8"), indent=2)
if platforms == "yes":
    json.dump({"platforms": [
        {"name": name, "build": "passed", "runtime": "passed", "evidence": "fixture run"}
        for name in ("linux", "windows", "macos", "android")
    ]}, open(platform_path, "w", encoding="utf-8"), indent=2)
PY
}

complete="$tmp/complete.json"
fixture "$complete" "" yes
if bash "$tool" --no-run --evidence "$complete" --report "$tmp/pass.json" \
  --platform-evidence "$tmp/platform.json" >"$tmp/pass.out" 2>&1; then
  grep -q 'Overall: PASS' "$tmp/pass.out" && pass "complete evidence and all platform runs pass" ||
    die "the evaluator did not report PASS for complete evidence"
else
  die "the evaluator blocked complete evidence: $(tail -1 "$tmp/pass.out")"
fi

runtime_failed="$tmp/runtime-failed.json"
fixture "$runtime_failed" "e2e" yes
if bash "$tool" --no-run --evidence "$runtime_failed" --report "$tmp/fail.json" \
  --platform-evidence "$tmp/platform.json" >"$tmp/fail.out" 2>&1; then
  die "the evaluator passed failed e2e evidence"
else
  grep -q 'Gate 1.*' "$tmp/fail.out" && grep -q 'failed' "$tmp/fail.out" &&
    pass "a failed functional stage blocks Gate 1" ||
    die "the failure was not attributed to Gate 1"
fi

if bash "$tool" --no-run --evidence "$complete" --report "$tmp/no-platform.json" \
  >"$tmp/no-platform.out" 2>&1; then
  die "the evaluator passed without any platform evidence"
else
  grep -q 'Gate 4' "$tmp/no-platform.out" &&
    grep -q 'windows' "$tmp/no-platform.out" &&
    pass "missing Windows/macOS/Android evidence blocks Gate 4" ||
    die "missing platform evidence was not named"
fi

printf '{"platforms":[{"name":"linux","build":"passed","runtime":"passed","evidence":"x"}]}' \
  >"$tmp/partial-platform.json"
if bash "$tool" --no-run --evidence "$complete" --report "$tmp/partial.json" \
  --platform-evidence "$tmp/partial-platform.json" >"$tmp/partial.out" 2>&1; then
  die "the evaluator passed partial platform evidence"
else
  grep -q 'macos' "$tmp/partial.out" && grep -q 'android' "$tmp/partial.out" &&
    pass "partial platform evidence still blocks Gate 4" ||
    die "partial platform evidence did not name the missing targets"
fi

if bash "$tool" --no-run --evidence "$tmp/does-not-exist.json" >/dev/null 2>&1; then
  die "the evaluator accepted missing evidence"
else
  pass "missing evidence cannot pass"
fi

printf '\n%d passed, %d failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
