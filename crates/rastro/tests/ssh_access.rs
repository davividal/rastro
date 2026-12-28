//! Reading who can log in over ssh, without needing an `sshd` to run.
//!
//! Every account and every key below is invented. The box this was developed against carries
//! fifty-odd real people's authorized keys, and a fixture is a file in a public repository.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

mod support;

use rastro::collectors::ssh_access::{
    AccountAccess, SshAccess, SshAccessCollector, SshFiles, SshServer, Sshd, SshdConfiguration,
    authorized_keys, resolve,
};
use rastro_collector::{Collector, Presence};
use rastro_fingerprint::{Content, Observation, Scalar};
use support::fs_tree::scratch_tree;
use support::observation::{field, items_of, object_of};

/// The lines of `sshd -T` this collector reads, as the development box reports them.
const SSHD_DUMP: &str = "\
permitrootlogin without-password
pubkeyauthentication yes
passwordauthentication no
kbdinteractiveauthentication no
authenticationmethods any
authorizedkeyscommand none
authorizedkeyscommanduser none
authorizedkeysfile .ssh/authorized_keys .ssh/authorized_keys2
chrootdirectory none
forcecommand none
allowtcpforwarding yes
allowstreamlocalforwarding yes
allowagentforwarding yes
x11forwarding yes
gatewayports no
permittty yes
permittunnel no
permitopen any
permitlisten any
";

/// What OpenSSH 9.2 and 10.0 print for a member of the group in
/// `Match Group sftp` / `ChrootDirectory %h` / `ForceCommand internal-sftp` /
/// `AllowTcpForwarding no` / `AuthorizedKeysFile /etc/ssh/keys/%u`, the usual sftp-only setup.
fn sftp_dump(keys_directory: &Path) -> String {
    SSHD_DUMP
        .replace("chrootdirectory none", "chrootdirectory %h")
        .replace("forcecommand none", "forcecommand internal-sftp")
        .replace("allowtcpforwarding yes", "allowtcpforwarding no")
        .replace(
            "authorizedkeysfile .ssh/authorized_keys .ssh/authorized_keys2",
            &format!("authorizedkeysfile {}/%u", keys_directory.display()),
        )
}

/// A key body that is obviously not a real one, kept short so the fixtures stay readable.
const ED25519: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIExampleKeyBodyNotReal0000000000000";

fn server() -> SshServer {
    Sshd::parse(SSHD_DUMP).expect("this dump is well formed")
}

fn setting_of<'a>(server: &'a SshServer, name: &str) -> &'a str {
    server
        .access
        .get(name)
        .unwrap_or_else(|| panic!("no {name:?} setting"))
        .as_str()
}

fn tree(name: &str) -> PathBuf {
    scratch_tree(&format!("ssh-access-{name}"), &[])
}

fn fake_sshd(name: &str) -> Sshd {
    fake_sshd_answering(name, &format!("printf '%s' '{SSHD_DUMP}'\n"))
}

/// An sshd whose answer is `body`, a shell script that sees the arguments rastro passed.
fn fake_sshd_answering(name: &str, body: &str) -> Sshd {
    let root = tree(&format!("fake-sshd-{name}"));
    let script = root.join("sshd");
    fs::write(&script, format!("#!/bin/sh\n{body}")).expect("a writable script");
    let mut permissions = fs::metadata(&script).expect("metadata").permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o700);
    }
    fs::set_permissions(&script, permissions).expect("an executable script");
    Sshd::using(
        rastro::collectors::canonical_tool::CanonicalTool::located_in(
            "sshd",
            &[root.to_str().expect("utf-8 scratch path")],
        )
        .expect("the fake tool should be locatable"),
    )
}

fn files(sshd_name: &str, passwd: &Path) -> SshFiles {
    SshFiles::using(fake_sshd(sshd_name), passwd, configuration(sshd_name, &[]))
}

/// An ssh directory holding `sshd_config` and whatever else `files` names, relative to it.
fn configuration(name: &str, files: &[(&str, &str)]) -> SshdConfiguration {
    let directory = tree(&format!("etc-ssh-{name}"));
    fs::write(directory.join("sshd_config"), "Port 22\n").expect("a writable config");
    for (relative, contents) in files {
        let path = directory.join(relative);
        fs::create_dir_all(path.parent().expect("inside the directory"))
            .expect("a writable directory");
        fs::write(path, contents).expect("a writable file");
    }
    SshdConfiguration::in_directory(directory)
}

fn text(observation: &Observation) -> String {
    match observation.content() {
        Content::Scalar(Scalar::Text(value)) => value.clone(),
        other => panic!("expected text, got {other:?}"),
    }
}

#[test]
fn sshd_reads_the_settings_that_decide_whether_a_key_matters() {
    // Act
    let server = server();

    // Assert
    assert_eq!(setting_of(&server, "permit_root_login"), "without-password");
    assert_eq!(setting_of(&server, "password_authentication"), "no");
    assert_eq!(setting_of(&server, "public_key_authentication"), "yes");
    assert_eq!(setting_of(&server, "authorized_keys_command"), "none");
}

#[test]
fn sshd_keeps_permit_root_login_as_a_word_rather_than_a_boolean() {
    // Arrange: its four legal values are `yes`, `no`, `prohibit-password` and
    // `forced-commands-only`, and only the first two are booleans.
    let prohibited = SSHD_DUMP.replace("without-password", "prohibit-password");

    // Act
    let server = Sshd::parse(&prohibited).expect("well formed");

    // Assert: flattening this would erase the difference between root logging in with a key
    // and root not logging in at all.
    assert_eq!(
        setting_of(&server, "permit_root_login"),
        "prohibit-password"
    );
}

#[test]
fn sshd_reads_every_key_file_pattern_in_the_order_it_searches_them() {
    // Act
    let server = server();

    // Assert
    assert_eq!(
        server.access.authorized_keys_files(),
        [".ssh/authorized_keys", ".ssh/authorized_keys2"]
    );
}

#[test]
fn sshd_refuses_a_dump_missing_a_setting() {
    // Act: `sshd -T` prints all of them because it prints its own defaults, so a missing one
    // means the output is not what rastro believes.
    let result = Sshd::parse(&SSHD_DUMP.replace("passwordauthentication no\n", ""));

    // Assert
    let failure = result.expect_err("a missing setting must not be defaulted");
    assert!(
        failure.to_string().contains("passwordauthentication"),
        "the message must name the missing setting, got: {failure}"
    );
}

#[test]
fn keys_parses_a_line_with_no_options() {
    // Act
    let keys = authorized_keys::parse(&format!("ssh-ed25519 {ED25519} operator@laptop\n"))
        .expect("this file is well formed");

    // Assert
    assert_eq!(keys[0].key_type.as_str(), "ssh-ed25519");
    assert_eq!(keys[0].key.as_str(), ED25519);
    assert_eq!(keys[0].comment.as_str(), "operator@laptop");
    assert!(keys[0].options.is_empty());
}

#[test]
fn keys_parses_a_line_with_no_comment() {
    // Act: this has the same field count as an options-bearing key with one comment, which is
    // why the dialect is decided by looking at the first field rather than by counting.
    let keys = authorized_keys::parse(&format!("ssh-ed25519 {ED25519}\n")).expect("well formed");

    // Assert
    assert_eq!(keys[0].comment.as_str(), "");
    assert!(keys[0].options.is_empty());
}

#[test]
fn keys_parses_the_options_at_the_front_of_a_line() {
    // Act: an option disappearing is a privilege escalation that leaves the key untouched.
    let keys = authorized_keys::parse(&format!(
        "no-port-forwarding,no-agent-forwarding ssh-ed25519 {ED25519} operator@laptop\n"
    ))
    .expect("well formed");

    // Assert: sorted, so reordering a line does not read as a change.
    assert_eq!(
        keys[0]
            .options
            .iter()
            .map(|option| option.as_str())
            .collect::<Vec<&str>>(),
        ["no-agent-forwarding", "no-port-forwarding"]
    );
}

#[test]
fn keys_does_not_split_a_quoted_option_on_its_commas() {
    // Act: the same hazard the mount collector's option splitter has. A naive split invents
    // two options nobody authorised.
    let keys = authorized_keys::parse(&format!(
        "command=\"/usr/bin/thing --list a,b\",from=\"10.0.0.0/8\" ssh-ed25519 {ED25519} op\n"
    ))
    .expect("well formed");

    // Assert
    assert_eq!(
        keys[0]
            .options
            .iter()
            .map(|option| option.as_str())
            .collect::<Vec<&str>>(),
        [
            "command=\"/usr/bin/thing --list a,b\"",
            "from=\"10.0.0.0/8\""
        ]
    );
}

#[test]
fn keys_keeps_a_comment_with_spaces_in_it_whole() {
    // Act: OpenSSH does not tokenise the comment, so this is one comment and not three fields.
    let keys = authorized_keys::parse(&format!("ssh-ed25519 {ED25519} operator's laptop, 2026\n"))
        .expect("well formed");

    // Assert
    assert_eq!(keys[0].comment.as_str(), "operator's laptop, 2026");
}

#[test]
fn keys_skips_comments_and_blank_lines() {
    // Act
    let keys = authorized_keys::parse(&format!(
        "# a retired key\n\nssh-ed25519 {ED25519} operator@laptop\n"
    ))
    .expect("well formed");

    // Assert
    assert_eq!(keys.len(), 1);
}

#[test]
fn keys_refuses_a_line_with_no_key_after_its_type() {
    // Act
    let result = authorized_keys::parse("ssh-ed25519\n");

    // Assert
    assert!(result.is_err());
}

#[test]
fn a_failure_does_not_quote_a_whole_key_body() {
    // Act: a public key is not a secret, but an eighty-character blob on stderr buries the
    // reason the line failed.
    let long = "x".repeat(200);
    let failure = authorized_keys::parse(&format!("weird-option-list {long}"))
        .expect_err("a line with no key must fail")
        .to_string();

    // Assert
    assert!(
        failure.len() < 150,
        "the message must stay short: {failure}"
    );
    assert!(
        failure.contains("..."),
        "and say it was shortened: {failure}"
    );
}

#[test]
fn resolve_puts_a_relative_pattern_under_the_home_directory() {
    // Act: this is what makes the default `.ssh/authorized_keys` mean what everybody assumes.
    let path = resolve(
        ".ssh/authorized_keys",
        "operator",
        Path::new("/home/operator"),
    );

    // Assert
    assert_eq!(path, PathBuf::from("/home/operator/.ssh/authorized_keys"));
}

#[test]
fn resolve_uses_an_absolute_pattern_as_it_stands() {
    // Act: how a box that centralises keys works.
    let path = resolve(
        "/etc/ssh/authorized_keys/%u",
        "operator",
        Path::new("/home/operator"),
    );

    // Assert
    assert_eq!(path, PathBuf::from("/etc/ssh/authorized_keys/operator"));
}

#[test]
fn resolve_expands_the_home_token() {
    // Act
    let path = resolve("%h/.ssh/keys", "operator", Path::new("/home/operator"));

    // Assert
    assert_eq!(path, PathBuf::from("/home/operator/.ssh/keys"));
}

#[test]
fn read_accounts_finds_keys_across_every_pattern() {
    // Arrange: sshd searches both patterns, so a key in either counts.
    let root = tree("both-patterns");
    let home = root.join("home/operator");
    fs::create_dir_all(home.join(".ssh")).expect("a writable home");
    fs::write(
        home.join(".ssh/authorized_keys"),
        format!("ssh-ed25519 {ED25519} first\n"),
    )
    .expect("a writable file");
    fs::write(
        home.join(".ssh/authorized_keys2"),
        format!("ssh-rsa {ED25519} second\n"),
    )
    .expect("a writable file");
    let passwd = root.join("passwd");
    fs::write(
        &passwd,
        format!("operator:x:1000:1000::{}:/bin/sh\n", home.display()),
    )
    .expect("a writable passwd");

    // Act
    let files = files("both-patterns", &passwd);
    let accounts = files
        .read_accounts(&server())
        .expect("this tree is well formed");

    // Assert: in the order sshd searches them, because the first line that matches a key
    // is the one whose options apply.
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].0, "operator");
    let comments: Vec<&str> = accounts[0]
        .1
        .keys
        .iter()
        .map(|key| key.comment.as_str())
        .collect();
    assert_eq!(comments, ["first", "second"]);
}

#[test]
fn read_accounts_reports_only_accounts_that_have_a_key_file() {
    // Arrange: every system account would otherwise appear with an empty list, drowning the
    // handful that matter.
    let root = tree("only-with-keys");
    let home = root.join("home/operator");
    fs::create_dir_all(home.join(".ssh")).expect("a writable home");
    fs::write(
        home.join(".ssh/authorized_keys"),
        format!("ssh-ed25519 {ED25519} operator\n"),
    )
    .expect("a writable file");
    let passwd = root.join("passwd");
    fs::write(
        &passwd,
        format!(
            "operator:x:1000:1000::{}:/bin/sh\ndaemon:x:1:1::/nonexistent:/usr/sbin/nologin\n",
            home.display()
        ),
    )
    .expect("a writable passwd");

    // Act
    let files = files("only-with-keys", &passwd);
    let accounts = files.read_accounts(&server()).expect("well formed");

    // Assert
    assert_eq!(
        accounts
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<&str>>(),
        ["operator"]
    );
}

#[test]
fn read_translates_the_server_and_account_files_together() {
    let root = tree("read");
    let home = root.join("home/operator");
    fs::create_dir_all(home.join(".ssh")).expect("a writable home");
    fs::write(
        home.join(".ssh/authorized_keys"),
        format!("ssh-ed25519 {ED25519} operator\n"),
    )
    .expect("a writable file");
    let passwd = root.join("passwd");
    fs::write(
        &passwd,
        format!("operator:x:1000:1000::{}:/bin/sh\n", home.display()),
    )
    .expect("a writable passwd");

    let access = files("read", &passwd)
        .read()
        .expect("this tree is well formed");
    let observation = Observation::from(&access);

    assert_eq!(
        text(&field(
            &field(&observation, "server"),
            "authorized_keys_command"
        )),
        "none"
    );
    let operator = field(&field(&observation, "accounts"), "operator");
    assert_eq!(items_of(&field(&operator, "keys")).len(), 1);
}

#[test]
fn read_accounts_fails_on_a_home_it_is_not_allowed_to_enter() {
    // Arrange: `/root` is `0700`, so an unprivileged run cannot tell whether root has keys.
    // Only a missing file is absence; leaving root out would say it has none.
    use std::os::unix::fs::PermissionsExt;

    let root = tree("closed-home");
    let home = root.join("home/operator");
    fs::create_dir_all(home.join(".ssh")).expect("a writable home");
    let key_file = home.join(".ssh/authorized_keys");
    fs::write(&key_file, format!("ssh-ed25519 {ED25519} operator\n")).expect("a writable file");
    let passwd = root.join("passwd");
    fs::write(
        &passwd,
        format!("operator:x:1000:1000::{}:/bin/sh\n", home.display()),
    )
    .expect("a writable passwd");
    fs::set_permissions(&home, fs::Permissions::from_mode(0o000))
        .expect("a scratch directory this user owns");

    let reopened = fs::Permissions::from_mode(0o700);
    if fs::read(&key_file).is_ok() {
        // Root carries `CAP_DAC_OVERRIDE` and enters it regardless of the mode bits.
        fs::set_permissions(&home, reopened).expect("a scratch directory this user owns");
        eprintln!("skipped: this user enters a directory without the execute bit");
        return;
    }

    // Act
    let result = files("closed-home", &passwd).read_accounts(&server());

    fs::set_permissions(&home, reopened).expect("a scratch directory this user owns");

    // Assert
    let failure = result.expect_err("a key file behind a closed home must fail the read");
    assert!(
        failure
            .to_string()
            .starts_with(&format!("could not read {}", key_file.display())),
        "the message must name the key file, got: {failure}"
    );
}

#[test]
fn read_accounts_names_the_passwd_file_it_could_not_read() {
    let passwd = tree("missing-passwd").join("passwd");
    let failure = files("missing-passwd", &passwd)
        .read_accounts(&server())
        .expect_err("a missing passwd file is a failure");

    assert!(failure.to_string().contains(&passwd.display().to_string()));
}

#[test]
fn read_accounts_refuses_a_passwd_line_with_the_wrong_number_of_columns() {
    let root = tree("bad-passwd-columns");
    let passwd = root.join("passwd");
    fs::write(&passwd, "operator:x:1000\n").expect("a writable passwd");

    let failure = files("bad-passwd-columns", &passwd)
        .read_accounts(&server())
        .expect_err("a malformed passwd line must fail");

    assert!(
        failure
            .to_string()
            .contains("expected 7 colon-separated columns")
    );
}

#[test]
fn read_accounts_skips_passwd_entries_missing_an_account_or_home() {
    let root = tree("blank-passwd-fields");
    let home = root.join("home/operator");
    fs::create_dir_all(home.join(".ssh")).expect("a writable home");
    fs::write(
        home.join(".ssh/authorized_keys"),
        format!("ssh-ed25519 {ED25519} operator\n"),
    )
    .expect("a writable file");
    let passwd = root.join("passwd");
    fs::write(
        &passwd,
        format!(
            ":x:1:1::{}:/bin/sh\nblankhome:x:2:2:::/bin/sh\noperator:x:1000:1000::{}:/bin/sh\n",
            home.display(),
            home.display()
        ),
    )
    .expect("a writable passwd");

    let accounts = files("blank-passwd-fields", &passwd)
        .read_accounts(&server())
        .expect("well formed");

    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].0, "operator");
}

#[test]
fn read_accounts_names_the_key_file_that_failed_to_parse() {
    let root = tree("bad-key-file");
    let home = root.join("home/operator");
    fs::create_dir_all(home.join(".ssh")).expect("a writable home");
    let key_file = home.join(".ssh/authorized_keys");
    fs::write(&key_file, "ssh-ed25519\n").expect("a writable key file");
    let passwd = root.join("passwd");
    fs::write(
        &passwd,
        format!("operator:x:1000:1000::{}:/bin/sh\n", home.display()),
    )
    .expect("a writable passwd");

    let failure = files("bad-key-file", &passwd)
        .read_accounts(&server())
        .expect_err("a malformed key file must fail");

    assert!(
        failure
            .to_string()
            .contains(&key_file.display().to_string())
    );
}

#[test]
fn read_accounts_ignores_a_path_whose_parent_is_not_a_directory() {
    let root = tree("not-a-directory");
    let home = root.join("home/operator");
    fs::create_dir_all(&home).expect("a writable home");
    fs::write(home.join(".ssh"), "not a directory").expect("a writable file");
    let passwd = root.join("passwd");
    fs::write(
        &passwd,
        format!("operator:x:1000:1000::{}:/bin/sh\n", home.display()),
    )
    .expect("a writable passwd");

    let accounts = files("not-a-directory", &passwd)
        .read_accounts(&server())
        .expect("a not-a-directory key path is treated as absent");

    assert!(accounts.is_empty());
}

#[test]
fn read_accounts_fails_when_a_configured_key_path_is_a_directory() {
    let root = tree("key-directory");
    let key_directory = root.join("keys");
    fs::create_dir_all(&key_directory).expect("a writable directory");
    let passwd = root.join("passwd");
    fs::write(&passwd, "operator:x:1000:1000::/home/operator:/bin/sh\n")
        .expect("a writable passwd");
    let dump = SSHD_DUMP.replace(
        "authorizedkeysfile .ssh/authorized_keys .ssh/authorized_keys2",
        &format!("authorizedkeysfile {}", key_directory.display()),
    );
    let sshd = fake_sshd_answering("key-directory", &format!("printf '%s' '{dump}'\n"));

    let failure = SshFiles::using(sshd, &passwd, configuration("key-directory", &[]))
        .read_accounts(&server())
        .expect_err("a directory is not a readable key file");

    assert!(
        failure
            .to_string()
            .contains(&key_directory.display().to_string())
    );
}

#[test]
fn a_restricted_key_says_so_without_the_reader_counting_a_list() {
    // Arrange: whether a key is restricted at all is the question an auditor asks first.
    let keys = authorized_keys::parse(&format!(
        "restrict,command=\"/usr/bin/backup\" ssh-ed25519 {ED25519} backup\nssh-ed25519 {ED25519} plain\n"
    ))
    .expect("well formed");
    let restricted = Observation::from(&keys[0]);
    let unrestricted = Observation::from(&keys[1]);

    // Assert
    assert_eq!(
        field(&restricted, "restricted").content(),
        &Content::Scalar(Scalar::Boolean(true))
    );
    assert_eq!(
        field(&unrestricted, "restricted").content(),
        &Content::Scalar(Scalar::Boolean(false))
    );
}

#[test]
fn the_key_body_is_recorded_and_is_not_marked_sensitive() {
    // Arrange: the deliberate contrast with the accounts facet, which records no password
    // hash. A public key grants nothing to whoever holds it, and it *is* the access grant, so
    // a key swapped under an unchanged comment would otherwise be invisible.
    let keys =
        authorized_keys::parse(&format!("ssh-ed25519 {ED25519} operator\n")).expect("well formed");

    // Act
    let observation = Observation::from(&keys[0]);

    // Assert
    assert_eq!(text(&field(&observation, "key")), ED25519);
    assert_eq!(
        field(&observation, "key").sensitivity(),
        rastro_fingerprint::Sensitivity::Public
    );
}

#[test]
fn the_facet_holds_the_server_settings_beside_the_accounts() {
    // Arrange: a hundred keys mean nothing when `PubkeyAuthentication` is `no`.
    let access = SshAccess::new(server(), Vec::new()).expect("a server with no keyed accounts");

    // Act
    let observation = Observation::from(&access);

    // Assert
    assert_eq!(
        object_of(&observation)
            .into_iter()
            .map(|(key, _)| key)
            .collect::<Vec<String>>(),
        ["accounts", "server"]
    );
    assert_eq!(
        text(&field(
            &field(&observation, "server"),
            "password_authentication"
        )),
        "no"
    );
}

#[test]
fn the_server_records_every_access_setting_an_account_override_is_found_against() {
    // Arrange: `ForceCommand internal-sftp` set for everyone confines every account, and no
    // account's overrides can say so, since they hold only what differs from the server.
    let dump = SSHD_DUMP.replace("forcecommand none", "forcecommand internal-sftp");
    let server = Sshd::parse(&dump).expect("this dump is well formed");

    // Act
    let observation = Observation::from(&server);

    // Assert
    assert_eq!(text(&field(&observation, "force_command")), "internal-sftp");
    assert_eq!(
        object_of(&observation)
            .into_iter()
            .map(|(key, _)| key)
            .collect::<Vec<String>>(),
        [
            "allow_agent_forwarding",
            "allow_stream_local_forwarding",
            "allow_tcp_forwarding",
            "authentication_methods",
            "authorized_keys_command",
            "authorized_keys_command_user",
            "authorized_keys_files",
            "chroot_directory",
            "force_command",
            "gateway_ports",
            "kbd_interactive_authentication",
            "match_criteria_not_evaluated",
            "password_authentication",
            "permit_listen",
            "permit_open",
            "permit_root_login",
            "permit_tty",
            "permit_tunnel",
            "public_key_authentication",
            "x11_forwarding",
        ]
    );
}

#[test]
fn ssh_access_refuses_an_account_given_twice() {
    // Arrange: one account is one set of overrides, so two entries for it mean the caller
    // misread something, and keeping either would drop the other's keys.
    let account = || AccountAccess {
        keys: Vec::new(),
        overrides: BTreeMap::new(),
    };

    // Act
    let result = SshAccess::new(
        server(),
        vec![
            ("operator".to_owned(), account()),
            ("operator".to_owned(), account()),
        ],
    );

    // Assert
    let failure = result.expect_err("an account given twice is a misreading");
    assert!(
        failure.to_string().contains("operator"),
        "the message must name the account, got: {failure}"
    );
}

#[test]
fn presence_is_absent_without_an_sshd_rather_than_undetermined() {
    // Act & Assert: a box with no ssh server genuinely admits nobody over ssh, since the keys
    // in a home directory grant nothing with no daemon to honour them.
    assert_eq!(
        SshAccessCollector::reading(None).presence(),
        Presence::Absent
    );
}

#[test]
fn collect_fails_rather_than_reporting_no_access_without_an_sshd() {
    // Act & Assert
    assert!(SshAccessCollector::reading(None).collect().is_err());
}

/// An account with a key file under the server-wide pattern, in `home` under `root`.
fn keyed_home(root: &Path, account: &str) -> PathBuf {
    let home = root.join("home").join(account);
    fs::create_dir_all(home.join(".ssh")).expect("a writable home");
    fs::write(
        home.join(".ssh/authorized_keys"),
        format!("ssh-ed25519 {ED25519} {account}\n"),
    )
    .expect("a writable file");
    home
}

#[test]
fn read_records_the_settings_a_match_block_gives_one_account_and_not_another() {
    // Arrange: sshd answers for `sftpuser` with the sftp-only block applied, and for anyone
    // else with the server-wide settings, as `sshd -T -C user=` does.
    let root = tree("match-overrides");
    let keys = root.join("keys");
    fs::create_dir_all(&keys).expect("a writable keys directory");
    fs::write(
        keys.join("sftpuser"),
        format!("ssh-ed25519 {ED25519} sftp\n"),
    )
    .expect("a writable file");
    let operator = keyed_home(&root, "operator");
    let passwd = root.join("passwd");
    fs::write(
        &passwd,
        format!(
            "operator:x:1000:1000::{}:/bin/sh\nsftpuser:x:1001:1001::{}:/bin/false\n",
            operator.display(),
            root.join("chroot/sftpuser").display()
        ),
    )
    .expect("a writable passwd");
    let sftp = sftp_dump(&keys);
    let sshd = fake_sshd_answering(
        "match-overrides",
        &format!(
            "case \"$*\" in\n*user=sftpuser*) printf '%s' '{sftp}' ;;\n*) printf '%s' '{SSHD_DUMP}' ;;\nesac\n"
        ),
    );

    // Act
    let access = SshFiles::using(sshd, &passwd, configuration("match-overrides", &[]))
        .read()
        .expect("this tree is well formed");
    let accounts = field(&Observation::from(&access), "accounts");

    // Assert: what the block changes, and nothing the account shares with everyone.
    let overrides = object_of(&field(&field(&accounts, "sftpuser"), "overrides"));
    let named: Vec<(String, String)> = overrides
        .iter()
        .map(|(name, value)| (name.clone(), text(value)))
        .collect();
    assert_eq!(
        named,
        [
            ("allow_tcp_forwarding".to_owned(), "no".to_owned()),
            (
                "authorized_keys_file".to_owned(),
                format!("{}/%u", keys.display())
            ),
            ("chroot_directory".to_owned(), "%h".to_owned()),
            ("force_command".to_owned(), "internal-sftp".to_owned()),
        ]
    );
    assert!(object_of(&field(&field(&accounts, "operator"), "overrides")).is_empty());
}

#[test]
fn read_finds_keys_where_a_match_block_moved_the_accounts_key_file() {
    // Arrange: the key is only under the block's `AuthorizedKeysFile`, and the account's home
    // has no `.ssh` at all, so the server-wide pattern finds nothing.
    let root = tree("match-key-file");
    let keys = root.join("keys");
    fs::create_dir_all(&keys).expect("a writable keys directory");
    fs::write(
        keys.join("sftpuser"),
        format!("ssh-ed25519 {ED25519} sftp\n"),
    )
    .expect("a writable file");
    let passwd = root.join("passwd");
    fs::write(
        &passwd,
        format!(
            "sftpuser:x:1001:1001::{}:/bin/false\n",
            root.join("chroot/sftpuser").display()
        ),
    )
    .expect("a writable passwd");
    let sftp = sftp_dump(&keys);
    let sshd = fake_sshd_answering(
        "match-key-file",
        &format!(
            "case \"$*\" in\n*user=sftpuser*) printf '%s' '{sftp}' ;;\n*) printf '%s' '{SSHD_DUMP}' ;;\nesac\n"
        ),
    );

    // Act
    let access = SshFiles::using(sshd, &passwd, configuration("match-key-file", &[]))
        .read()
        .expect("this tree is well formed");

    // Assert
    let accounts = field(&Observation::from(&access), "accounts");
    let found = items_of(&field(&field(&accounts, "sftpuser"), "keys"));
    assert_eq!(found.len(), 1);
    assert_eq!(text(&field(&found[0], "comment")), "sftp");
}

#[test]
fn read_asks_sshd_about_each_account_by_name() {
    // Arrange: an sshd that refuses any invocation but the server-wide one and one for
    // `operator`, so a read that skipped the per-account question would still pass.
    let root = tree("asks-per-account");
    let operator = keyed_home(&root, "operator");
    let passwd = root.join("passwd");
    fs::write(
        &passwd,
        format!("operator:x:1000:1000::{}:/bin/sh\n", operator.display()),
    )
    .expect("a writable passwd");
    let asked = root.join("asked");
    let sshd = fake_sshd_answering(
        "asks-per-account",
        &format!(
            "printf '%s\\n' \"$*\" >> '{}'\nprintf '%s' '{SSHD_DUMP}'\n",
            asked.display()
        ),
    );

    // Act
    SshFiles::using(sshd, &passwd, configuration("asks-per-account", &[]))
        .read()
        .expect("this tree is well formed");

    // Assert
    let invocations = fs::read_to_string(&asked).expect("the fake sshd recorded its calls");
    assert_eq!(
        invocations.lines().collect::<Vec<&str>>(),
        ["-T", "-T -C user=operator"]
    );
}

#[test]
fn sshd_refuses_a_dump_missing_an_access_setting() {
    // Arrange: every setting the per-account comparison reads is one sshd prints
    // unconditionally, on 7.9, 9.2 and 10.0 alike.
    let dump = SSHD_DUMP.replace("chrootdirectory none\n", "");

    // Act
    let result = Sshd::parse_access_settings(&dump);

    // Assert
    let failure = result.expect_err("a dump without chrootdirectory is not one rastro knows");
    assert!(
        failure.to_string().contains("chrootdirectory"),
        "the message must name the missing setting, got: {failure}"
    );
}

#[test]
fn read_refuses_an_account_sshd_would_read_as_two_fields() {
    // Arrange: `-C` splits its specification on commas, so `user=a,b` names a user `a` and a
    // field `b`, and the answer would be about a different account.
    let root = tree("comma-account");
    let home = keyed_home(&root, "odd");
    let passwd = root.join("passwd");
    fs::write(
        &passwd,
        format!("odd,name:x:1000:1000::{}:/bin/sh\n", home.display()),
    )
    .expect("a writable passwd");

    // Act
    let result = files("comma-account", &passwd).read();

    // Assert
    let failure = result.expect_err("rastro cannot ask sshd about this account");
    assert!(
        failure.to_string().contains("odd,name"),
        "the message must name the account, got: {failure}"
    );
}

/// The criteria the facet reports sshd could not evaluate, for a configuration of `files`.
fn unevaluated(name: &str, files: &[(&str, &str)]) -> Vec<String> {
    let root = tree(&format!("criteria-{name}"));
    let passwd = root.join("passwd");
    fs::write(&passwd, "").expect("a writable passwd");
    let access = SshFiles::using(fake_sshd(name), &passwd, configuration(name, files))
        .read()
        .expect("this configuration is one rastro reads");

    items_of(&field(
        &field(&Observation::from(&access), "server"),
        "match_criteria_not_evaluated",
    ))
    .iter()
    .map(text)
    .collect()
}

fn refusal(name: &str, files: &[(&str, &str)]) -> String {
    let root = tree(&format!("criteria-{name}"));
    let passwd = root.join("passwd");
    fs::write(&passwd, "").expect("a writable passwd");

    SshFiles::using(fake_sshd(name), &passwd, configuration(name, files))
        .read()
        .expect_err("this configuration is one rastro refuses")
        .to_string()
}

#[test]
fn read_names_an_address_block_an_include_brings_in() {
    // Act: OpenSSH 9.2 and 10.0 treat `Match Address` as not matching when `-C` names no
    // address, exit zero and say nothing, so only the configuration can tell.
    let criteria = unevaluated(
        "address-in-include",
        &[
            ("sshd_config", "Include sshd_config.d/*.conf\n"),
            (
                "sshd_config.d/50-office.conf",
                "Match Address 10.0.0.0/8\n    PasswordAuthentication yes\n",
            ),
        ],
    );

    // Assert
    assert_eq!(criteria, ["address"]);
}

#[test]
fn read_names_nothing_when_every_block_is_one_sshd_evaluated() {
    // Act
    let criteria = unevaluated(
        "user-and-group",
        &[(
            "sshd_config",
            "Match Group sftp\n    ChrootDirectory %h\nMatch User backup\n    ForceCommand rrsync\n\
             Match All\n    X11Forwarding no\n",
        )],
    );

    // Assert
    assert!(criteria.is_empty(), "got {criteria:?}");
}

#[test]
fn read_reads_match_written_with_equals_signs_in_any_case() {
    // Act: sshd accepts `match=user bob host=x`, measured on 9.2 and 10.0.
    let criteria = unevaluated(
        "equals",
        &[(
            "sshd_config",
            "match=user bob HOST=*.example.com\n  Banner none\n",
        )],
    );

    // Assert
    assert_eq!(criteria, ["host"]);
}

#[test]
fn read_names_a_criterion_it_does_not_know_rather_than_assuming_sshd_evaluated_it() {
    // Act
    let criteria = unevaluated(
        "unknown",
        &[("sshd_config", "Match Frobnicate yes\n  Banner none\n")],
    );

    // Assert
    assert_eq!(criteria, ["frobnicate"]);
}

#[test]
fn read_names_every_criterion_once_in_a_fixed_order() {
    // Act
    let criteria = unevaluated(
        "several",
        &[(
            "sshd_config",
            "Match RDomain blue LocalPort 2222\n  Banner none\nMatch Host a LocalAddress 10.0.0.1 \
             Address 10.0.0.0/8\n  Banner none\nMatch Address 192.0.2.0/24\n  Banner none\n",
        )],
    );

    // Assert
    assert_eq!(
        criteria,
        ["address", "host", "localaddress", "localport", "rdomain"]
    );
}

#[test]
fn read_stops_a_match_line_at_a_comment() {
    // Act
    let criteria = unevaluated(
        "comment",
        &[(
            "sshd_config",
            "Match User bob # Address 10.0.0.0/8\n  Banner none\n",
        )],
    );

    // Assert
    assert!(criteria.is_empty(), "got {criteria:?}");
}

#[test]
fn read_passes_over_a_literal_include_that_is_not_there() {
    // Act: sshd itself ignores it, measured on 9.2 and 10.0.
    let criteria = unevaluated(
        "missing-include",
        &[("sshd_config", "Include /nonexistent/rastro-test.conf\n")],
    );

    // Assert
    assert!(criteria.is_empty(), "got {criteria:?}");
}

#[test]
fn read_refuses_an_include_that_never_ends() {
    // Act
    let failure = refusal("include-cycle", &[("sshd_config", "Include sshd_config\n")]);

    // Assert
    assert!(failure.contains("deeper"), "got: {failure}");
}

#[test]
fn read_refuses_an_include_with_a_bracket_expression() {
    // Act
    let failure = refusal(
        "include-brackets",
        &[("sshd_config", "Include conf.d/[a-m]*.conf\n")],
    );

    // Assert
    assert!(failure.contains("bracket"), "got: {failure}");
}

#[cfg(target_os = "linux")]
#[test]
fn read_refuses_an_include_that_is_a_fifo_rather_than_waiting_on_it() {
    // Arrange: read as root, a FIFO blocks the reader until someone writes to it.
    let configuration = configuration("include-fifo", &[("sshd_config", "Include fifo.conf\n")]);
    let fifo = configuration.directory().join("fifo.conf");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    let root = tree("criteria-include-fifo");
    let passwd = root.join("passwd");
    fs::write(&passwd, "").expect("a writable passwd");

    // Act
    let result = SshFiles::using(fake_sshd("include-fifo"), &passwd, configuration).read();

    // Assert
    let failure = result.expect_err("a FIFO is not a configuration file");
    assert!(failure.to_string().contains("fifo.conf"), "got: {failure}");
    assert!(
        failure.to_string().contains("not a regular file"),
        "got: {failure}"
    );
}

#[test]
fn read_refuses_an_included_file_past_the_bound_rather_than_reading_it_whole() {
    // Arrange: an include is a file anyone able to write the directory chooses the size of.
    let huge = "# padding\n".repeat(110_000);
    let configuration = configuration(
        "include-huge",
        &[("sshd_config", "Include huge.conf\n"), ("huge.conf", &huge)],
    );
    let root = tree("criteria-include-huge");
    let passwd = root.join("passwd");
    fs::write(&passwd, "").expect("a writable passwd");

    // Act
    let result = SshFiles::using(fake_sshd("include-huge"), &passwd, configuration).read();

    // Assert
    let failure = result.expect_err("a file past the bound is not read");
    assert!(failure.to_string().contains("huge.conf"), "got: {failure}");
    assert!(
        failure.to_string().contains("larger than"),
        "got: {failure}"
    );
}
