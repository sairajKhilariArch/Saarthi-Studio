# Fault injection

`POST /api/quality/fault-test {"scenario": "..."}` runs one isolated scenario.

| Scenario | What actually happens | Assertions |
| --- | --- | --- |
| `breaker` | Three failures and a success on a unique scope via `breaker.rs` | Circuit opened after three failures; a success closes it |
| `transaction-rollback` | Temporary SQLite file, duplicate primary-key insert | The second insert is refused; the first row and value survive |
| `readonly-storage` | Temporary database opened read-only, insert attempted | The write is refused; no row was added |
| `invalid-response` | Truncated JSON parsed with serde | Parsing returns an error |
| `atomic-write` | Write to `state.json.tmp`, then rename in a temporary directory | Rename replaces the file and the temporary name is gone |

`recovered` is true only when every assertion passed. The response names the
isolation for each scenario. No scenario touches the workspace, the live
database or a provider; there is no "production chaos" mode.

An unknown scenario falls back to `atomic-write`, and the response says which
scenario actually ran.
