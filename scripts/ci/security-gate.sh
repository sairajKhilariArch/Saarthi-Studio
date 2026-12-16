#!/usr/bin/env bash
# Repository security gate for pull requests and release candidates.
#
# This is the deterministic, tool-independent half of the gate. Dependency
# advisories are checked by the RustSec step in desktop-ci.yml and release
# artifacts by verify-release.sh; this script fails on the checks those cannot
# express: committed credentials, missing security policy documentation, and a
# CI configuration that lost its audit step.
#
# It never prints a matched secret. A hit names only the file and the rule.

set -euo pipefail

fail() { printf 'SECURITY GATE: %s\n' "$*" >&2; exit 1; }

cd "$(dirname "$0")/../.."

# 1. Credential-shaped file names that must never be tracked. Example/template
#    files are allowed because they carry no value.
tracked="$(git ls-files 2>/dev/null || true)"
[ -n "$tracked" ] || fail "not a git work tree; cannot run the tracked-file gate"
while IFS= read -r path; do
  [ -n "$path" ] || continue
  case "$path" in
    *.example|*.sample|*.template|*/.env.example|*/.env.sample|*/.env.template) continue ;;
  esac
  case "$path" in
    *.pem|*.p12|*.pfx|*.jks|*.keystore|id_rsa|id_ed25519|.env|*/.env)
      fail "credential-shaped file is tracked: $path" ;;
  esac
done <<< "$tracked"

# 2. Private key material in tracked text. A header alone is not a key: the
#    test fixtures in app/src/features/privacy.rs quote a fake eight-character body to
#    prove masking works. A real PEM body is a long base64 line, so require a
#    header followed by 40+ base64 characters before failing.
if git grep -I -l -- '-----BEGIN [A-Z ]*PRIVATE KEY-----' -- . >/tmp/saarthi-security-keys.$$ 2>/dev/null; then
  while IFS= read -r path; do
    [ -n "$path" ] || continue
    if awk '
      /-----BEGIN [A-Z ]*PRIVATE KEY-----/ { header=1; next }
      header && /^[A-Za-z0-9+\/=]{40,}$/ { found=1; exit }
      END { exit found ? 0 : 1 }
    ' "$path"; then
      fail "private key material is tracked: $path"
    fi
  done < /tmp/saarthi-security-keys.$$
fi
rm -f /tmp/saarthi-security-keys.$$

# 3. No credential assignment with a live-looking value. The patterns target
#    provider key shapes, not ordinary settings; findings are redacted.
if git grep -I -n -E '(sk-[A-Za-z0-9]{20,}|ghp_[A-Za-z0-9]{30,}|AKIA[0-9A-Z]{16})' -- . \
  ':!docs/*' ':!*.md' ':!app/src/features/security.rs' ':!app/static/tests/*' \
  >/tmp/saarthi-security-keys.$$ 2>/dev/null; then
  path="$(head -n1 /tmp/saarthi-security-keys.$$ | cut -d: -f1)"
  rm -f /tmp/saarthi-security-keys.$$
  fail "provider credential pattern is tracked in $path (value withheld)"
fi
rm -f /tmp/saarthi-security-keys.$$

# 4. The policy and evidence documentation are part of the gate, not optional
#    prose: a release without them cannot describe its own controls.
for file in docs/security/README.md CHANGELOG.md; do
  [ -s "$file" ] || fail "required security documentation is missing or empty: $file"
done

# 5. Dependency auditing must remain wired into CI. Removing or renaming this
#    step silently would leave every later push unaudited.
grep -q 'Audit Rust dependencies' .github/workflows/desktop-ci.yml \
  || fail "desktop-ci.yml no longer has the RustSec dependency audit step"
grep -q 'rustsec/audit-check' .github/workflows/desktop-ci.yml \
  || fail "desktop-ci.yml no longer uses rustsec/audit-check"

printf 'SECURITY GATE: passed (tracked files, key material, provider patterns, docs, CI audit wiring)\n'
