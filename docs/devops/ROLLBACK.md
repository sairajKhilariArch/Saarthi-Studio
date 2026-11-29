# Rollback

A deployment keeps the tree it replaced in `.saarthi-previous-<deployment-id>`.
`POST /api/devops/deployments/<id>/rollback {approve: true}` moves the current
tree to `.saarthi-rolled-<id>`, restores the previous tree, recomputes the
tree digest and records a new deployment of kind `rollback`.

Limits, stated in every rollback response:
* files only — database migrations, external services and data written after
  the deployment are not reverted;
* the previous tree must still exist on disk;
* a failed rename restores the tree it had just moved;
* automatic rollback is not implemented: the call always needs approval.
