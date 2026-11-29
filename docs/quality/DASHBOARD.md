# Quality dashboard

The Quality view in the desktop app renders one payload:

- assessment tiles: gate, project index, confirmed/potential/heuristic findings,
  test files, last check, dependency count;
- rules table with expected, measured and pass/fail;
- findings table with class, kind, path, line and title;
- quality history with every stored assessment;
- reliability: missions in the window, failed and cancelled tasks, circuits;
- supply chain: package count, ecosystems, lockfiles, duplicate versions,
  licence and vulnerability availability;
- benchmarks on demand, three samples each;
- baselines, with compare against a selected snapshot;
- isolated fault scenarios with per-assertion evidence;
- database integrity checks;
- gate policies and the audit trail.

Everything is fetched from `/api/quality/*`; the page holds no independent
numbers. A missing measurement is printed as "not measured" or "unavailable",
never as zero. When the code index hits its 5000-file cap the status is
`partial` and `indexNote` says which files the assessment did not see; a cap
reached only in assets or documentation is named there while the source numbers
stay complete. The index pane shows the configured limit and whether it was
reached.
