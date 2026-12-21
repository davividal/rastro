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

const PERMIT_ROOT_LOGIN: &str = "permitrootlogin";
const PASSWORD_AUTHENTICATION: &str = "passwordauthentication";
const PUBLIC_KEY_AUTHENTICATION: &str = "pubkeyauthentication";
const AUTHORIZED_KEYS_FILE: &str = "authorizedkeysfile";
const AUTHORIZED_KEYS_COMMAND: &str = "authorizedkeyscommand";

/// One setting compared across accounts: sshd's name for it, and the document's.
struct AccessSetting {
    sshd: &'static str,
    document: &'static str,
}

/// The settings a `Match` block can change that decide what an account may do once in.
///
/// **Measured, not listed from the manual:** each one is printed by `sshd -T` on OpenSSH 7.9,
/// 9.2 and 10.0, which is what lets [`Sshd::parse_access_settings`] require every one.
/// `ChallengeResponseAuthentication` is the one left out, because 9.2 stopped printing it.
const ACCESS_SETTINGS: [AccessSetting; 19] = [
    AccessSetting {
        sshd: "allowagentforwarding",
        document: "allow_agent_forwarding",
    },
    AccessSetting {
        sshd: "allowstreamlocalforwarding",
        document: "allow_stream_local_forwarding",
    },
    AccessSetting {
        sshd: "allowtcpforwarding",
        document: "allow_tcp_forwarding",
    },
    AccessSetting {
        sshd: "authenticationmethods",
        document: "authentication_methods",
    },
    AccessSetting {
        sshd: "authorizedkeyscommand",
        document: "authorized_keys_command",
    },
    AccessSetting {
        sshd: "authorizedkeyscommanduser",
        document: "authorized_keys_command_user",
    },
    AccessSetting {
        sshd: "authorizedkeysfile",
        document: "authorized_keys_file",
    },
    AccessSetting {
        sshd: "chrootdirectory",
        document: "chroot_directory",
    },
    AccessSetting {
        sshd: "forcecommand",
        document: "force_command",
    },
    AccessSetting {
        sshd: "gatewayports",
        document: "gateway_ports",
    },
    AccessSetting {
        sshd: "kbdinteractiveauthentication",
        document: "kbd_interactive_authentication",
    },
    AccessSetting {
        sshd: "passwordauthentication",
        document: "password_authentication",
    },
    AccessSetting {
        sshd: "permitlisten",
        document: "permit_listen",
    },
    AccessSetting {
        sshd: "permitopen",
        document: "permit_open",
    },
    AccessSetting {
        sshd: "permitrootlogin",
        document: "permit_root_login",
    },
    AccessSetting {
        sshd: "permittty",
        document: "permit_tty",
    },
    AccessSetting {
        sshd: "permittunnel",
        document: "permit_tunnel",
    },
    AccessSetting {
        sshd: "pubkeyauthentication",
        document: "public_key_authentication",
    },
    AccessSetting {
        sshd: "x11forwarding",
        document: "x11_forwarding",
    },
];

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
        let settings = settings_of(dump);

        Ok(SshServer {
            permit_root_login: setting(&settings, PERMIT_ROOT_LOGIN)?,
            password_authentication: setting(&settings, PASSWORD_AUTHENTICATION)?,
            public_key_authentication: setting(&settings, PUBLIC_KEY_AUTHENTICATION)?,
            // Whitespace-separated, and the order is the order sshd searches them in.
            authorized_keys_files: field(&settings, AUTHORIZED_KEYS_FILE)?
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
            authorized_keys_command: setting(&settings, AUTHORIZED_KEYS_COMMAND)?,
            access: access_settings(&settings)?,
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
        .map(|named| Ok((named.document.to_owned(), setting(settings, named.sshd)?)))
        .collect::<Result<Vec<_>, CollectionError>>()?;

    Ok(AccessSettings::new(values))
}

fn field<'a>(
    settings: &BTreeMap<&'a str, &'a str>,
    name: &str,
) -> Result<&'a str, CollectionError> {
    settings.get(name).copied().ok_or_else(|| {
        CollectionError::new(format!(
            "`{PROGRAM} {TEST_MODE}` reported no {name:?} setting"
        ))
    })
}

fn setting(settings: &BTreeMap<&str, &str>, name: &str) -> Result<SettingValue, CollectionError> {
    SettingValue::new(field(settings, name)?, "sshd setting")
}
