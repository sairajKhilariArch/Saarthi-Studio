# Software supply chain

## SBOM

`GET /api/quality/sbom` builds an SPDX-2.3-shaped inventory from `Cargo.lock` and
the `package.json` manifests:

- package name, version, ecosystem, source manifest;
- `licenseConcluded: NOASSERTION` with a note that no registry or vendored
  licence text was read;
- lockfiles found and ecosystems covered;
- duplicate versions of the same package, labelled as a maintenance signal.

## Integrity and vulnerabilities

- Vulnerabilities: `available: false` with the reason. No advisory feed or
  scanner is configured; a zero here would be a fabricated clean bill.
- Lockfile validation: presence and parseability, not cryptographic provenance.
- Reproducible builds: the release pipeline owns artifact verification; this
  module does not duplicate it.
- Unnecessary dependencies: not claimed; that needs usage analysis, which the
  import graph could support later.

## Formats

The JSON uses SPDX field names for the fields it can fill and an explicit
`unavailable` object for the rest, so a consumer can tell an inventory from a
verdict.
