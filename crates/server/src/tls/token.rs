//! The Cloudflare API token the ACME keeper writes its DNS-01 records with
//! (#247): one line in `[tls] token_file` (`/etc/dcontroller/acme.token`,
//! root:dcontroller 0640, put there by airuleset), read at each attempt, so
//! a token put there while the server runs is used at its next attempt.
//! Never in the config, never logged. It needs `Zone > DNS > Edit` (and
//! Zone Read) on the zone of the `[tls]` name.

use std::io;
use std::path::Path;

/// The longest token accepted (Cloudflare's are 40 to about 60 characters).
pub const MAX_TOKEN_LEN: usize = 256;

/// A Cloudflare API token. Its `Debug` never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct CfToken(String);

impl CfToken {
    /// The value, for the `Authorization` header only.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for CfToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CfToken(..)")
    }
}

/// Whether `token` looks like a Cloudflare API token: letters, digits, `_`
/// and `-`, 20 to [`MAX_TOKEN_LEN`] characters.
pub fn is_token_shaped(token: &str) -> bool {
    (20..=MAX_TOKEN_LEN).contains(&token.len())
        && token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// The token in `path`: `Ok(None)` when the file is not there; an error
/// (naming the file, never its content) when it cannot be read or holds no
/// token.
pub fn load(path: &Path) -> Result<Option<CfToken>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("reading {}: {e}", path.display())),
    };
    match String::from_utf8(bytes) {
        Ok(text) if is_token_shaped(text.trim()) => Ok(Some(CfToken(text.trim().to_owned()))),
        _ => Err(format!(
            "{} does not hold a Cloudflare API token (one line of 20 to 256 letters, digits, `_` or `-`)",
            path.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Low-entropy test values: a token-shaped literal in a test would read as
    // a leaked credential to a secret scan.
    fn token() -> String {
        format!("{}_{}", "t".repeat(20), "x".repeat(4))
    }

    #[test]
    fn a_token_file_holds_one_line_of_token_characters() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("acme.token");
        assert_eq!(load(&path).unwrap(), None, "none set yet");
        std::fs::write(&path, format!("  {}\r\n", token())).unwrap();
        assert_eq!(load(&path).unwrap().unwrap().expose(), token());
        for bad in [
            "",
            "\n",
            "sssssssssssssssssss\n",
            "has space in it aaaaaaaaaa\n",
            "\"qqqqqqqqqqqqqqqqqqqqqqqq\"\n",
            "two\nlines-aaaaaaaaaaaaaaaaaaaaa\n",
        ] {
            std::fs::write(&path, bad).unwrap();
            let error = load(&path).unwrap_err();
            assert!(
                error.contains("does not hold a Cloudflare API token"),
                "{bad:?}: {error}"
            );
            assert!(error.starts_with(&path.display().to_string()), "{error}");
        }
        std::fs::write(&path, [0xff; 30]).unwrap();
        assert!(load(&path).is_err(), "not UTF-8");
        assert!(is_token_shaped(&"a".repeat(20)));
        assert!(!is_token_shaped(&"a".repeat(19)));
        assert!(is_token_shaped(&"a".repeat(256)));
        assert!(!is_token_shaped(&"a".repeat(257)));
        assert!(is_token_shaped(&format!(
            "cfat_{}-{}",
            "a".repeat(10),
            "B".repeat(10)
        )));
    }

    #[test]
    fn a_file_that_cannot_be_read_is_an_error_not_a_missing_token() {
        let dir = tempfile::tempdir().unwrap();
        // A folder where the file should be.
        let error = load(dir.path()).unwrap_err();
        assert!(error.starts_with("reading "), "{error}");
    }

    #[test]
    fn debug_and_errors_never_show_the_token() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("acme.token");
        std::fs::write(&path, token()).unwrap();
        let loaded = load(&path).unwrap().unwrap();
        assert_eq!(format!("{loaded:?}"), "CfToken(..)");
        let odd = format!("{} {}", token(), token());
        std::fs::write(&path, &odd).unwrap();
        assert!(!load(&path).unwrap_err().contains(&token()));
    }
}
