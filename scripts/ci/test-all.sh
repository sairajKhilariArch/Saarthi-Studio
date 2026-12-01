#!/usr/bin/env bash
# One local entry point for every executable check the repository owns.
#
# This deliberately orchestrates the existing suites instead of introducing a
# second test framework. Each stage records its real exit status and duration in
# target/validation/evidence.json, which release-readiness.sh consumes.
#
# Usage:
#   scripts/ci/test-all.sh [--quick] [--evidence PATH]
#   scripts/ci/test-all.sh --list
#
# --quick skips the process-level, packaging and performance stages. It is for a
# fast edit loop, not for a release decision.

set -uo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
root="$(cd "$here/../.." && pwd)"
cd "$root"

quick=0
evidence="$root/target/validation/evidence.json"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --quick) quick=1 ;;
    --evidence)
      evidence="${2:-}"
      [ -n "$evidence" ] || { echo "--evidence needs a path" >&2; exit 2; }
      shift
      ;;
    --list)
      printf '%s\n' \
        rust-format rust-clippy rust-tests frontend e2e vscode security \
        dependency-audit version-matrix release-contract release-metadata release-gate-fixtures \
        artifact-gate-fixtures linux-metadata installer-deps deb-assets \
        packaging-macos packaging-windows performance release-readiness-fixtures
      exit 0
      ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done

if command -v python3 >/dev/null 2>&1; then py=python3; else py=python; fi

mkdir -p "$(dirname "$evidence")"
raw="$(mktemp)"
trap 'rm -f "$raw"' EXIT

passed=0
failed=0
skipped=0

run_stage() { # name, display, command...
  local name="$1" display="$2"
  shift 2
  local start end status=passed code=0
  start="$(date +%s)"
  printf '\n==> %s\n    %s\n' "$name" "$display"
  "$@"
  code=$?
  end="$(date +%s)"
  if [ "$code" -eq 0 ]; then
    passed=$((passed + 1))
  else
    status=failed
    failed=$((failed + 1))
  fi
  printf '%s\t%s\t%s\t%s\t%s\n' "$name" "$status" "$((end - start))" "$code" "$display" >>"$raw"
}

skip_stage() { # name, reason
  printf '\n==> %s\n    skip: %s\n' "$1" "$2"
  skipped=$((skipped + 1))
  printf '%s\t%s\t0\t0\t%s\n' "$1" skipped "$2" >>"$raw"
}

# --- unit and static checks -------------------------------------------------

run_stage rust-format "cargo fmt --check" \
  env RUSTFLAGS= cargo fmt --manifest-path app/Cargo.toml --check

run_stage rust-clippy "cargo clippy --all-targets -D warnings" \
  env RUSTFLAGS= cargo clippy --manifest-path app/Cargo.toml --locked --all-targets -- -D warnings

run_stage rust-tests "cargo test --locked" \
  env RUSTFLAGS= cargo test --manifest-path app/Cargo.toml --locked

run_stage frontend "node --test app/static/tests/*.test.js" \
  bash scripts/ci/test-frontend.sh

if [ -d vscode-extension/node_modules ] && command -v npm >/dev/null 2>&1; then
  run_stage vscode "VS Code extension build and node tests" \
    npm --prefix vscode-extension test
else
  skip_stage vscode "vscode-extension/node_modules or npm is absent; run npm ci there"
fi

# --- repository and release contracts --------------------------------------

run_stage security "tracked credentials, key material, required policy, CI audit wiring" \
  bash scripts/ci/security-gate.sh

if command -v cargo-audit >/dev/null 2>&1; then
  run_stage dependency-audit "RustSec advisory scan of the locked dependency graph" \
    cargo audit --file app/Cargo.lock
else
  skip_stage dependency-audit "cargo-audit is not installed; CI's RustSec action remains the authority"
fi

run_stage version-matrix "desktop, Android, VS Code and website version consistency" \
  bash scripts/ci/version-matrix.sh --check

run_stage release-contract "release workflow promises exactly the contract assets" \
  bash scripts/ci/verify-release-contract.sh .github/workflows/desktop-release.yml

run_stage release-metadata "release notes, SBOM, manifest, checksums" \
  bash scripts/ci/test-release-metadata.sh

run_stage release-gate-fixtures "published-release gate accepts complete and rejects incomplete" \
  bash scripts/ci/test-release.sh

run_stage artifact-gate-fixtures "artifact gate rejects missing and unsafe names" \
  bash scripts/ci/test-artifacts.sh

run_stage linux-metadata "AppStream component and desktop entry agree with the version" \
  bash scripts/ci/test-linux-metadata.sh

run_stage installer-deps "source installer names missing toolchain dependencies" \
  bash scripts/ci/test-install-deps.sh

run_stage deb-assets "the .deb asset list includes every runtime UI file" \
  bash scripts/ci/test-deb-assets.sh

# --- process and packaging checks ------------------------------------------

if [ "$quick" = "1" ]; then
  skip_stage e2e "skipped by --quick"
  skip_stage packaging-macos "skipped by --quick"
  skip_stage packaging-windows "skipped by --quick"
  skip_stage performance "skipped by --quick"
else
  run_stage e2e "real headless binary, chat, agent, persistence, integrations and failure injection" \
    bash scripts/ci/test-e2e.sh

  run_stage packaging-macos "macOS .app packager and refusals" \
    bash scripts/ci/test-bundle.sh

  if command -v wix >/dev/null 2>&1 || [ -x "$root/.tmp/wix5/wix.exe" ] || [ -x "$root/.tmp/wix/wix.exe" ]; then
    run_stage packaging-windows "Windows MSI packager and payload checks" \
      bash scripts/ci/test-installer.sh
  else
    skip_stage packaging-windows "WiX CLI/msiexec are absent; the Windows release job is the authority"
  fi

  run_stage performance "running binary performance report and benchmark contract" \
    bash scripts/ci/performance-gate.sh
fi

run_stage release-readiness-fixtures "release-readiness gate accepts complete evidence and blocks gaps" \
  bash scripts/ci/test-release-readiness.sh

# --- evidence --------------------------------------------------------------

"$py" - "$raw" "$evidence" "$root" "$quick" "$passed" "$failed" "$skipped" <<'PY'
import json, os, platform, subprocess, sys
from datetime import datetime, timezone

raw, path, root, quick, passed, failed, skipped = sys.argv[1:8]
stages = []
with open(raw, encoding="utf-8") as handle:
    for line in handle:
        name, status, seconds, code, display = line.rstrip("\n").split("\t", 4)
        stages.append({
            "name": name,
            "status": status,
            "seconds": int(seconds),
            "exitCode": int(code),
            "command": display,
        })

def git(*args):
    try:
        return subprocess.check_output(["git", *args], cwd=root, text=True).strip()
    except Exception:
        return ""

version = ""
try:
    with open(os.path.join(root, "app", "Cargo.toml"), encoding="utf-8") as handle:
        for line in handle:
            if line.startswith("version = "):
                version = line.split("=", 1)[1].strip().strip('"')
                break
except Exception:
    pass

payload = {
    "schema": "sarthi.validation.evidence/v1",
    "generatedAt": datetime.now(timezone.utc).isoformat(),
    "quick": quick == "1",
    "repository": {
        "root": root,
        "branch": git("rev-parse", "--abbrev-ref", "HEAD"),
        "revision": git("rev-parse", "HEAD"),
    },
    "application": {"version": version},
    "environment": {
        "os": platform.system(),
        "release": platform.release(),
        "machine": platform.machine(),
        "python": platform.python_version(),
    },
    "summary": {
        "passed": int(passed),
        "failed": int(failed),
        "skipped": int(skipped),
    },
    "stages": stages,
}
with open(path, "w", encoding="utf-8") as handle:
    json.dump(payload, handle, indent=2)
    handle.write("\n")
PY

printf '\n%s passed, %s failed, %s skipped\n' "$passed" "$failed" "$skipped"
printf 'evidence: %s\n' "$evidence"
[ "$failed" -eq 0 ]
