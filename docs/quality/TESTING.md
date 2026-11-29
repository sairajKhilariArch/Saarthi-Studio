# Test quality

The quality module measures tests; it does not pretend to run them.

## What is measured

- Test files by role (`tests/`, `_test`, `.test.`, `.spec.` path rules).
- File-level coverage: a test file imports or calls a source file, or the source
  file contains an inline `#[cfg(test)]` module.
- The latest engineering check and its status.
- Selected tests for changed files through the Phase 16 dependency graph.

## What is not measured

Line and branch coverage, mutation score, fuzz findings, flaky-test detection and
end-to-end pass rates are unavailable without an lcov file, a mutation runner or
a test-result feed. They are listed in `unavailable` in every assessment.

## Test selection

`GET /api/quality/tests?gate=path/a.rs,path/b.ts` delegates to
`intel::select_tests`:

- `selected`: tests that reach a changed file through a recorded test edge;
- `inline_tests`: changed files that carry their own test module;
- `full-suite`: returned when no test edge exists, so an empty selection never
  reads as "nothing to run".

When the graph is incomplete the strategy is `full-suite`, and the plan's verify
stage receives that instruction through the quality brief.

## Unit, integration and end-to-end

The app's own suite remains the test runner: `cargo test` for unit and
integration, the frontend harness for DOM-free UI helpers, and the real-binary
smoke for HTTP behaviour. This module adds no second harness.
