# Developer guide

Module: `app/src/devops.rs`. Tables: `devops_pipelines`, `devops_runs`,
`devops_stages`, `devops_artifacts`, `devops_environments`,
`devops_deployments`, `devops_health`, `devops_incidents`, `devops_schedules`,
`devops_audit`.

Key functions:
* `parse_definition` / `levels` — validation and dependency levels.
* `start_run_row` + `spawn_run` + `execute` — persistence and execution.
* `run_stage` — command, quality, artifact, deploy, health, agent, release.
* `deploy_run` / `rollback_deployment` — the directory swap.
* `container_report`, `iac_report`, `ci_report`, `release_prepare`.
* `report` — the dashboard payload.

Routes are under `/api/devops/*`; every route is mounted behind
`guard_local_origin` like Quality and Engineering.

Tests (`cargo test devops::`) cover definition validation and templates,
dependency order, failure skipping, optional stages, artifact digests and
tampering, environment validation, deploy + rollback, deploy guards, incident
classification, Dockerfile analysis, IaC analysis, release readiness and
cancellation.
