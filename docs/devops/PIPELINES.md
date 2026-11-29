# CI/CD pipelines

A pipeline definition is JSON with a `stages` array. Each stage has an `id` and
a `kind`:

| Kind | Does |
| --- | --- |
| `command` / `verify` | runs `command` in the workspace through `sh -c` (or `cmd /C`) behind the command permission |
| `quality` | reads the Phase 17 assessment; healthy or degraded passes |
| `artifact` | copies `paths` into the Studio data directory and records a SHA-256 |
| `deploy` | deploys the run's artifacts to the run's environment |
| `health` | probes the environment's `healthUrl` |
| `agent` | starts a real mission with the monitoring role |
| `release` | runs the release readiness check |

Other fields: `needs` (dependencies), `when` (`success`, `failure`, `always`),
`timeout` seconds, `optional`, `requiresFile` (skip cleanly when the toolchain
file is absent), `name`, `paths`, `environment`.

Built-in templates: `verify`, `node-verify`, `release`, `deploy-local`.

Validation happens before a run row exists: unknown kinds, duplicate ids, a
missing dependency, a cycle, a command stage with no command and an artifact
stage with no paths are all refused with the stage named.

Execution state lives in `devops_runs` and `devops_stages`. Every stage records
its exit code and a capped log. A run can be cancelled; cancellation aborts the
task and marks unfinished stages cancelled. A retry starts a **new** run with
`retryOf` recorded; nothing is retried in place.

Scheduling: `POST /api/devops/schedules` with `approve: true` enables a
pipeline every N minutes (minimum 5). The scheduler loop runs once a minute
while the app is open, only for approved schedules, and skips when the
workspace is closed.

## YAML

Pipeline definitions are JSON on purpose: this build has no YAML parser, and a
line-based approximation of YAML would be a second, unreliable configuration
language. YAML that already exists (GitHub workflows, Compose, Kubernetes,
Ansible) is inspected where it lives and reported, not imported.
