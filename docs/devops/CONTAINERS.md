# Containers

Docker and Podman are optional. With neither installed, the dashboard says so
and every container action refuses rather than pretending.

Read-only analysis:
* `Dockerfile` (plus `.dev`, `.prod`, `container/`, `docker/`) is checked for an
  unpinned base image, `COPY . .`, `ADD` from a URL, credential-shaped `ENV`/`ARG`
  names (values are masked) and a missing non-root `USER` or `HEALTHCHECK`.
* `docker-compose.yml` / `compose.yaml` are inspected line by line for
  `privileged: true`, `:latest`, and `0.0.0.0:` port binds.

Actions, all requiring `approve: true`:
* `POST /api/devops/containers/build {tag, dockerfile, approve}` runs the
  engine's own build with fixed argument positions.
* `POST /api/devops/containers/query {query: logs|stats|inspect, container}`
  validates the container name and passes no caller-controlled flags.
* `POST /api/devops/containers/scan {image, approve}` runs `trivy` for HIGH and
  CRITICAL only when it is installed; otherwise it reports unavailable and no
  counts.

Container deployment and blue-green/canary routing are not implemented; the
deployment strategy this build advertises is `recreate`.
