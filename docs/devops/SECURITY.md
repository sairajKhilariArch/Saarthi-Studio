# Security and governance

* **Approval**: pipeline runs, container builds and scans, infrastructure
  validation/planning, deployments, rollbacks and enabling schedules all require
  `approve: true`. The `command` permission is consulted with that approval, so
  an explicit deny rule still refuses.
* **Least privilege**: DevOps agent roles are read-only except `build` and
  `deployment`, which may run commands but not write files.
* **Secrets**: environment variables reference keychain entries; literal
  credential-shaped values are refused; findings about Dockerfile `ENV`/`ARG`
  and Terraform literals name the rule and location but never print the value.
* **Filesystem**: deployment targets are absolute and inside the workspace or
  the Studio data directory, and must carry Studio's marker or not exist.
* **Processes**: commands run with fixed `sh -c` (Windows `cmd /C`) invocation,
  a timeout, captured output and no inherited stdin. Container names are
  validated; no caller-controlled flags are passed to docker, podman, trivy,
  kubectl, terraform or gh.
* **Audit**: saves, runs, cancellations, deployments, rollbacks, schedules and
  release preparations are written to `devops_audit` with the approval flag.
* **No production credentials** are stored in the project or shown to a model;
  cloud deployment is not implemented.
