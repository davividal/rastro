//! Who can log in to this box, and how.

use std::collections::BTreeMap;

use rastro_collector::{CollectionError, Observation};

use super::account_access::AccountAccess;
use super::ssh_server::SshServer;

/// The server's settings and every account's keys and overrides.
///
/// Accounts are keyed by name, and an account with a readable key file but nothing in it is
/// present with an empty list — which is not the same as an account with no key file at all,
/// and the latter is simply not an account here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshAccess {
    server: SshServer,
    accounts: BTreeMap<String, AccountAccess>,
}

impl SshAccess {
    /// Refuses an account given twice: it has one set of overrides, so a second entry means the
    /// caller misread something, and keeping either would drop the other's keys.
    pub fn new(
        server: SshServer,
        accounts: impl IntoIterator<Item = (String, AccountAccess)>,
    ) -> Result<Self, CollectionError> {
        let mut filed = BTreeMap::new();

        for (account, access) in accounts {
            if filed.contains_key(&account) {
                return Err(CollectionError::new(format!(
                    "the account {account:?} was read twice, so its ssh access was misread"
                )));
            }
            filed.insert(account, access);
        }

        Ok(Self {
            server,
            accounts: filed,
        })
    }

    pub fn server(&self) -> &SshServer {
        &self.server
    }

    pub fn accounts(&self) -> &BTreeMap<String, AccountAccess> {
        &self.accounts
    }
}

impl From<&SshAccess> for Observation {
    fn from(access: &SshAccess) -> Self {
        Observation::object([
            (
                "accounts",
                Observation::object(
                    access
                        .accounts()
                        .iter()
                        .map(|(account, keys)| (account.as_str(), Observation::from(keys))),
                ),
            ),
            ("server", Observation::from(access.server())),
        ])
    }
}
