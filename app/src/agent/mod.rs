//! Agent run engine and multi-agent missions.

// The engine keeps its historical module name; the re-export below preserves
// the existing `crate::agent::*` paths.
#[allow(clippy::module_inception)]
pub mod agent;
pub mod multi_agent;

pub(crate) use self::agent::*;
