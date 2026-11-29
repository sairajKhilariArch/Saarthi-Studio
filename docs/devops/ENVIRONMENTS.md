# Environments

Built-in names: `development`, `staging`, `production`. A saved environment has
a `kind` (`local` or `container`) and a config object:

```json
{
  "kind": "local",
  "targetDir": "/home/me/deploy/app",
  "healthUrl": "http://127.0.0.1:8080/healthz",
  "variables": [{ "name": "API_TOKEN", "secretRef": "api_token" }]
}
```

Validation refuses: a target that is not absolute or lies outside the workspace
and the Studio data directory; an unknown kind; a non-http(s) health URL; and a
variable whose name looks like a credential but carries a literal value. Secret
variables carry a `secretRef` naming a keychain entry; the value is read only at
deploy time and never written to the environment record or a log.

`GET /api/devops/environments/compare?left=&right=` lists configuration
differences and variable presence. It never reads secret values.

Production and staging are ordinary environments here: the same approval rule
applies to every environment, and no environment is pre-authorized.
