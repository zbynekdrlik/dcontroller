//! How much audio each dstack device lost since its start (#340), as the
//! device itself counts it (dstack #673, `info::loss_figures`).

use serde::{Deserialize, Serialize};

/// `GET /api/losses`: every dstack device's newest loss figures. A device
/// that does not answer the request (no dstack device, a dstack before
/// v0.6.332, one gone quiet) is not listed.
///
/// What was lost in a window is the difference of two reads of one device:
///
/// - `run_start_unix_ms` must be the same in both, else the device started
///   again in between and there is no difference;
/// - `rx.packets` must have moved as the window's length asks: a flow that
///   stopped altogether is no gap;
/// - a read is up to 5 s old, older while the device does not answer
///   (`age_s`): the read before a window must be made before its start, the
///   one after it (`now - age_s`) some seconds after its end, 10 s for the
///   app's part, which its app hands over now and then;
/// - the counts say where, they are not to be added up: one lost piece of
///   audio can be in several.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Losses {
    /// Unix seconds.
    pub now: i64,
    pub nodes: Vec<LossNode>,
}

/// One device's counts since its start; they only grow while it runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LossNode {
    pub device: String,
    /// Seconds since dcontroller read them.
    pub age_s: i64,
    /// When the device started and when it read these counts, both on its
    /// own PC's clock.
    pub run_start_unix_ms: u64,
    pub read_unix_ms: u64,
    pub rx: RxLosses,
    /// What of `rx` came in the last minutes ([`Recent`], #395); `None`
    /// before the second read of this run.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recent: Option<Recent>,
    /// The same by transmitter (dstack #710); `None` from a device before
    /// dstack 1.4.0, which does not say it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flows: Option<Vec<FromRecent>>,
    pub tx: TxLosses,
    /// `None`: no engine of the stack touches a channel.
    pub engine: Option<EngineLosses>,
    /// `None`: the app hands no counts over.
    pub app: Option<AppLosses>,
}

impl LossNode {
    /// The transmitters whose flows lose, worst first, by name or address;
    /// empty when the device does not say it, or none loses enough.
    pub fn losing_from(&self) -> Vec<&str> {
        let mut all: Vec<&FromRecent> = self
            .flows
            .iter()
            .flatten()
            .filter(|f| f.recent.state() >= crate::State::Warn)
            .collect();
        all.sort_by_key(|f| std::cmp::Reverse(f.recent.gaps));
        all.iter()
            .map(|f| f.from.as_deref().unwrap_or(&f.address))
            .collect()
    }
}

/// What a device received and lost in the last [`RECENT_S`] of its reads
/// (#395): the difference of its newest read and the oldest one of the
/// window, of one run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recent {
    /// The time between the two reads.
    pub secs: u64,
    pub packets: u64,
    /// As [`RxLosses::gaps`].
    pub gaps: u64,
    pub lost_frames: u64,
}

/// What the flows of one transmitter to the device brought and lost in the
/// last [`RECENT_S`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FromRecent {
    /// The transmitter's name; `None`: no listed device has its address.
    pub from: Option<String>,
    /// Its flow control, `ip:port`.
    pub address: String,
    pub recent: Recent,
    /// How often the device ended a flow of it and asked for it again
    /// because it kept losing, since the device's start (dstack #707).
    pub asked_again: u16,
}

/// The window of [`Recent`], seconds: the Map's shortest.
pub const RECENT_S: u64 = 300;

impl Recent {
    /// Its colour, by the one rule for what is lost a minute
    /// ([`crate::capture_state`]): a gap now and then is none.
    pub fn state(&self) -> crate::State {
        crate::capture_state(self.gaps, 0, self.secs.max(60))
    }

    /// What the Map and the alarm say of it: `199k dropouts in 5 min`.
    pub fn words(&self) -> String {
        let min = self.secs.div_ceil(60).max(1);
        format!("{} dropouts in {min} min", short(self.gaps))
    }
}

/// A count as a line of the Map says it (the owner, #395): whole up to
/// 999, then in thousands, `1.4k`, `199k`, `1104k`.
pub fn short(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..9950 => {
            let tenths = (n + 50) / 100;
            match tenths % 10 {
                0 => format!("{}k", tenths / 10),
                t => format!("{}.{t}k", tenths / 10),
            }
        }
        _ => format!("{}k", (n + 500) / 1000),
    }
}

/// What did not reach the device, or came too late.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RxLosses {
    pub packets: u64,
    /// Runs of frames that never came, and their frames.
    pub gaps: u64,
    pub lost_frames: u64,
    /// When the newest of those runs began; `None`: none since the device's
    /// first second.
    pub last_lost_unix_ms: Option<u64>,
    /// Datagrams the PC's kernel dropped at the unicast flows; `None`: not
    /// known (off Linux).
    pub unicast_drops: Option<u64>,
    /// Came after their place was read: heard as silence.
    pub late_packets: u64,
}

/// What the device did not send as it should.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxLosses {
    pub packets: u64,
    /// Flow schedules started again.
    pub restarts: u64,
    /// Packets not sent.
    pub send_errors: u64,
    /// Samples of one channel sent as silence, no audio was there: also
    /// while a channel's source has nothing yet.
    pub silent_samples: u64,
}

/// The stack's engine: blocks it skipped, and its new starts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineLosses {
    pub missed: u64,
    pub restarts: u64,
}

/// The app's own blocks (dasio: the ASIO host's), as of its last hand-over.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppLosses {
    /// Blocks the app never got, after its start-up.
    pub missed: u64,
    /// Blocks answered too late and so sent as silence, after its start-up.
    pub late: u64,
    /// Both of them while the app started up: no fault.
    pub startup_missed: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_count_is_said_in_thousands() {
        let all = [
            0, 999, 1000, 1049, 1050, 9949, 9950, 18_400, 199_400, 1_104_000,
        ];
        assert_eq!(
            all.map(short),
            [
                "0", "999", "1k", "1k", "1.1k", "9.9k", "10k", "18k", "199k", "1104k"
            ]
        );
        let r = Recent {
            secs: 299,
            gaps: 199_400,
            ..Recent::default()
        };
        assert_eq!(r.words(), "199k dropouts in 5 min");
    }
}
