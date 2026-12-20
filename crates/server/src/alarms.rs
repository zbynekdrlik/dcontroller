//! The venue's alarms (#259 step 5): what is wrong during a production,
//! with its start and its end.

use std::time::Duration;

pub mod judge;
pub mod production;
pub mod store;
pub mod track;

/// How long after the start a reader may take for its first answer: what
/// no reader has said by then counts as it stands.
pub const START: Duration = Duration::from_secs(120);
