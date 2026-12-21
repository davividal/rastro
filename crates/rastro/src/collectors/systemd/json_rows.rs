//! Reading one of `systemctl`'s JSON arrays.

use rastro_collector::CollectionError;
use serde::de::DeserializeOwned;

/// How much of a refused answer the message quotes: enough to recognise a table's header.
const QUOTED_CHARACTERS: usize = 80;

/// Decodes what `systemctl <subcommand> --output=json` printed into its rows.
///
/// **A systemd without JSON output does not refuse the flag.** systemd 241, Debian 10's,
/// accepts `--output=json` on `list-units`, prints its usual table and exits zero, so the only
/// sign is that the answer is not JSON. Saying so, and quoting the line it printed instead,
/// is the difference between a reason and `expected value at line 1 column 1`.
pub fn json_rows<T: DeserializeOwned>(
    output: &str,
    subcommand: &str,
) -> Result<Vec<T>, CollectionError> {
    serde_json::from_str(output).map_err(|error| {
        let answer = output.trim_start();
        let reason = if answer.is_empty() {
            "printed nothing".to_owned()
        } else if answer.starts_with(['[', '{']) {
            format!("printed JSON that could not be read: {error}")
        } else {
            format!(
                "printed text rather than JSON, so this systemd ignores `--output=json`; \
                 it began {:?}",
                first_line(answer)
            )
        };

        CollectionError::new(format!("`systemctl {subcommand}` {reason}"))
    })
}

/// The answer's first line with its column padding collapsed, cut to a quotable length.
fn first_line(answer: &str) -> String {
    let line = answer.lines().next().unwrap_or_default();

    line.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(QUOTED_CHARACTERS)
        .collect()
}
