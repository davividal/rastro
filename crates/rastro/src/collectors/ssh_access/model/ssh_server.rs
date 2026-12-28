//! How the server is configured to let anybody in.

use std::collections::{BTreeMap, BTreeSet};

use rastro_collector::Observation;

use super::access_settings::{AUTHORIZED_KEYS_FILE, AccessSettings};

/// The name the document gives `AuthorizedKeysFile` once it is split into its patterns.
const AUTHORIZED_KEYS_FILES: &str = "authorized_keys_files";

const MATCH_CRITERIA_NOT_EVALUATED: &str = "match_criteria_not_evaluated";

/// The sshd settings that decide whether a key matters at all, and what an account may do.
///
/// **Collected alongside the keys because either half is misleading without the other.** A
/// hundred authorized keys mean nothing if `PubkeyAuthentication` is `no`, and an empty
/// `authorized_keys` file means nothing if `PasswordAuthentication` is `yes`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshServer {
    /// What every account gets unless a `Match` block says otherwise.
    ///
    /// **Every one of them is in the document**, found by review: an account's overrides hold
    /// only what differs from these, so `ForceCommand internal-sftp` set for everyone would
    /// otherwise confine every account and show nowhere. Where `authorized_keys_command` is not
    /// `none`, the key files are not the whole answer: sshd asks a program, whose output is not
    /// on the filesystem for rastro to read.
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
    /// The settings flat beside each other, sorted, with `AuthorizedKeysFile` as the list of
    /// patterns it is, in the order sshd searches them.
    fn from(server: &SshServer) -> Self {
        let mut entries: BTreeMap<&str, Observation> = server
            .access
            .iter()
            .filter(|(name, _)| *name != AUTHORIZED_KEYS_FILE)
            .map(|(name, value)| (name, Observation::from(value)))
            .collect();
        entries.insert(
            AUTHORIZED_KEYS_FILES,
            Observation::sequence(
                server
                    .access
                    .authorized_keys_files()
                    .into_iter()
                    .map(Observation::text),
            ),
        );
        entries.insert(
            MATCH_CRITERIA_NOT_EVALUATED,
            Observation::sequence(
                server
                    .match_criteria_not_evaluated
                    .iter()
                    .map(|criterion| Observation::text(criterion.clone())),
            ),
        );

        Observation::object(entries)
    }
}
