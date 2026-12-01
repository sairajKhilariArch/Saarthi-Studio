#!/usr/bin/env bash
# Functional performance gate.
#
# Builds nothing: CI runs this after the debug binary exists. It starts the real
# binary against a scratch home, checks that every reported metric names a source
# or is explicitly unavailable, exercises benchmark/baseline/settings/pruning,
# and fails if the API contract or honesty rules regress. It deliberately does
# not assert machine-dependent timings.

set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
bin="$root/app/target/debug/free-ai-studio"
[ -x "$bin" ] || { echo "PERFORMANCE GATE: build the debug binary first ($bin missing)" >&2; exit 1; }

command -v python3 >/dev/null 2>&1 || { echo "PERFORMANCE GATE: python3 is required" >&2; exit 1; }

work="$(mktemp -d "${TMPDIR:-/tmp}/saarthi-perf-gate.XXXXXX")"
pid=""
cleanup() {
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    kill "$pid" 2>/dev/null || true
    for _ in $(seq 1 60); do kill -0 "$pid" 2>/dev/null || break; sleep 0.05; done
    wait "$pid" 2>/dev/null || true
  fi
  rm -rf "$work"
}
trap cleanup EXIT

port="$(python3 - <<'PY'
import socket
s = socket.socket()
s.bind(("127.0.0.1", 0))
print(s.getsockname()[1])
s.close()
PY
)"
export FREE_AI_STUDIO_HOME="$work/home"
export FREE_AI_STUDIO_PORT="$port"
export FREE_AI_STUDIO_SKIP_ROUTER=1
mkdir -p "$FREE_AI_STUDIO_HOME/.config/free-ai-studio"
cat > "$FREE_AI_STUDIO_HOME/.config/free-ai-studio/config.json" <<'JSON'
{"base_url":"http://127.0.0.1:9/v1","model":"performance-gate","api_key":"not-a-real-key"}
JSON

base="http://127.0.0.1:$port"
( cd "$FREE_AI_STUDIO_HOME" && exec "$bin" --headless ) >"$work/studio.log" 2>&1 &
pid=$!
ready=0
for _ in $(seq 1 600); do
  if curl -fsS "$base/api/health" >/dev/null 2>&1; then ready=1; break; fi
  sleep 0.05
done
[ "$ready" = "1" ] || { echo "PERFORMANCE GATE: app did not become ready" >&2; tail -n 40 "$work/studio.log" >&2 || true; exit 1; }

curl -fsS "$base/api/performance" >"$work/report.json"
python3 - "$work/report.json" <<'PY'
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
assert data.get("ok") is True, data
report = data["report"]
assert report.get("version"), "no version"
assert report["cpu"].get("source"), "CPU metric has no source"
assert report["memory"].get("source"), "memory metric has no source"
assert "pressure" in report["memory"], "no memory pressure"
assert isinstance(report.get("unavailable"), list), "unavailable must be a list"
assert isinstance(report.get("resourcePlan", {}).get("reasons"), list), "plan reasons missing"
assert report["api"].get("samples") is not None, "API sample count missing"
assert report["honesty"], "honesty note missing"
if report["cpu"].get("systemPercent") is None:
    assert any("CPU" in item or "cpu" in item for item in report["unavailable"]) or report["cpu"].get("source"), "null CPU without explanation"
print("PERFORMANCE GATE: report contract passed")
PY

curl -fsS "$base/api/index/status" >/dev/null 2>&1 || true
curl -fsS -X POST -H 'content-type: application/json' -d '{}' "$base/api/performance/benchmark" >"$work/bench.json"
python3 - "$work/bench.json" <<'PY'
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
assert data.get("ok") is True, data
suite = data["suite"]
assert suite.get("samplesPerMetric", 0) >= 3, "too few benchmark samples"
for name, metric in suite["metrics"].items():
    assert metric.get("samples", 0) >= 1, f"{name} has no samples"
    assert metric.get("median") is not None, f"{name} has no median"
print("PERFORMANCE GATE: benchmark contract passed")
PY

curl -fsS -X POST -H 'content-type: application/json' -d '{}' "$base/api/performance/baseline" >"$work/baseline.json"
# A baseline that is never compared proves nothing. Record the current suite as
# the baseline, run the same suite again, and require the comparison to exist
# without a regression on this machine.
curl -fsS -X POST -H 'content-type: application/json' -d '{}' "$base/api/performance/benchmark" >"$work/bench-current.json"
curl -fsS "$base/api/performance/regressions" >"$work/regressions.json"
mkdir -p "$root/target/validation"
python3 - "$work/regressions.json" "$work/bench-current.json" "$root/target/validation/performance-baseline.json" <<'PY'
import json, sys
from datetime import datetime, timezone
comparison = json.load(open(sys.argv[1], encoding="utf-8")).get("comparison", {})
current = json.load(open(sys.argv[2], encoding="utf-8"))
assert "rows" in comparison, comparison
assert comparison.get("baselineId"), "no baseline id"
assert len(comparison["rows"]) >= 3, comparison["rows"]
assert comparison.get("tolerance", {}).get("requiredSamples") == 3, "regression tolerance changed"
assert comparison.get("tolerance", {}).get("relative") == 0.25, "regression relative tolerance changed"
assert comparison.get("tolerance", {}).get("absoluteMs") == 2.0, "regression absolute threshold changed"
assert comparison.get("regressions") == 0, f"measured regression: {comparison.get('rows')}"
payload = {
    "schema": "sarthi.performance.baseline/v1",
    "generatedAt": datetime.now(timezone.utc).isoformat(),
    "baselineId": comparison["baselineId"],
    "baselineVersion": comparison.get("baselineVersion"),
    "rows": comparison["rows"],
    "regressions": comparison["regressions"],
    "tolerance": comparison["tolerance"],
    "currentSuite": current.get("suite"),
}
with open(sys.argv[3], "w", encoding="utf-8") as handle:
    json.dump(payload, handle, indent=2)
    handle.write("\n")
print("PERFORMANCE GATE: baseline comparison passed")
PY

curl -fsS -X POST -H 'content-type: application/json' -d '{"powerProfile":"power-saver","samplingSeconds":15}' "$base/api/performance/settings" >"$work/settings.json"
python3 - "$work/settings.json" <<'PY'
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
assert data.get("ok") is True, data
assert set(data.get("changed", [])) == {"powerProfile", "samplingSeconds"}, data
print("PERFORMANCE GATE: settings contract passed")
PY
curl -fsS "$base/api/performance/settings" >"$work/settings-read.json"
python3 - "$work/settings-read.json" <<'PY'
import json, sys
settings = json.load(open(sys.argv[1], encoding="utf-8"))["settings"]
assert settings["powerProfile"] == "power-saver", settings
assert settings["samplingSeconds"] == 15, settings
assert settings["resourceAware"] is False, "resource-aware must default to opt-in off"
print("PERFORMANCE GATE: settings persistence passed")
PY

curl -fsS -X POST -H 'content-type: application/json' -d '{}' "$base/api/performance/maintenance" >"$work/maintenance.json"
python3 - "$work/maintenance.json" <<'PY'
import json, sys
data = json.load(open(sys.argv[1], encoding="utf-8"))
assert data.get("ok") is True, data
assert isinstance(data.get("deleted"), int), data
assert data["deleted"] >= 0
print("PERFORMANCE GATE: maintenance contract passed")
PY

echo "PERFORMANCE GATE: passed (report, benchmark, recorded baseline, no regression, settings, maintenance)"
