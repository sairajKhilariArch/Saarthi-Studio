# Deployments

`POST /api/devops/deploy {run, environment, approve: true}` copies the run's
artifacts into a staging directory beside the target, moves the current tree
aside as `.saarthi-previous-<id>`, renames the new tree into place and records
the deployment.

Guards:
* approval is required;
* the run must have artifacts;
* a target that exists must contain `.saarthi-deploy`, so an unrelated folder is
  never replaced;
* secret references must resolve before anything is written;
* a failed swap restores the previous tree.

Verification: with a `healthUrl`, an HTTP probe decides healthy/unhealthy; with
no URL the deployment is recorded `unverified` with the tree's checksum and is
never called healthy.

Strategies: `recreate` only. Rolling, blue-green and canary need multiple live
targets or traffic splitting and are reported unavailable.

`container` environments are validated but container deployment itself is not
implemented; the deploy path refuses rather than half-working.
