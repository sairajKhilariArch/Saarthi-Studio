# Cloud providers

No cloud provider is wired in this phase. AWS, Azure, GCP and Cloudflare each
need credentials, a resource inventory and a test account; none of that exists
here, and this build does not simulate it.

What the report says instead: the tools it looked for (docker, podman, trivy,
kubectl, terraform, tofu, ansible-playbook, gh) and whether each was found. The
`unavailable` list in `GET /api/devops/report` names cloud deployment, remote
server deployment and drift detection as not configured.

An integration is only added when it can be run against a real account in an
isolated environment; the interface to grow is a new environment `kind` plus a
deploy path that uses a provider CLI with fixed arguments.
