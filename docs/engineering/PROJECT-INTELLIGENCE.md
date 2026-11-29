# Project Intelligence & Predictive Engineering (Phase 16)

Saarthi Studio Phase 16 introduces deep codebase intelligence and predictive engineering analysis built on a persistent, incremental knowledge graph over the existing code index.

## Architecture

The project intelligence engine operates deterministically over the indexed codebase without redundant scans or background waste.

### 1. Codebase Knowledge Graph (`intel.rs`)
The knowledge graph is persisted in SQLite across three primary tables:
- `intel_files`: Stores file metadata (language, role, module, symbol counts, imports, calls, inline tests, digest, and analyzer version).
- `intel_nodes`: Represents entities (files, symbols, API endpoints, database models, external dependencies).
- `intel_edges`: Represents directed relationships (`imports`, `calls`, `declares`, `implements`, `defines-api`, `defines-model`).

### 2. Extensible Multi-Language Parser
Deterministic parsing extracts imports, symbols, and calls across languages used in Saarthi Studio:
- **Rust**: `use`, `mod`, `pub use`, trait implementations (`impl Trait for Struct`), API route definitions, SQLite tables.
- **JavaScript / TypeScript**: ES imports/exports, CommonJS `require`, Express/HTTP routes, interfaces, functions.
- **Python**: `import`, `from ... import`, function/class definitions, shell invocation checks.
- **Go**: Single and multi-line import blocks (`import (...)`).
- **Java / Kotlin / C# / C / C++**: Package imports, `#include` directives, and implementations.

### 3. Change Impact Analysis
Walks the dependency graph up to depth 4 from modified seed files to identify:
- Directly and indirectly affected files.
- Affected test suites.
- Affected API surfaces and database models.
- Graph reachability pathways.

### 4. Predictive Risk Scoring
Evaluates proposed changes and provides an evidence-based heuristic score (0–100) and risk level (`low`, `medium`, `high`, `critical`) based on:
- Total files modified.
- Dependency reach (reachable graph neighbors).
- Modifications to configuration files.
- API surface touchpoints.
- Database model modifications.
- Lack of test coverage for changed source files.
- Cross-module boundaries crossed.

### 5. Test Intelligence
Intelligently maps tests to source files:
- Detects tests importing or referencing changed components.
- Recognizes inline unit test blocks (`#[cfg(test)]`).
- Identifies missing coverage where changed source files have no associated tests.
- Recommends test execution strategy (`selected` vs `full-suite`).

### 6. Static Findings & Predictive Bug Detection
Categorizes findings into confidence tiers:
- **Confirmed**: Unresolved relative imports with missing target files.
- **Potential**: Secret exposure patterns (AWS access keys, OpenAI keys, GitHub tokens, private keys, passwords) and unconstrained SQL queries (`SELECT *` without limit).
  *Note: Secret values are strictly withheld from reports and logs.*
- **Heuristic**: Unsafe code blocks (`unsafe {}`), dynamic HTML/code evaluation (`dangerouslySetInnerHTML`, `eval()`), shell command strings (`shell=True`, `os.system()`), and unbatched sequential awaits inside loops.

### 7. Multi-Agent Integration
Integrates with the 8-role Multi-Agent Mission System:
- Automatically injects codebase structure and architectural module context into task goals.
- Provides authoritative project topology to Architect, Coding, Debugging, Testing, and Review agents.

### 8. Project Intelligence API Endpoints
- `POST /api/intel/build` — Incremental or full knowledge graph rebuild.
- `GET /api/intel/dashboard` — Project overview, language/role breakdown, symbol and edge metrics.
- `GET /api/intel/graph` — Query nodes and edges for visualization.
- `GET /api/intel/node?id=...` — Inspect relationships of a specific node.
- `GET /api/intel/impact?paths=...` — Run change impact analysis.
- `GET /api/intel/risk?paths=...` — Compute change risk score and breakdown.
- `GET /api/intel/architecture` — Coupling, cohesion, module summaries, and circular dependency detection.
- `GET /api/intel/test-select?paths=...` — Select tests affected by specific changes.
- `GET /api/intel/findings` — Retrieve static findings with confidence levels.
