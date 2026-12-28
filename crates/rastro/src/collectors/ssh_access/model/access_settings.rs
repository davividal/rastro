//! The settings that decide what one account may do once it is in.

use std::collections::BTreeMap;

use crate::collectors::ssh_access::value_objects::SettingValue;

/// The name the document gives `AuthorizedKeysFile`, which is read as well as compared.
pub const AUTHORIZED_KEYS_FILE: &str = "authorized_keys_file";

/// Every setting a `Match` block can change that bears on what an account may do, as one
/// account gets them.
///
/// Held whole for an account although only its differences reach the document, because finding
/// those needs both sides: what this account gets and what the server gives everyone.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccessSettings(BTreeMap<String, SettingValue>);

impl AccessSettings {
    pub fn new(settings: impl IntoIterator<Item = (String, SettingValue)>) -> Self {
        Self(settings.into_iter().collect())
    }

    /// One setting, by the name the document gives it.
    pub fn get(&self, name: &str) -> Option<&SettingValue> {
        self.0.get(name)
    }

    /// Every setting, by the name the document gives it, in that name's order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &SettingValue)> {
        self.0.iter().map(|(name, value)| (name.as_str(), value))
    }

    /// The patterns sshd resolves this account's key files from, in the order it searches
    /// them. Empty only where the setting itself is, which `sshd -T` never prints.
    pub fn authorized_keys_files(&self) -> Vec<String> {
        self.0
            .get(AUTHORIZED_KEYS_FILE)
            .map(|patterns| {
                patterns
                    .as_str()
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// What this account gets that the server does not give everyone.
    ///
    /// **Only the differences**, so an account no `Match` block touches is an empty object, and
    /// a block removed from the configuration shows in a diff as its overrides disappearing.
    pub fn overrides_of(&self, server_wide: &AccessSettings) -> BTreeMap<String, SettingValue> {
        self.0
            .iter()
            .filter(|(name, value)| server_wide.0.get(*name) != Some(*value))
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }
}
