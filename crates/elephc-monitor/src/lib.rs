//! Monitoring stack extracted from the root crate (split steps 2 and 5):
//! the APM dashboard/collector server (`monitor`), project-manifest monitoring
//! discovery/parsing (`project_monitoring`), call-graph HTML rendering, OTLP
//! export, pprof folding, and brand assets. The root crate re-exports these,
//! so `crate::monitor::…`, `crate::call_graph::…` etc. keep working there.

pub mod brand;
pub mod call_graph;
pub mod monitor;
pub mod otlp;
pub mod pprof_encode;
pub mod project_monitoring;
