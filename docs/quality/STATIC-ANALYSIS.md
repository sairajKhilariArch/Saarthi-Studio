# Static analysis integration

The quality module does not re-implement a compiler. It consumes the Phase 16
detectors, which are deterministic line-based analyses over the indexed files,
and it never edits the source it reads.

## What is detected, and how it is classified

| Class | Meaning | Examples |
| --- | --- | --- |
| `confirmed` | The source states it; no interpretation needed | A relative import that resolves to no indexed file |
| `potential` | The shape matches a known risk, but a person must confirm | A key-shaped string, `SELECT *` without a limit, assigned password |
| `heuristic` | Worth reading; no defect is asserted | `unsafe` block, `await` inside a loop, `eval`, `shell=True`, oversized module, duplicate symbol name |

Secret patterns are detected by name and line only. The matched value never
enters a finding, a log or an API response.

## What is not duplicated

Rust compiler diagnostics stay the compiler's: the module reads the last
`engineering_checks` result rather than compiling again. The frontend has no
bundler-level type checker; its JavaScript is analysed by the same structural
detectors.

## Complexity and dead code

Symbol concentration and oversized files are measured; whole-program dead-code
reachability and cyclomatic complexity are not computed. Both are listed as
unavailable rather than approximated by a count that looks authoritative.

## Rule evaluation

`evaluate_rules` is a pure function over `Policy` and `Metrics`, so a test can
prove that one confirmed finding fails every gate and that the failure names the
rule. Findings limits are per gate; the shipped defaults are in
[GATES.md](GATES.md).
