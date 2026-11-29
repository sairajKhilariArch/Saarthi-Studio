# Security engineering

## Sources

- Phase 16 detectors: key-shaped strings, private-key headers, assigned
  passwords, `unsafe`, dynamic HTML/eval, shell strings, `SELECT *` without a
  limit, `await` in a loop.
- The permission audit table (`permission_audit`) for allowed and denied
  decisions; the dashboard can count them but does not call a denial a misuse.
- The provider circuit breakers for availability, not authorization.

## Classification and masking

Secret findings are `potential` and never include the matched value in the title,
detail, evidence, logs or API. The finding names the pattern and the line.

## What is unavailable

Dependency vulnerability feeds, CVE matching, licence compatibility, authentication
flow analysis, input-validation proofs and insecure-configuration rules that need
a framework model are not implemented. They are listed as unavailable rather than
approximated.

## Gates

Release policy requires zero confirmed findings and zero potential findings by
default, a passing check, tests and documentation. A policy change needs
`approve: true`, is written to `quality_audit`, and is labelled
`looserThanDefault` when it relaxes the shipped gate.
