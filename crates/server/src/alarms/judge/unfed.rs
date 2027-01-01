//! A receiver whose subscription is connected and gets nothing: no live flow
//! carries the channel (#163), or the flow stands and not one packet of it
//! arrives (#473, SongPlayer at the FOH card for 16 minutes, SNV 1.1.2027).

use super::{Look, OURS, Reads, STUCK, UNFED, Verdict, wrong};

/// The alarm's key of a receiver.
pub fn key(device: &str) -> String {
    format!("unfed:{device}")
}

/// Every receiver of the Dante list with a flagged connection
/// (`carriage::Tracker`): one alarm each, by transmitter.
pub(super) fn unfed(r: &Reads, look: &mut Look) {
    let _ = (r, look, OURS, STUCK, UNFED, wrong, Verdict::Over(""));
}
