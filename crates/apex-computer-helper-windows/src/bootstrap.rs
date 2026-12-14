//! One bounded introduction over the daemon-owned inherited control stream.
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Read};
use std::path::PathBuf;

/// The most the daemon may send before the line. Anything longer is refused.
pub const BOOTSTRAP_LINE_LIMIT: usize = 64 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    /// The channel the daemon was built for. Must match this helper's channel.
    pub channel: String,
    /// The daemon's own executable path, as the daemon reports it.
    pub daemon_image: String,
    /// The daemon's process id, so the helper can name the peer later.
    pub daemon_pid: u32,
    /// A fresh token, so two turns from the same daemon never share authority.
    pub turn_token: String,
}

impl Bootstrap {
    #[cfg(test)]
    pub fn to_line(&self) -> Vec<u8> {
        let mut line = serde_json::to_vec(self).expect("bootstrap serialises");
        line.push(b'\n');
        line
    }

    /// Reads the bootstrap line and checks every field it can check itself.
    pub fn read_from(
        reader: &mut impl std::io::BufRead,
        expected_channel: &str,
        expected_daemon: &PathBuf,
    ) -> Result<Self, BootstrapError> {
        let mut line = String::new();
        let mut limited = reader.take(BOOTSTRAP_LINE_LIMIT as u64 + 1);
        let read = limited
            .read_line(&mut line)
            .map_err(|_| BootstrapError::Unreadable)?;
        if read == 0 {
            return Err(BootstrapError::Absent);
        }
        if read > BOOTSTRAP_LINE_LIMIT || !line.ends_with('\n') {
            return Err(BootstrapError::TooLong);
        }
        let bootstrap: Bootstrap =
            serde_json::from_str(line.trim_end()).map_err(|_| BootstrapError::Malformed)?;
        if bootstrap.channel != expected_channel {
            return Err(BootstrapError::WrongChannel);
        }
        // The daemon must be the file this helper ships beside, not merely a
        // process that says it is. Compare the form Windows reports.
        let reported = crate::pipe::normalise_image_path(&bootstrap.daemon_image);
        if reported != *expected_daemon {
            return Err(BootstrapError::WrongDaemon);
        }
        if bootstrap.daemon_pid == 0 {
            return Err(BootstrapError::WrongDaemon);
        }
        if !crate::auth::valid_token(&bootstrap.turn_token) {
            return Err(BootstrapError::WeakToken);
        }
        Ok(bootstrap)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootstrapError {
    /// The daemon did not write a bootstrap line at all.
    Absent,
    Unreadable,
    TooLong,
    Malformed,
    WrongChannel,
    WrongDaemon,
    WeakToken,
}

impl std::fmt::Display for BootstrapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Absent => "the daemon did not introduce itself on stdin",
            Self::Unreadable => "the daemon's introduction could not be read",
            Self::TooLong => "the daemon's introduction was longer than allowed",
            Self::Malformed => "the daemon's introduction was not valid JSON",
            Self::WrongChannel => "the daemon belongs to another release channel",
            Self::WrongDaemon => "the daemon is not the one installed beside this helper",
            Self::WeakToken => "the daemon's turn token is malformed",
        })
    }
}

impl std::error::Error for BootstrapError {}

#[cfg(test)]
mod tests {
    use super::*;

    fn expected() -> PathBuf {
        PathBuf::from(r"c:\program files\apex deck\apex-daemon.exe")
    }

    fn good() -> Bootstrap {
        Bootstrap {
            channel: "stable".into(),
            daemon_image: r"C:\Program Files\Apex Deck\apex-daemon.exe".into(),
            daemon_pid: 4242,
            turn_token: "a".repeat(64),
        }
    }

    fn read(
        bootstrap: &Bootstrap,
        channel: &str,
        daemon: &PathBuf,
    ) -> Result<Bootstrap, BootstrapError> {
        let mut cursor = std::io::Cursor::new(bootstrap.to_line());
        Bootstrap::read_from(&mut cursor, channel, daemon)
    }

    #[test]
    fn a_matching_introduction_is_accepted() {
        assert_eq!(read(&good(), "stable", &expected()).unwrap(), good());
    }

    #[test]
    fn the_other_channel_is_refused() {
        assert_eq!(
            read(&good(), "nightly", &expected()),
            Err(BootstrapError::WrongChannel)
        );
    }

    #[test]
    fn a_daemon_from_another_folder_is_refused() {
        let mut other = good();
        other.daemon_image = r"C:\Users\someone\Downloads\apex-daemon.exe".into();
        assert_eq!(
            read(&other, "stable", &expected()),
            Err(BootstrapError::WrongDaemon)
        );
    }

    #[test]
    fn a_short_token_is_refused() {
        let mut weak = good();
        weak.turn_token = "abc".into();
        assert_eq!(
            read(&weak, "stable", &expected()),
            Err(BootstrapError::WeakToken)
        );
    }

    #[test]
    fn nothing_on_stdin_is_refused() {
        let mut empty: &[u8] = b"";
        assert_eq!(
            Bootstrap::read_from(&mut empty, "stable", &expected()),
            Err(BootstrapError::Absent)
        );
    }

    #[test]
    fn an_unterminated_line_is_refused() {
        let mut line: &[u8] = br#"{"channel":"stable"}"#;
        assert_eq!(
            Bootstrap::read_from(&mut line, "stable", &expected()),
            Err(BootstrapError::TooLong)
        );
    }

    #[test]
    fn garbage_is_refused() {
        let mut line: &[u8] = b"not json\n";
        assert_eq!(
            Bootstrap::read_from(&mut line, "stable", &expected()),
            Err(BootstrapError::Malformed)
        );
    }
}
