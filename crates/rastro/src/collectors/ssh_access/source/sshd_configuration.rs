//! The `Match` criteria an sshd configuration uses, read from its files.
//!
//! **The one thing read from the configuration rather than asked of sshd**, and only because
//! sshd will not say it. `sshd -T -C user=` evaluates `User` and `Group` blocks; a block on the
//! client's address or name it treats as not matching, exits zero and prints nothing about it,
//! measured on OpenSSH 9.2 and 10.0. Without this, an account's overrides would be reported as
//! settled when a connection from the right address gets different ones. Settings are never
//! read here: those come from sshd, which resolved them.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use rastro_collector::CollectionError;

use crate::collectors::file_glob;

/// Where sshd keeps its configuration, and what a relative `Include` resolves against.
const SSH_DIRECTORY: &str = "/etc/ssh";

/// The file `sshd -T` reads when not told otherwise.
const CONFIGURATION_FILE: &str = "sshd_config";

/// The most of one configuration file that is read: Debian's whole `sshd_config` is 3 KiB.
const MOST_READ: u64 = 1024 * 1024;

/// How deep sshd follows `Include`: `READCONF_MAX_DEPTH`, which a file including itself reaches.
const MOST_NESTED: usize = 16;

/// The criteria `sshd -T -C user=` decides for itself, so a block on them is already applied.
const EVALUATED: [&str; 5] = ["all", "group", "invalid-user", "user", "version"];

/// The criteria that take no pattern after them.
const WITHOUT_PATTERN: [&str; 2] = ["all", "invalid-user"];

/// What starts a comment: a whole line, or the rest of one from a token beginning with it.
const COMMENT: char = '#';

/// An sshd configuration, as files rastro can read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshdConfiguration {
    directory: PathBuf,
}

impl SshdConfiguration {
    /// The configuration `sshd -T` reads on this host.
    pub fn system() -> Self {
        Self::in_directory(SSH_DIRECTORY)
    }

    /// The same in a directory the caller chose, holding `sshd_config`.
    pub fn in_directory(directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// The criteria of every `Match` block that `sshd -T -C user=` cannot decide.
    ///
    /// **A criterion rastro does not know is among them**, rather than assumed decided: a newer
    /// sshd adding one is exactly the case where guessing would report an account's settings as
    /// settled when they are not.
    pub fn unevaluated_match_criteria(&self) -> Result<BTreeSet<String>, CollectionError> {
        let criteria = self.criteria_in(&self.directory.join(CONFIGURATION_FILE), 0)?;

        Ok(criteria
            .into_iter()
            .filter(|criterion| !EVALUATED.contains(&criterion.as_str()))
            .collect())
    }

    /// Every criterion the `Match` lines of `file`, and of what it includes, name.
    fn criteria_in(&self, file: &Path, depth: usize) -> Result<BTreeSet<String>, CollectionError> {
        if depth > MOST_NESTED {
            return Err(CollectionError::new(format!(
                "{} is included deeper than sshd's {MOST_NESTED} levels, so sshd refuses this \
                 configuration",
                file.display()
            )));
        }
        let text = text_of(file).map_err(|error| {
            CollectionError::new(format!("could not read {}: {error}", file.display()))
        })?;

        let mut criteria = BTreeSet::new();
        for line in text.lines() {
            let Some((keyword, arguments)) = directive(line) else {
                continue;
            };
            match keyword.as_str() {
                "match" => criteria.extend(match_criteria(&arguments)),
                "include" => {
                    for argument in &arguments {
                        for included in self.included(argument)? {
                            criteria.extend(self.criteria_in(&included, depth + 1)?);
                        }
                    }
                }
                _ => {}
            }
        }

        Ok(criteria)
    }

    /// The files one `Include` argument names.
    ///
    /// Relative to the ssh directory rather than to the including file. A literal path that is
    /// not there is passed over, as sshd passes over it, measured on 9.2 and 10.0.
    fn included(&self, argument: &str) -> Result<Vec<PathBuf>, CollectionError> {
        let path = self.directory.join(argument);
        if file_glob::is_pattern(&path) {
            return file_glob::matching(&path);
        }

        Ok(match path.exists() {
            true => vec![path],
            false => Vec::new(),
        })
    }
}

/// A line's lower-cased keyword and its arguments, or `None` for a blank line or a comment.
///
/// The keyword ends at whitespace or `=`, as sshd's does, so `Match=User x` and `match user x`
/// are the same line.
fn directive(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim_start();
    if line.is_empty() || line.starts_with(COMMENT) {
        return None;
    }
    let end = line
        .find(|character: char| character.is_whitespace() || character == '=')
        .unwrap_or(line.len());
    let (keyword, rest) = line.split_at(end);
    let rest = rest.trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest);

    Some((keyword.to_ascii_lowercase(), arguments(rest)))
}

/// The arguments on a line: split on whitespace, quotes removed, stopped at a comment.
fn arguments(rest: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;

    for character in rest.chars() {
        match quote {
            Some(open) if character == open => quote = None,
            Some(_) => current.push(character),
            None if character == '"' || character == '\'' => {
                quote = Some(character);
                started = true;
            }
            None if character.is_whitespace() => {
                if started {
                    found.push(std::mem::take(&mut current));
                    started = false;
                }
            }
            None if character == COMMENT && !started => break,
            None => {
                current.push(character);
                started = true;
            }
        }
    }
    if started {
        found.push(current);
    }

    found
}

/// The criteria one `Match` line names, lower-cased.
///
/// `User=bob` is split as sshd splits it, and a criterion is told from its pattern by position,
/// so an account called `address` is not mistaken for the criterion.
fn match_criteria(arguments: &[String]) -> Vec<String> {
    let tokens: Vec<&str> = arguments
        .iter()
        .flat_map(|argument| argument.splitn(2, '='))
        .filter(|token| !token.is_empty())
        .collect();

    let mut criteria = Vec::new();
    let mut position = 0;
    while let Some(token) = tokens.get(position) {
        let criterion = token.to_ascii_lowercase();
        position += match WITHOUT_PATTERN.contains(&criterion.as_str()) {
            true => 1,
            false => 2,
        };
        criteria.push(criterion);
    }

    criteria
}

/// A configuration file's text, bounded, and only where it is a regular file.
///
/// Not [`read_inside`](crate::collectors::inside_root::read_inside), found by running on
/// OpenSSH 7.9's Debian 10: it needs `openat2`, which a kernel before 5.6 lacks, and the whole
/// facet failed there over a scan that only qualifies it. Nothing here needs resolving inside
/// another root, since the files are the host's own. The type is checked on the opened file,
/// and `O_NONBLOCK` keeps a FIFO from holding the open, so the read is the file that was checked.
fn text_of(file: &Path) -> std::io::Result<String> {
    if !fs::metadata(file)?.is_file() {
        return Err(std::io::Error::other("it is not a regular file"));
    }
    let opened = File::options()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY | libc::O_CLOEXEC)
        .open(file)?;
    if !opened.metadata()?.is_file() {
        return Err(std::io::Error::other("it is not a regular file"));
    }
    let mut text = String::new();
    opened.take(MOST_READ + 1).read_to_string(&mut text)?;
    match u64::try_from(text.len()).is_ok_and(|length| length <= MOST_READ) {
        true => Ok(text),
        false => Err(std::io::Error::other(format!(
            "it is larger than {MOST_READ} bytes"
        ))),
    }
}
