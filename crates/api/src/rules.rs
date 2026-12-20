//! The rules the page colours by and the server's alarms judge by (#259
//! step 5), once for both: a line's lost and repeated pictures, a camera's
//! loss at its capture, a dsync clock that lost its lock. Pure.

use crate::{Clocks, DSYNC_SCHEMA};

/// How a connection did in a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// Nothing recorded for it.
    Unknown,
    Ok,
    /// Trouble not yet lost: more than one frame a minute duplicated or skipped (video), or a
    /// rig service's own warning. A Dante link has none (#206).
    Warn,
    /// Late packets (underruns for a bridge, frames lost for video) in
    /// the window.
    Bad,
}

impl State {
    pub fn class(self) -> &'static str {
        match self {
            State::Unknown => "unknown",
            State::Ok => "ok",
            State::Warn => "warn",
            State::Bad => "bad",
        }
    }
}

/// Frames duplicated or skipped in `secs`, as a colour: up to 1 a minute
/// none, above it amber, never red: no picture is lost (the owner's rule
/// for the same fault at the camera, [`capture_state`], #292).
pub fn unlost_state(frames: u64, secs: u64) -> State {
    if frames.saturating_mul(60) > secs.max(60) {
        State::Warn
    } else {
        State::Ok
    }
}

/// A video connection's state in a window of `secs`, as a Dante line's
/// (#124): red with a picture lost in it, amber with more than one a
/// minute duplicated or skipped (`unlost`, [`unlost_state`]), green
/// otherwise; not measured while its node gave no latency.
pub fn video_state(lost: u64, unlost: u64, secs: u64, measured: bool) -> State {
    if lost > 0 {
        State::Bad
    } else if unlost_state(unlost, secs) == State::Warn {
        State::Warn
    } else if measured {
        State::Ok
    } else {
        State::Unknown
    }
}

/// A camera's capture loss as a colour by its rate in a window of `secs`,
/// lost pictures a minute (owner 18.12.2026, #292: "do 1 za minutu by to
/// nemalo svietit … 2 za minutu zlto a 3 a viac cerveno"): up to 1 a
/// minute none, above 1 amber, 3 and more red: the window's reads' loss
/// over the time those reads covered (`covered`, s; a camera back after
/// days off is read only since), at least a minute; the whole window from
/// a server that does not say it (0).
pub fn capture_state(lost: u64, covered: u64, secs: u64) -> State {
    let per_min = lost.saturating_mul(60);
    let secs = match covered {
        0 => secs,
        read => read.max(60),
    };
    if per_min <= secs {
        State::Ok
    } else if per_min < 3 * secs {
        State::Warn
    } else {
        State::Bad
    }
}

/// A service node as the page names it: without dsync's own port.
pub fn node_label(node: &str) -> &str {
    node.strip_suffix(":8898").unwrap_or(node)
}

/// A dsync clock that lost its lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostClock<'a> {
    /// A Dante device's own clock, else a PC's dsync service node.
    pub device: bool,
    /// The device, or the node as the box's config names it (`host:port`).
    pub node: &'a str,
    /// Why, in words.
    pub why: String,
}

impl LostClock<'_> {
    /// Its name on the page.
    pub fn name(&self) -> &str {
        if self.device {
            self.node
        } else {
            node_label(self.node)
        }
    }
}

/// The dsync clocks that lost their lock (#124): a device whose clock has
/// no usable time (its follower not locked, the PC's service it polls not
/// locked or not answering it), and a service node that answers and says
/// it is not locked, has dsync's own clock alarm on, or a phase error at
/// dsync's line. A service node that does not answer is no lost lock (it
/// may be off: the Clock page and its tile say so), so a travelling node
/// that is away never alarms (one that answers does, like any); a device
/// whose service poll has not run yet is not judged, and a node on a newer
/// schema is not misread.
pub fn lost_clocks(c: &Clocks) -> Vec<LostClock<'_>> {
    let devices = c.nodes.iter().filter_map(|n| {
        if n.source == "service" && n.service.is_none() {
            return None;
        }
        let (state, why) = n.health();
        (state == "bad").then_some(LostClock {
            device: true,
            node: &n.device,
            why,
        })
    });
    let services = c.services.iter().filter_map(|n| {
        let newer = n.schema.is_some_and(|s| s > DSYNC_SCHEMA);
        let (state, why) = n.health();
        (state == "bad" && n.error.is_none() && !newer).then_some(LostClock {
            device: false,
            node: &n.node,
            why,
        })
    });
    devices.chain(services).collect()
}

/// The alarm line every page shows while a dsync clock has lost its lock
/// ([`lost_clocks`]), `None` while none has.
pub fn lock_alarm(c: &Clocks) -> Option<String> {
    let lost: Vec<String> = lost_clocks(c)
        .iter()
        .map(|l| format!("{} ({})", l.name(), l.why))
        .collect();
    (!lost.is_empty()).then(|| format!("dsync clock lost its lock: {}", lost.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_lost_lock_is_an_alarm_and_a_silent_or_travelling_node_is_not() {
        use crate::{ClockNode, DsyncNode, Follower, ServicePoll};
        let svc = |name: &str, locked: bool| DsyncNode {
            node: name.into(),
            ptp_phase_locked: Some(locked),
            ptp_phase_error_us: Some(2.0),
            mode: Some("LOCK".into()),
            ..DsyncNode::default()
        };
        let dev = |name: &str, locked: bool| ClockNode {
            device: name.into(),
            source: "follower".into(),
            ready: true,
            follower: Some(Follower {
                locked,
                settled: true,
                ..Follower::default()
            }),
            ..ClockNode::default()
        };
        let mut c = Clocks {
            nodes: vec![dev("dsg", true)],
            services: vec![svc("mbc.lan:8898", true)],
            ..Clocks::default()
        };
        assert_eq!(lock_alarm(&c), None);
        assert_eq!(lock_alarm(&Clocks::default()), None);
        // Silent, travelling and away, on a newer schema: no lost lock.
        c.services.push(DsyncNode {
            error: Some("no route".into()),
            ..svc("iem.lan:8898", true)
        });
        c.services.push(DsyncNode {
            error: Some("no route".into()),
            may_be_off: true,
            ..svc("laptop:8898", false)
        });
        c.services.push(DsyncNode {
            schema: Some(2),
            ..svc("newer:8898", true)
        });
        assert_eq!(lock_alarm(&c), None);
        // A service that says it is not locked, one over dsync's phase line,
        // one with its own alarm, and a device whose follower lost it.
        c.services.push(DsyncNode {
            mode: Some("ACQ".into()),
            ..svc("foh.lan:8898", false)
        });
        c.services.push(DsyncNode {
            ptp_phase_error_us: Some(51.0),
            ..svc("far.lan:8898", true)
        });
        c.services.push(DsyncNode {
            alarm: Some("holdover".into()),
            ..svc("alarm.lan:8898", true)
        });
        // A device on the PC's service whose poll has not run yet: not in
        // the line below.
        c.nodes.push(ClockNode {
            device: "sp".into(),
            source: "service".into(),
            ready: true,
            ..ClockNode::default()
        });
        c.nodes.push(dev("mbc-snv", false));
        // A device whose PC's service does not answer it.
        c.nodes.push(ClockNode {
            device: "sp2".into(),
            source: "service".into(),
            ready: true,
            service: Some(ServicePoll {
                poll: "no reply".into(),
                ..ServicePoll::default()
            }),
            ..ClockNode::default()
        });
        // A travelling node that is there and lost its lock.
        c.services.push(DsyncNode {
            may_be_off: true,
            ..svc("trip:8898", false)
        });
        assert_eq!(
            lock_alarm(&c).unwrap(),
            "dsync clock lost its lock: mbc-snv (follower not locked), sp2 (dsync service: no reply), foh.lan (PTP not locked (mode ACQ)), far.lan (phase error 51.0 µs (dsync alarms at 50)), alarm.lan (clock alarm: holdover), trip (PTP not locked (mode LOCK))"
        );
    }

    #[test]
    fn a_lines_state_is_red_at_one_lost_picture_and_amber_by_the_rate_of_repeats() {
        assert_eq!(video_state(1, 0, 300, true), State::Bad);
        assert_eq!(video_state(0, 5, 300, true), State::Ok);
        assert_eq!(video_state(0, 6, 300, true), State::Warn);
        assert_eq!(video_state(0, 0, 300, false), State::Unknown);
        // Lost before anything else, measured or not.
        assert_eq!(video_state(1, 600, 300, false), State::Bad);
    }

    #[test]
    fn a_captures_rate_is_over_the_time_read_at_least_a_minute() {
        assert_eq!(capture_state(5, 0, 300), State::Ok);
        assert_eq!(capture_state(6, 0, 300), State::Warn);
        assert_eq!(capture_state(15, 0, 300), State::Bad);
        assert_eq!(capture_state(3, 20, 300), State::Bad);
        assert_eq!(capture_state(1, 20, 300), State::Ok);
    }
}
