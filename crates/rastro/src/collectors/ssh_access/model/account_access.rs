//! What one account may log in with, and what it may do once in.

use std::collections::BTreeMap;

use rastro_collector::Observation;

use super::authorized_key::AuthorizedKey;
use crate::collectors::ssh_access::value_objects::SettingValue;

/// One account's keys, and the settings a `Match` block gives it beyond the server's.
///
/// **The overrides are what an sftp-only account is.** Its keys look like anyone else's; what
/// confines it is a `ChrootDirectory` and a `ForceCommand` that only `sshd -T -C user=` reports,
/// and a block that has silently stopped applying shows here and nowhere else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountAccess {
    /// sshd's search order: the files in `AuthorizedKeysFile` order, then the lines in file
    /// order, because the first line that matches a key decides its options.
    pub keys: Vec<AuthorizedKey>,
    pub overrides: BTreeMap<String, SettingValue>,
}

impl From<&AccountAccess> for Observation {
    fn from(account: &AccountAccess) -> Self {
        Observation::object([
            (
                "keys",
                Observation::sequence(account.keys.iter().map(Observation::from)),
            ),
            (
                "overrides",
                Observation::object(
                    account
                        .overrides
                        .iter()
                        .map(|(name, value)| (name.as_str(), Observation::from(value))),
                ),
            ),
        ])
    }
}
