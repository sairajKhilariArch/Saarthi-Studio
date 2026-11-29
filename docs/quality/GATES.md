# Quality gates

Three gates, each a policy over measurements. Values are counts; there is no
percentage threshold that hides a confirmed defect.

| Rule | Development | Integration | Release |
| --- | --- | --- | --- |
| Confirmed findings max | 0 | 0 | 0 |
| Potential findings max | 10 | 5 | 0 |
| Heuristic findings max | 40 | 25 | 10 |
| Module import cycles max | 5 | 2 | 0 |
| Test files exist | yes | yes | yes |
| Last check passed | no | yes | yes |
| Documentation exists | no | no | yes |
| Supply chain inventory built | yes | yes | yes |

A rule's `actual` is printed exactly as measured, including `no check recorded`
when no engineering check exists — a release gate cannot pass on a missing check.

## Changing a policy

`POST /api/quality/policy` requires `{"approve": true}`. The saved policy is
returned with `looserThanDefault` when it relaxes confirmed/potential limits or
drops a required check. Every change is appended to `quality_audit`, and the
dashboard shows the trail.

## Partial indexes

The code index stops at 5000 files. When it does, the assessment status is
`partial` even if every rule passes, and `indexPartial` is true: findings and
file coverage then describe only the indexed files. A healthy status is never
reported over a capped index.

## History

Every assessment is stored in `quality_history`; failed gates remain visible.
Nothing in the module can delete history or mark a failed gate as passed.
