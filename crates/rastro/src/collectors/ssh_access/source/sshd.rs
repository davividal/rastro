//! The `sshd -T` interface.
//!
//! `sshd -T` prints every setting with every drop-in already applied, one `name value` pair per
//! line, with the names lower-cased. It is OpenSSH's own configuration dump, so this is the
//! effective-state source `design.md` asks for rather than a read of `sshd_config` and its
//! includes.
//!
//! **A `Match` block applies only to a connection, so plain `-T` leaves every one out.**
//! `-T -C user=<account>` asks what one account gets, with each `User` and `Group` block
//! evaluated, which is the only way the settings that confine an sftp-only account are seen.

use std::collections::{BTreeMap, BTreeSet};

use rastro_collector::CollectionError;

use crate::collectors::canonical_tool::CanonicalTool;
use crate::collectors::ssh_access::model::{AccessSettings, SshServer};
use crate::collectors::ssh_access::value_objects::SettingValue;

const PROGRAM: &str = "sshd";

/// Dump the effective configuration and exit.
const TEST_MODE: &str = "-T";

/// Describe the connection the dump is for, as comma-separated `name=value` fields.
const CONNECTION: &str = "-C";

/// What `-C` splits its fields on, so an account name holding one cannot be asked about.
const FIELD_SEPARATOR: char = ',';

/// The settings a `Match` block can change that decide what an account may do once in, by the
/// names the document gives them. sshd's own name is the same without underscores, but for
/// [`PUBLIC_KEY_AUTHENTICATION`].
///
/// **Measured, not listed from the manual:** each one is printed by `sshd -T` on OpenSSH 7.9,
/// 9.2 and 10.0, which is what lets [`Sshd::parse_access_settings`] require every one.
/// `ChallengeResponseAuthentication` is the one left out, because 9.2 stopped printing it.
const ACCESS_SETTINGS: [&str; 19] = [
    "allow_agent_forwarding",
    "allow_stream_local_forwarding",
    "allow_tcp_forwarding",
    "authentication_methods",
    "authorized_keys_command",
    "authorized_keys_command_user",
    "authorized_keys_file",
    "chroot_directory",
    "force_command",
    "gateway_ports",
    "kbd_interactive_authentication",
    "password_authentication",
    "permit_listen",
    "permit_open",
    "permit_root_login",
    "permit_tty",
    "permit_tunnel",
    "public_key_authentication",
    "x11_forwarding",
];

/// The one setting the document names in full where sshd abbreviates it to `pubkey`.
const PUBLIC_KEY_AUTHENTICATION: &str = "public_key_authentication";
const PUBLIC_KEY_AUTHENTICATION_IN_SSHD: &str = "pubkeyauthentication";

/// The ssh server's effective configuration, as a source rastro can read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sshd {
    tool: CanonicalTool,
}

impl Sshd {
    /// Finds `sshd`, or reports that this host does not run one.
    pub fn detect() -> Option<Self> {
        CanonicalTool::located(PROGRAM).map(Self::using)
    }

    /// The same over a tool the caller located.
    pub fn using(tool: CanonicalTool) -> Self {
        Self { tool }
    }

    pub fn tool(&self) -> &CanonicalTool {
        &self.tool
    }

    /// What the server gives every account, with no `Match` block applied.
    pub fn read(&self) -> Result<SshServer, CollectionError> {
        Self::parse(&self.tool.run(&[TEST_MODE])?)
    }

    /// What one account gets, with every `User` and `Group` block evaluated for it.
    pub fn read_for(&self, account: &str) -> Result<AccessSettings, CollectionError> {
        if account.contains(FIELD_SEPARATOR) {
            return Err(CollectionError::new(format!(
                "the account {account:?} cannot be named to `{PROGRAM} {TEST_MODE} {CONNECTION}`, \
                 which splits its fields on {FIELD_SEPARATOR:?}"
            )));
        }
        let connection = format!("user={account}");

        Self::parse_access_settings(&self.tool.run(&[TEST_MODE, CONNECTION, &connection])?)
    }

    /// Translates the dump into the model.
    ///
    /// Separate from [`Self::read`] so the whole translation is exercised from a fixture, with
    /// no sshd to run.
    ///
    /// **Every setting read here is required.** `sshd -T` prints all of them unconditionally
    /// because it prints its own defaults, so a missing one means the output is not what rastro
    /// believes. Defaulting `passwordauthentication` would be a claim about whether the box
    /// accepts passwords.
    pub fn parse(dump: &str) -> Result<SshServer, CollectionError> {
        Ok(SshServer {
            access: Self::parse_access_settings(dump)?,
            match_criteria_not_evaluated: BTreeSet::new(),
        })
    }

    /// The settings an account's overrides are found among, every one of them required.
    pub fn parse_access_settings(dump: &str) -> Result<AccessSettings, CollectionError> {
        access_settings(&settings_of(dump))
    }
}

fn settings_of(dump: &str) -> BTreeMap<&str, &str> {
    dump.lines()
        .filter_map(|line| line.trim().split_once(char::is_whitespace))
        .map(|(name, value)| (name.trim(), value.trim()))
        .collect()
}

fn access_settings(settings: &BTreeMap<&str, &str>) -> Result<AccessSettings, CollectionError> {
    let values = ACCESS_SETTINGS
        .iter()
        .map(|document| {
            Ok((
                (*document).to_owned(),
                setting(settings, &sshd_name(document))?,
            ))
        })
        .collect::<Result<Vec<_>, CollectionError>>()?;

    Ok(AccessSettings::new(values))
}

fn setting(settings: &BTreeMap<&str, &str>, name: &str) -> Result<SettingValue, CollectionError> {
    let value = settings.get(name).ok_or_else(|| {
        CollectionError::new(format!(
            "`{PROGRAM} {TEST_MODE}` reported no {name:?} setting"
        ))
    })?;
    SettingValue::new(*value, "sshd setting")
}

/// The name `sshd -T` prints a setting under, from the one the document gives it.
fn sshd_name(document: &str) -> String {
    match document {
        PUBLIC_KEY_AUTHENTICATION => PUBLIC_KEY_AUTHENTICATION_IN_SSHD.to_owned(),
        _ => document.replace('_', ""),
    }
}
