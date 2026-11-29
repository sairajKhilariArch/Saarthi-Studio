# Monitoring and incidents

`POST /api/devops/health/check {environment | deployment | url}` performs one
HTTP GET with a 10 second budget, records status, latency, target and detail in
`devops_health`, and raises an incident when the result is not healthy.

Only HTTP probes are recorded. CPU, memory, error rate and restart counts from a
real runtime are not collected, and the report says so.

Incidents are classified deterministically from the recorded text:
`panic`/`crash`/`data loss` → critical; `unreachable`/`timeout`/`refused`/
`failed` → high; `slow`/`latency`/`warn` → medium; otherwise low. The analysis
lists candidate causes that match, and when nothing matches it says no known
signature matched instead of guessing. An open incident for the same
environment and target is updated rather than duplicated. Resolution requires a
non-empty note.

Recovery actions are offered, never automatic: a restart or rollback is a
separate approved call, and no module retries a failed operation in place.
