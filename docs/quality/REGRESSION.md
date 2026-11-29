# Regression prevention

## Baselines

`POST /api/quality/baseline` stores a measured snapshot: file and test counts,
confirmed/potential/heuristic findings, cycles, file coverage, the last check
status, the project index, and the git branch and commit. A label replaces the
snapshot with the same id; otherwise the id is timestamped.

## Comparison

`GET /api/quality/compare?baseline=<id>` re-measures now and compares only
metrics that exist on both sides:

- more confirmed findings → regression (high);
- more potential findings → regression (medium);
- fewer test files → regression (high);
- more cycles → regression (medium);
- lower file coverage → regression (medium);
- a check that moved from passed to anything else → regression (high);
- a lower project index → regression;
- a higher index with no worse counters → improvement.

Missing values are omitted. They are never treated as zero, and a single
snapshot with no baseline produces `unchanged`, not a clean bill of health.

## Evidence

Every regression item carries the before and after values and the sentence that
both came from the same measurement code. There is no behavioural diff: the
module cannot prove a runtime regression without a runtime record, and says so.
