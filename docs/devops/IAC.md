# Infrastructure as code

`GET /api/devops/iac` walks the workspace (bounded, skipping build and
dependency folders) and reports Terraform/OpenTofu, Kubernetes, Ansible and
Compose files.

The analysis is **line-based**, and says so in the response: it is not a
Terraform or YAML parser. Findings include `open-cidr` (`0.0.0.0/0`), a literal
credential-shaped assignment (value masked), missing `required_version`, a
privileged pod, `hostPath`, a missing `runAsNonRoot`, `:latest` images and a
broad `become: true`.

`POST /api/devops/iac/plan {engine, file, approve}` runs only validation or a
plan, never an apply:

* Terraform/OpenTofu: `plan -no-color -input=false`
* Ansible: `ansible-playbook --syntax-check`
* Compose: `docker|podman compose config -q`
* Kubernetes: `kubectl apply --dry-run=client`

If the tool is absent the response is `available: false`, not a fake plan.
