//! Who asked for a change, and when the request came in. Some changes wait
//! for their turn: the scenes' switch lock ([`crate::scenes::Scenes::hold`])
//! is held by a carried rename for up to [`REQUEST`], and longer with very
//! many rows. One whose turn comes when it could not end within its own
//! request any more is refused, with nothing sent: the page is told by then
//! that the server does not answer, and what ran afterwards would be a
//! change nobody expects.

use std::time::{Duration, Instant};

use tracing::warn;

/// How long a request may take: Cloudflare ends one at 100 s.
pub const REQUEST: Duration = Duration::from_secs(95);
/// What a change needs at most that reads its devices and writes once: a
/// scene's save or rename, an RX label's rename.
pub const ONE_WRITE: Duration = Duration::from_secs(15);

/// A change as it was asked for.
#[derive(Debug, Clone, Copy)]
pub struct Asked<'a> {
    pub user: &'a str,
    /// When the request came in, before it waited for its turn.
    pub since: Instant,
}

impl Asked<'_> {
    /// Refuses a change whose turn came too late to end in time, when it
    /// takes `needs` at most; `undone` says what that leaves.
    pub fn in_time(&self, needs: Duration, undone: &str) -> Result<(), String> {
        match late(self.since.elapsed(), needs, undone) {
            Some(m) => {
                warn!(user = %self.user, message = %m, "asked: refused, its turn came too late");
                Err(m)
            }
            None => Ok(()),
        }
    }
}

/// [`Asked::in_time`]'s refusal after `waited`.
fn late(waited: Duration, needs: Duration, undone: &str) -> Option<String> {
    (waited + needs > REQUEST).then(|| {
        format!(
            "waited {} s for another rename or a scene switch to end: {undone}",
            waited.as_secs()
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_that_leaves_too_little_of_the_request_is_refused() {
        let s = Duration::from_secs;
        assert_eq!(late(s(25), s(70), "nothing changed"), None);
        assert_eq!(
            late(s(26), s(70), "nothing changed, ask again").as_deref(),
            Some(
                "waited 26 s for another rename or a scene switch to end: nothing changed, ask again"
            )
        );
    }
}
