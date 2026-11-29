# Release management

`GET /api/devops/release` prepares, never publishes. It reads the version from
`app/Cargo.toml`, `Cargo.toml` or `package.json`, checks `CHANGELOG.md` for a
matching `## <version>` entry, records the branch/commit/dirty state, checks
whether `v<version>` exists, lists artifacts from successful runs with their
checksums, and reads the Phase 17 quality status.

`ready` is true only when a version, a changelog entry and at least one
checksummed artifact exist and the quality gate is not failing. Each missing
input is named in `blockers`.

Tagging, signing and publishing are not performed here; the existing release
workflow builds every artifact from one tagged run and the signing policy stays
unchanged.
