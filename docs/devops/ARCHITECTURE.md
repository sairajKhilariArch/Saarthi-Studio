# DevOps architecture

`app/src/devops.rs` is a composition layer over the systems earlier phases built. It
adds a pipeline definition, a run and stage history, artifacts with digests,
environments, deployments, health probes, incidents and an audit trail; it does
not add a second build system, scanner or agent runtime.

| Existing system | What DevOps reuses |
| --- | --- |
| `engineering` | the project's check commands and the command permission; pipeline `quality` stages read Phase 17 instead of rescanning |
| `multi_agent` | DevOps agent roles (`build`, `pipeline`, `infrastructure`, `deployment`, `monitoring`, `incident`, `security`) and real missions for `agent` stages |
| `quality` | `quality::status_of` for the pipeline gate and release readiness |
| `git` | branch and commit recorded on every run |
| `.github/workflows` | listed and, with the `gh` CLI, their recent runs are read; never rewritten |
| `scripts/ci` | release and verify templates call the repository's own gates |

Pipeline stages run in dependency levels: every stage in a level may run in
parallel because all its dependencies finished. A stage marked `optional` can
fail without failing the run. A stage whose dependency failed is skipped unless
it declares `when: failure` or `when: always`.

## Security boundary

Every command, build, infrastructure plan, deployment, rollback and enabled
schedule needs `approve: true`. The permission system is consulted with that
approval, so an explicit deny rule still wins. Deployments only replace a
directory carrying Studio's `.saarthi-deploy` marker, or a directory that does
not exist yet.
