# Performance engineering

## What is benchmarked

`GET /api/quality/benchmarks` times fixed workloads inside the running binary:

| Workload | Iterations per sample |
| --- | --- |
| Import-spec extraction (Rust sample) | 200 |
| Path normalisation | 2,000 |
| Rust symbol extraction | 50 |

Three samples are taken and the median is reported with operations per second.
The environment string says the numbers are wall-clock in this process and
include harness overhead.

## What is not claimed

- No comparison across machines or builds is made.
- No speedup is claimed: there is no before/after pair unless a person records
  baselines for the same workload on the same machine.
- UI responsiveness, provider latency, memory and CPU profiles are not measured
  because no profiler is attached.

## Reading the numbers

Use them to spot a large regression between two runs on one machine, or to size
a hot helper. Do not use them as a product benchmark.
