//! How the server is configured to let anybody in.

use std::collections::BTreeSet;

use rastro_collector::Observation;

use super::access_settings::AccessSettings;
use crate::collectors::ssh_access::value_objects::SettingValue;

/// The sshd settings that decide whether a key matters at all.
///
/// **Collected alongside the keys because either half is misleading without the other.** A
/// hundred authorized keys mean nothing if `PubkeyAuthentication` is `no`, and an empty
/// `authorized_keys` file means nothing if `PasswordAuthentication` is `yes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshServer {
    pub permit_root_login: SettingValue,
    pub password_authentication: SettingValue,
    pub public_key_authentication: SettingValue,
    /// The patterns sshd resolves a user's key files from, in its own order, which is the
    /// order it searches them in.
    pub authorized_keys_files: Vec<String>,
    /// **When this is not `none`, the file list below is not the whole answer**: sshd asks a
    /// program for a user's keys, and that program's output is not on the filesystem for
    /// rastro to read. Recording the setting is how the facet says so rather than quietly
    /// under-reporting who can log in.
    pub authorized_keys_command: SettingValue,
    /// What every account gets unless a `Match` block says otherwise: the baseline an
    /// account's overrides are found against, and not itself in the document, where the fields
    /// above already say it.
    pub access: AccessSettings,
    /// The `Match` criteria in the configuration that sshd could not decide for an account.
    ///
    /// **Where this is not empty, an account's overrides hold only for a connection none of
    /// those blocks covers.** sshd treats a block on an address or a host name as not matching
    /// when asked about an account alone, and says nothing, so this is how the facet says it.
    pub match_criteria_not_evaluated: BTreeSet<String>,
}

impl SshServer {
    /// The same server, with the criteria its account answers could not take into account.
    pub fn not_evaluating(self, criteria: BTreeSet<String>) -> Self {
        Self {
            match_criteria_not_evaluated: criteria,
            ..self
        }
    }
}

impl From<&SshServer> for Observation {
    fn from(server: &SshServer) -> Self {
        Observation::object([
            (
                "authorized_keys_command",
                Observation::from(&server.authorized_keys_command),
            ),
            (
                "authorized_keys_files",
                Observation::sequence(
                    server
                        .authorized_keys_files
                        .iter()
                        .map(|pattern| Observation::text(pattern.clone())),
                ),
            ),
            (
                "match_criteria_not_evaluated",
                Observation::sequence(
                    server
                        .match_criteria_not_evaluated
                        .iter()
                        .map(|criterion| Observation::text(criterion.clone())),
                ),
            ),
            (
                "password_authentication",
                Observation::from(&server.password_authentication),
            ),
            (
                "permit_root_login",
                Observation::from(&server.permit_root_login),
            ),
            (
                "public_key_authentication",
                Observation::from(&server.public_key_authentication),
            ),
        ])
    }
}
