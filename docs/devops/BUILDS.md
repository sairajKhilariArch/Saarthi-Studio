# Builds and artifacts

An `artifact` stage copies a file or a directory from the workspace into
`<data>/devops/artifacts/<run>/<name>`, bounded to 2,000 files and 200 MiB.

* A single file records its SHA-256 and byte count.
* A directory records a digest over the sorted `relative-path:sha256` lines of
  every copied file, plus the file count and total bytes.
* `POST /api/devops/artifacts/verify {"id": ...}` recomputes the digest from the
  stored bytes. A mismatch is reported as `verified: false` with both values.

`scripts/ci` gates remain the release build's source of truth and are called by
the `release` template. Nothing here builds the desktop bundles a second way.
Artifacts are local: no remote artifact store is configured.
