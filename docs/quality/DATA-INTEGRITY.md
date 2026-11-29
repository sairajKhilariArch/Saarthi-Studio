# Data integrity and recovery

`GET /api/quality/integrity` performs read-only checks:

1. `PRAGMA integrity_check` on the live database (opened read-only).
2. The journal mode, reported as evidence.
3. A copy of the database is written to a temporary directory, reopened, checked
   with `integrity_check`, and its message count compared with the live count.
   The copy is deleted afterwards.

`ok` is true only when every check passed. A failed copy or a mismatched count is
reported with the observed values.

## What this does not do

It does not repair, compact, migrate or overwrite user data. Recovery is a
manual decision; the check gives the evidence for it. The app's existing
checkpoint and mission-restart machinery remains the recovery path for agent
state.
