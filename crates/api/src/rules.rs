//! The rules the page colours by and the server's alarms judge by (#259
//! step 5), once for both: a line's lost and repeated pictures, a camera's
//! loss at its capture, a dsync clock that lost its lock. Pure.

use crate::service::Service;
use crate::{ClockNode, Clocks, DSYNC_SCHEMA, DsyncNode};

/// How a connection did in a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    /// Nothing recorded for it.
    Unknown,
    Ok,
    /// Trouble not yet lost: more than one frame a minute duplicated or
    /// skipped (video), more than one late packet a minute (Dante, #345),
    /// or a rig service's own warning.
    Warn,
    /// Three late packets a minute and more (Dante, #345), underruns for a
    /// bridge, frames lost for video in the window.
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

/// The pictures missing from a line's program in a window, each kind apart:
/// lost (a JPEG XS link's damaged ones), taken too late by OBS, never
/// arrived (#283, #259).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Missing {
    pub lost: u64,
    pub late: u64,
    pub nothing: u64,
}

impl Missing {
    /// All of them.
    pub fn total(self) -> u64 {
        self.lost
            .saturating_add(self.late)
            .saturating_add(self.nothing)
    }

    /// Each kind apart, the lost ones by `lost_word` (`damaged`, `lost`):
    /// `never arrived 193 · late 0 · damaged 0`.
    pub fn words(self, lost_word: &str) -> String {
        format!(
            "never arrived {} · late {} · {lost_word} {}",
            self.nothing, self.late, self.lost
        )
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
/// (#124): red with a picture missing from it for any reason
/// ([`Missing::total`], #259), amber with more than one a
/// minute duplicated or skipped (`unlost`, [`unlost_state`]), green
/// otherwise; not measured while its node gave no latency.
pub fn video_state(missing: u64, unlost: u64, secs: u64, measured: bool) -> State {
    if missing > 0 {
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
    /// In holdover for less than [`HOLDOVER_LOST_MS`]: no lost lock yet,
    /// though one of many that lost it at once.
    pub brief: bool,
    /// In trouble for [`HELD_MS`]: said on the page. The alarms' judge has
    /// its own waits.
    pub held: bool,
}

/// A device's clock in holdover (no PTP heard) this long has lost its lock
/// (#259): it runs on its own.
pub const HOLDOVER_LOST_MS: u64 = 60_000;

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

/// A trouble counts on the page once it has lasted this long (#345: of 160
/// troubles of SNV's dsync nodes in 3 days 126 were over within a minute).
pub const HELD_MS: u64 = 60_000;

/// Whether a state word says trouble: `ok`, `none` and `unknown` do not.
fn trouble(state: &str) -> bool {
    matches!(state, "warn" | "bad")
}

/// `state` and its words as they count: a trouble that has not lasted
/// [`HELD_MS`] is `ok`, its words said as passing. One an older server did
/// not count (`None`) counts at once.
fn lasting((state, why): (&'static str, String), ill_ms: Option<u64>) -> (&'static str, String) {
    if trouble(state) && ill_ms.is_some_and(|ms| ms < HELD_MS) {
        ("ok", format!("for a moment: {why}"))
    } else {
        (state, why)
    }
}

impl ClockNode {
    /// Its health is not ok: what [`ClockNode::ill_ms`] counts.
    pub fn ill(&self) -> bool {
        trouble(self.health().0)
    }

    /// [`ClockNode::health`] with only a trouble that lasts ([`HELD_MS`]).
    pub fn lasting(&self) -> (&'static str, String) {
        lasting(self.health(), self.ill_ms)
    }
}

impl DsyncNode {
    /// Its health is not ok, a travelling node that is away aside: what
    /// [`DsyncNode::unwell_ms`] counts.
    pub fn ill(&self) -> bool {
        trouble(self.health().0)
    }

    /// [`DsyncNode::health`] with only a trouble that lasts ([`HELD_MS`]).
    pub fn lasting(&self) -> (&'static str, String) {
        lasting(self.health(), self.unwell_ms)
    }
}

impl Service {
    /// It is in trouble and not switched off on purpose: what
    /// [`Service::unwell_ms`] counts. One switched off that does not answer
    /// any more is in trouble like any (as the Map reads it: unreachable,
    /// not off).
    pub fn ill(&self) -> bool {
        trouble(self.state().0) && (!self.off() || self.unreachable())
    }

    /// [`Service::state`] with only a trouble that lasts ([`HELD_MS`]). It
    /// says nothing of a service switched off: ask [`Service::off`] first.
    pub fn lasting(&self) -> (&'static str, String) {
        lasting(self.state(), self.unwell_ms)
    }
}

/// The dsync clocks that lost their lock (#124): a device whose clock has
/// no usable time (its follower not locked, the PC's service it polls not
/// locked or not answering it), and a service node that answers and says
/// it is not locked, has dsync's own clock alarm on, or a phase error at
/// dsync's line. A service node whose PC refuses the ask has no clock
/// either: dsync does not run there (#259). One that does not answer at all
/// is no lost lock (its PC may be off: the Clock page and its tile say so),
/// so a travelling node that is away never alarms; a device
/// whose service poll has not run yet is not judged, and a node on a newer
/// schema is not misread. A device's follower in holdover (no PTP heard)
/// lost its lock once that lasts [`HOLDOVER_LOST_MS`]; before, it is listed
/// `brief`, one of many that lost it at once, never alone.
pub fn lost_clocks(c: &Clocks) -> Vec<LostClock<'_>> {
    let devices = c.nodes.iter().filter_map(|n| {
        if n.source == "service" && n.service.is_none() {
            return None;
        }
        let (state, why) = n.health();
        let holdover = n.source == "follower" && n.follower.as_ref().is_some_and(|f| f.holdover);
        let brief = holdover && n.unwell_ms.is_none_or(|ms| ms < HOLDOVER_LOST_MS);
        (state == "bad" || holdover).then_some(LostClock {
            device: true,
            node: &n.device,
            why,
            brief,
            held: n.lasting().0 != "ok",
        })
    });
    let services = c.services.iter().filter_map(|n| {
        let newer = n.schema.is_some_and(|s| s > DSYNC_SCHEMA);
        let (state, why) = n.health();
        let told = n.error.is_none() || n.stopped();
        (state == "bad" && told && !newer).then_some(LostClock {
            device: false,
            node: &n.node,
            why,
            brief: false,
            held: n.lasting().0 != "ok",
        })
    });
    devices.chain(services).collect()
}

/// The alarm line every page but the Map (its strip says it) shows while a
/// dsync clock has lost its lock ([`lost_clocks`]) and has been in trouble
/// for [`HELD_MS`], a PC's node as `pc` names it; `None` while none has.
pub fn lock_alarm(c: &Clocks, pc: impl Fn(&str) -> String) -> Option<String> {
    let lost: Vec<String> = lost_clocks(c)
        .iter()
        .filter(|l| l.held && !l.brief)
        .map(|l| match l.device {
            true => format!("{} ({})", l.node, l.why),
            false => format!("{} ({})", pc(l.node), l.why),
        })
        .collect();
    (!lost.is_empty()).then(|| format!("dsync clock lost its lock: {}", lost.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(node: &str) -> String {
        node_label(node).to_owned()
    }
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
        assert_eq!(lock_alarm(&c, label), None);
        assert_eq!(lock_alarm(&Clocks::default(), label), None);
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
        assert_eq!(lock_alarm(&c, label), None);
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
            lock_alarm(&c, label).unwrap(),
            "dsync clock lost its lock: mbc-snv (follower not locked), sp2 (dsync service: no reply), foh.lan (PTP not locked (mode ACQ)), far.lan (phase error 51.0 µs (dsync alarms at 50)), alarm.lan (clock alarm: holdover), trip (PTP not locked (mode LOCK))"
        );
    }

    /// #259, SNV 25.12.2026: cam5's dsync stopped for two minutes in a
    /// production, and nothing said so: every camera may be off.
    #[test]
    fn a_dsync_that_does_not_run_on_a_pc_that_runs_is_a_trouble_of_any_node() {
        let node = |may_be_off, error: &str| DsyncNode {
            node: "10.77.9.65:8898".into(),
            may_be_off,
            error: Some(error.into()),
            ptp_phase_locked: Some(true),
            mode: Some("NANO".into()),
            ..DsyncNode::default()
        };
        let refused = "Connection Failed: Connect error: Connection refused (os error 111)";
        for may_be_off in [true, false] {
            let n = node(may_be_off, refused);
            assert_eq!(n.health(), ("bad", "dsync does not run".to_owned()));
            assert!(n.ill() && !n.gone());
            let c = Clocks {
                services: vec![n],
                ..Clocks::default()
            };
            assert_eq!(
                lock_alarm(&c, label).as_deref(),
                Some("dsync clock lost its lock: 10.77.9.65 (dsync does not run)")
            );
        }
        // Off, or nobody can tell: as before.
        for error in [
            "Connection Failed: Connect error: No route to host (os error 113)",
            "Connection Failed: Connect error: connection timed out",
            "not asked yet",
        ] {
            assert_eq!(node(true, error).health().0, "none", "{error}");
            let c = Clocks {
                services: vec![node(true, error), node(false, error)],
                ..Clocks::default()
            };
            assert_eq!(lost_clocks(&c).len(), 0, "{error}");
        }
    }

    /// #345, SNV 21.-24.12.2026: 126 of 160 troubles of the dsync nodes
    /// were over within a minute, each a red line on every page.
    #[test]
    fn the_red_line_names_only_clocks_that_lost_their_lock_a_minute_ago() {
        use crate::Follower;
        let node = |name: &str, ms: u64| DsyncNode {
            node: name.into(),
            ptp_phase_locked: Some(false),
            mode: Some("ACQ".into()),
            unwell_ms: Some(ms),
            ..DsyncNode::default()
        };
        let device = |name: &str, ms: u64| ClockNode {
            device: name.into(),
            source: "follower".into(),
            ready: true,
            follower: Some(Follower::default()),
            unwell_ms: Some(ms),
            ill_ms: Some(ms),
            ..ClockNode::default()
        };
        let mut c = Clocks {
            nodes: vec![device("dsg", 50_000)],
            services: vec![node("foh.lan:8898", 0)],
            ..Clocks::default()
        };
        assert_eq!(lock_alarm(&c, label), None);
        c.nodes.push(device("mbc-snv", HELD_MS));
        c.services.push(node("mbc.lan:8898", HELD_MS));
        assert_eq!(
            lock_alarm(&c, label).unwrap(),
            "dsync clock lost its lock: mbc-snv (follower not locked), mbc.lan (PTP not locked (mode ACQ))"
        );
        // Another cause since a moment: in trouble for a minute all the same.
        c.nodes[1].unwell_ms = Some(0);
        assert!(lock_alarm(&c, label).unwrap().contains("mbc-snv"));
        // The alarms' judge has its own waits: it is given all four.
        let lost = lost_clocks(&c);
        assert_eq!((lost.len(), lost.iter().any(|l| l.brief)), (4, false));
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
    fn a_picture_missing_from_the_program_for_any_reason_counts_each_kind_said_apart() {
        // SNV 19.12.2026 06:03: one read of cam2's line, 193 pictures that
        // never arrived, none lost: a 6 s freeze in the program.
        let m = Missing {
            nothing: 193,
            ..Missing::default()
        };
        assert_eq!(m.total(), 193);
        assert_eq!(video_state(m.total(), 0, 300, true), State::Bad);
        assert_eq!(m.words("damaged"), "never arrived 193 · late 0 · damaged 0");
        // 20.12.2026 10:52: 13 taken too late.
        let late = Missing {
            late: 13,
            lost: 2,
            ..Missing::default()
        };
        assert_eq!(late.total(), 15);
        assert_eq!(late.words("lost"), "never arrived 0 · late 13 · lost 2");
        let none = Missing {
            nothing: u64::MAX,
            late: 1,
            ..Missing::default()
        };
        assert_eq!(none.total(), u64::MAX);
    }

    #[test]
    fn a_clock_in_holdover_a_minute_lost_its_lock_and_a_shorter_one_counts_with_many() {
        use crate::{ClockNode, Follower};
        let holdover = |ms: u64| ClockNode {
            device: "dsg".into(),
            source: "follower".into(),
            ready: true,
            follower: Some(Follower {
                locked: true,
                settled: true,
                holdover: true,
                ..Follower::default()
            }),
            unwell_ms: Some(ms),
            ..ClockNode::default()
        };
        let c = |ms| Clocks {
            nodes: vec![holdover(ms)],
            ..Clocks::default()
        };
        let brief = c(59_000);
        assert_eq!(lock_alarm(&brief, label), None);
        let l = lost_clocks(&brief);
        assert_eq!((l.len(), l[0].brief), (1, true));
        let long = c(HOLDOVER_LOST_MS);
        assert_eq!(
            lock_alarm(&long, label).unwrap(),
            "dsync clock lost its lock: dsg (in holdover: no PTP heard, running on its own)"
        );
        assert!(!lost_clocks(&long)[0].brief);
        // Not in holdover: as before.
        let mut fine = holdover(90_000);
        fine.follower.as_mut().unwrap().holdover = false;
        fine.unwell_ms = None;
        assert_eq!(
            lost_clocks(&Clocks {
                nodes: vec![fine],
                ..Clocks::default()
            }),
            []
        );
    }

    #[test]
    fn a_captures_rate_is_over_the_time_read_at_least_a_minute() {
        assert_eq!(capture_state(5, 0, 300), State::Ok);
        assert_eq!(capture_state(6, 0, 300), State::Warn);
        assert_eq!(capture_state(15, 0, 300), State::Bad);
        assert_eq!(capture_state(3, 20, 300), State::Bad);
        assert_eq!(capture_state(1, 20, 300), State::Ok);
    }

    #[test]
    fn a_trouble_counts_once_it_has_lasted_a_minute() {
        // A dsync node that lost its lock.
        let dsync = |ms| DsyncNode {
            ptp_phase_locked: Some(false),
            mode: Some("ACQ".into()),
            unwell_ms: ms,
            ..DsyncNode::default()
        };
        let lost = "PTP not locked (mode ACQ)";
        let passing = ("ok", format!("for a moment: {lost}"));
        assert!(dsync(None).ill());
        assert_eq!(dsync(Some(0)).lasting(), passing);
        assert_eq!(dsync(Some(HELD_MS - 1)).lasting(), passing);
        assert_eq!(dsync(Some(HELD_MS)).lasting(), ("bad", lost.to_owned()));
        // An older server counts nothing: as it was before.
        assert_eq!(dsync(None).lasting(), ("bad", lost.to_owned()));
        // Not in trouble: its own word, a travelling node's too.
        let away = DsyncNode {
            error: Some("no route".into()),
            may_be_off: true,
            ..DsyncNode::default()
        };
        assert!(!away.ill());
        assert_eq!(away.lasting(), away.health());

        // A device's clock by the count over any cause, never by the one
        // that starts anew with each cause.
        let clock = |unwell, ill| ClockNode {
            source: "none".into(),
            ready: true,
            unwell_ms: Some(unwell),
            ill_ms: ill,
            ..ClockNode::default()
        };
        assert!(clock(0, None).ill());
        assert_eq!(
            clock(90_000, Some(50_000)).lasting(),
            ("ok", "for a moment: no clock source".to_owned())
        );
        assert_eq!(clock(0, Some(HELD_MS)).lasting(), clock(0, None).health());
        assert_eq!(clock(0, None).lasting().0, "bad");
    }

    #[test]
    fn a_service_off_on_purpose_is_in_no_trouble_and_one_that_warns_has_to_last() {
        let service = |health: &str, state: &str, ms| Service {
            health: Some(health.into()),
            problems: vec!["disk nearly full".into()],
            state: Some(state.into()),
            age_s: Some(1),
            unwell_ms: ms,
            ..Service::default()
        };
        let why = "disk nearly full".to_owned();
        assert_eq!(
            service("warn", "on", Some(50_000)).lasting(),
            ("ok", format!("for a moment: {why}"))
        );
        assert_eq!(
            service("warn", "on", Some(HELD_MS)).lasting(),
            ("warn", why.clone())
        );
        assert_eq!(service("bad", "on", None).lasting(), ("bad", why.clone()));
        assert_eq!(service("ok", "on", None).lasting(), ("ok", why));
        // What it is no trouble to be: well, unknown, switched off.
        assert!(service("warn", "on", None).ill());
        assert!(!service("ok", "on", None).ill());
        assert!(!service("odd", "on", None).ill());
        assert!(!service("bad", "off", None).ill());
        assert!(!Service::default().ill());
        // Switched off, and then silent: nobody knows it is off any more.
        let gone = Service {
            error: Some("timed out".into()),
            ..service("ok", "off", None)
        };
        assert!(gone.ill());
    }
}
