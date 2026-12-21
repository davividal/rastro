//! The agents rastro can read, and how each one has to be asked.

use super::endpoint_dialect::EndpointDialect;
use super::version_dialect::VersionDialect;

/// One telemetry agent rastro knows how to read.
///
/// # Why a fixed table is the honest shape here
///
/// This is Layer 3, where knowing the service *is* the collector, and the alternative is
/// worse rather than more general: a heuristic that treated any unit with a
/// `--web.listen-address` as an exporter would sweep in unrelated daemons and would still
/// miss cAdvisor and collectd, which do not use that flag. A named table is auditable, and
/// an agent it does not know is simply not in the facet rather than half-read.
///
/// Keyed on the **binary**, not the unit, because an operator may name a unit anything at all.
/// The binary's own name is not fixed either: process-exporter is installed as
/// `process-exporter` on one box and as `process_exporter` on another, so an agent lists every
/// spelling it has been found under and keeps one identity across them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownAgent {
    /// What the agent calls itself, which is the same whichever spelling it was installed under.
    pub agent: &'static str,
    /// The file names its binary has been found installed under.
    pub programs: &'static [&'static str],
    pub version: VersionDialect,
    pub endpoint: EndpointDialect,
}

/// Every agent this facet reads, in the order they are declared.
///
/// The six deployed on the development box. Each entry is measured: the dialects say what
/// that agent was actually observed to do, not what its documentation claims.
pub const CATALOGUE: [KnownAgent; 6] = [
    KnownAgent {
        agent: "cadvisor",
        programs: &["cadvisor"],
        version: VersionDialect::Cadvisor,
        endpoint: EndpointDialect::SeparateIpAndPort,
    },
    KnownAgent {
        agent: "node_exporter",
        programs: &["node_exporter"],
        version: VersionDialect::PrometheusCommon,
        endpoint: EndpointDialect::WebListenAddress,
    },
    KnownAgent {
        agent: "process-exporter",
        programs: &["process-exporter", "process_exporter"],
        version: VersionDialect::PrometheusCommon,
        endpoint: EndpointDialect::WebListenAddress,
    },
    KnownAgent {
        agent: "systemd_exporter",
        programs: &["systemd_exporter"],
        version: VersionDialect::PrometheusCommon,
        endpoint: EndpointDialect::WebListenAddress,
    },
    KnownAgent {
        agent: "postgres_exporter",
        programs: &["postgres_exporter"],
        version: VersionDialect::PrometheusCommon,
        endpoint: EndpointDialect::WebListenAddress,
    },
    KnownAgent {
        agent: "collectd",
        programs: &["collectd"],
        version: VersionDialect::None,
        endpoint: EndpointDialect::NotInArguments,
    },
];

/// A known agent, and the spelling its binary was installed under on this box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InstalledAgent {
    pub known: &'static KnownAgent,
    /// The name to look the binary up by when asking it for its build.
    pub program: &'static str,
}

/// The agent a unit starts, if rastro knows it.
///
/// Matched on the final path component, so a binary installed somewhere unusual is still
/// recognised. Where it lives is recorded separately, and it is what decides whether rastro
/// is willing to run it.
pub fn agent_of(executable: &str) -> Option<InstalledAgent> {
    let installed = executable.rsplit('/').next()?;

    CATALOGUE.iter().find_map(|known| {
        known
            .programs
            .iter()
            .find(|&&program| program == installed)
            .map(|&program| InstalledAgent { known, program })
    })
}
