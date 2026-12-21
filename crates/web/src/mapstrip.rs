//! The Map's status strip (#122 step 3): the rig's state at a glance in
//! the page head's row — connections, bridges, devices, subscriptions,
//! clock, network, mDNS — each a link to where it is seen. A tile never
//! cuts its text (#213): the strip wraps. Lean (#221, mockup v2):
//! Connections and Clock always, every other tile only while it is not ok
//! ([`shows`]), so a problem is never hidden and nothing else crowds it.

use super::*;
use crate::mappage::MapCtl;
use crate::pages::Tile;

/// The tiles the strip always shows (#221): the rest only in trouble.
pub const ALWAYS: [&str; 2] = ["tile-connections", "tile-clock"];

/// Whether the strip shows tile `id` of class `class` (`ok`, `warn`,
/// `bad`): Connections and Clock always, any other only while it warns or
/// is bad.
pub fn shows(id: &str, class: &str) -> bool {
    ALWAYS.contains(&id) || matches!(class, "warn" | "bad")
}

/// The strip, from the whole rig (`all`): the tiles the overview had, with
/// the connections in place of the receivers.
pub fn strip(all: Memo<map::Graph>) -> AnyView {
    let ctl = expect_context::<Ctl>();
    let m = expect_context::<MapCtl>();
    let Some(Ok(d)) = ctl.devices.get() else {
        return ().into_any();
    };
    let clocks = expect_context::<Clk>().0.get();
    let [devices, subs, clock, network] = m.services.with(|s| {
        let services = match s {
            Some(Ok(s)) => s.as_slice(),
            _ => &[],
        };
        let clocks = clocks.as_ref().and_then(|c| c.as_ref().ok());
        pages::device_tiles(&d, clocks, services)
    });
    // The worst Dante or video connection: a service's leg (#198) is
    // the Intercom view's, never the rig's tile.
    let (hl, worst) = all.with(|g| {
        (
            map::health(g),
            map::worst_connection(g).map(|e| e.sel.hash()),
        )
    });
    // A camera's own loss at its capture (#124): no connection's, so
    // named after the connections'.
    let capture = m.video.with(|v| match v {
        Some(Ok(v)) => map::capture_losses(v, m.span.get()),
        _ => Vec::new(),
    });
    // A video network that cannot be seen (its list or nodes silent).
    let video_trouble = m.video.with(|v| match v {
        Some(Ok(v)) => map::video_trouble(v),
        _ => None,
    });
    // A node's JPEG XS outputs its node judges warn or bad (#245: the
    // strih's program encoder): no line, so named after the capture.
    let encoders = m.video.with(|v| match v {
        Some(Ok(v)) => map::encoder_troubles(v),
        _ => Vec::new(),
    });
    // A camera's tally light not on its cambox's USB (#265): a box's
    // trouble, so named after the encoders' and the quality's.
    let lamps = m.video.with(|v| {
        m.services.with(|s| match (v, s) {
            (Some(Ok(v)), Some(Ok(s))) => crate::lamps::troubles(v, s),
            _ => Vec::new(),
        })
    });
    // A rig service's leg in trouble, in the service's words (owner
    // 16.12.2026: the intercom's sound card not on its PC said nothing).
    // A camera's JPEG XS leg counts as its video line (#289).
    let legs = m.video.with(|v| {
        m.services.with(|s| match s {
            Some(Ok(s)) => {
                crate::services::leg_troubles(s, v.as_ref().and_then(|v| v.as_ref().ok()))
            }
            _ => Vec::new(),
        })
    });
    let (class, sub) = connections_words(
        &hl,
        &Troubles {
            capture: &capture,
            encoders: &encoders,
            lamps: &lamps,
            legs: &legs,
            video: video_trouble.as_deref(),
        },
        m.span.get(),
    );
    let value = format!("{} / {}", hl.clean, hl.measured);
    // The venue's event set (#294): what it needs that is off or not doing
    // its job, by name, first in the strip.
    let event = m.ready.with(crate::readiness::Now::tile);
    let mdns = expect_context::<crate::MdnsNow>().0.with(|x| {
        x.as_ref().map(|x| {
            let (value, sub, class) = crate::mdns::tile(x);
            Tile {
                id: "tile-mdns",
                title: "mDNS".to_owned(),
                value,
                sub,
                class,
                href: "#network".to_owned(),
            }
        })
    });
    let bridges = (hl.bridges > 0).then(|| Tile {
        id: "tile-bridges",
        title: format!("Bridge underruns · {}", m.span.get().label()),
        value: map::num(hl.underruns),
        sub: match hl.bridges {
            1 => "1 bridge".to_owned(),
            n => format!("{n} bridges"),
        },
        class: if hl.underruns > 0 { "bad" } else { "ok" },
        href: "#map".to_owned(),
    });
    let connections = Tile {
        id: "tile-connections",
        title: "Connections clean".to_owned(),
        value,
        sub,
        class,
        href: worst.unwrap_or_else(|| "#map".to_owned()),
    };
    let tiles = [
        event,
        Some(connections),
        bridges,
        Some(devices),
        Some(subs),
        Some(clock),
        Some(network),
        mdns,
    ]
    .into_iter()
    .flatten()
    .filter(|t| shows(t.id, t.class))
    .map(Tile::view)
    .collect_view();
    view! {
        <section class="tiles" data-testid="map-tiles-top">{tiles}</section>
    }
    .into_any()
}

/// What the connections tile says beside the lines' own health: the
/// boxes' troubles and the video network's.
pub struct Troubles<'a> {
    /// Cameras losing frames at their capture (#124) amber or red by the
    /// rate (#292), worst first: (name, lost, state).
    pub capture: &'a [(String, u64, map::State)],
    /// JPEG XS outputs a node judges warn or bad (#245).
    pub encoders: &'a [(String, String, map::State)],
    /// Cameras with a cambox whose tally light is not on its USB (#265).
    pub lamps: &'a [(String, crate::lamps::Trouble)],
    /// Rig services' legs in trouble, worst first: (end, words, state).
    pub legs: &'a [(String, String, map::State)],
    /// The video network not seen (#124).
    pub video: Option<&'a str>,
}

/// The tile's words for the cameras losing frames at their capture at
/// `state` (#292): the first one and its count, `and N more` of that state.
fn capture_words(capture: &[(String, u64, map::State)], state: map::State) -> Option<String> {
    let of: Vec<&(String, u64, map::State)> = capture.iter().filter(|c| c.2 == state).collect();
    let (name, n, _) = of.first()?;
    let more = match of.len() {
        1 => String::new(),
        k => format!(" and {} more", k - 1),
    };
    Some(format!(
        "camera losing frames: {name} ({} lost at capture){more}",
        map::num(*n)
    ))
}

/// The tile's words for the legs of `state` in `legs` (worst first): the
/// first one's end and its words, `and N more`; `None` when there is none.
fn leg_words(legs: &[(String, String, map::State)], state: map::State) -> Option<String> {
    let of: Vec<&(String, String, map::State)> = legs.iter().filter(|l| l.2 == state).collect();
    let (to, words, _) = of.first()?;
    Some(match of.len() {
        1 => format!("{to}: {words}"),
        n => format!("{to}: {words} and {} more", n - 1),
    })
}

/// The connections tile's class and words (#122, pure): the first
/// trouble in this order wins — channels no live flow carries, audio lost,
/// video frames lost, a camera losing frames at its capture at 3 a minute
/// or more (#292), a JPEG XS output its node judges bad (the program
/// encoder, #245), a video line its quality makes bad, the video network
/// not seen, an output judged warn, a video line its quality makes warn, a
/// camera losing more than 1 a minute, a cambox camera's tally light not
/// on its USB (#265), video frames duplicated or skipped — else ok; the
/// lines not measured are said after.
pub fn connections_words(
    hl: &map::Health,
    t: &Troubles,
    span: map::Span,
) -> (&'static str, String) {
    let more = |n: usize| match n {
        1 => String::new(),
        k => format!(" and {} more", k - 1),
    };
    let (class, sub) = if let Some((name, n)) = hl.uncarried.first() {
        let ch = if *n == 1 { "channel" } else { "channels" };
        (
            "bad",
            format!(
                "not carried: {name} ({n} {ch}, no live flow){}",
                more(hl.uncarried.len())
            ),
        )
    } else if let Some((name, n)) = hl.lost.first() {
        (
            "bad",
            format!(
                "losing audio: {name} ({} late){}",
                map::num(*n),
                more(hl.lost.len())
            ),
        )
    } else if let Some((name, n)) = hl.lost_video.first() {
        (
            "bad",
            format!(
                "losing video: {name} ({} frames damaged or lost){}",
                map::num(*n),
                more(hl.lost_video.len())
            ),
        )
    } else if let Some(w) = capture_words(t.capture, map::State::Bad) {
        ("bad", w)
    } else if let Some(w) = map::encoder_words(t.encoders, map::State::Bad) {
        ("bad", w)
    } else if let Some(w) = map::quality_words(&hl.quality, map::State::Bad) {
        ("bad", w)
    } else if let Some(w) = leg_words(t.legs, map::State::Bad) {
        ("bad", w)
    } else if let Some(w) = t.video {
        ("warn", w.to_owned())
    } else if let Some(w) = map::encoder_words(t.encoders, map::State::Warn) {
        ("warn", w)
    } else if let Some(w) = map::quality_words(&hl.quality, map::State::Warn) {
        ("warn", w)
    } else if let Some(w) = capture_words(t.capture, map::State::Warn) {
        ("warn", w)
    } else if let Some(w) = crate::lamps::tile_words(t.lamps) {
        ("warn", w)
    } else if let Some(w) = leg_words(t.legs, map::State::Warn) {
        ("warn", w)
    } else if hl.warn > 0 {
        (
            "warn",
            format!(
                "no late packets in the last {} · {} video {} with frames duplicated or skipped",
                span.words(),
                hl.warn,
                if hl.warn == 1 { "line" } else { "lines" }
            ),
        )
    } else if hl.measured == 0 {
        ("ok", "nothing measured yet".to_owned())
    } else {
        (
            "ok",
            format!("no late packets in the last {}", span.words()),
        )
    };
    match hl.links - hl.measured {
        0 => (class, sub),
        unmeasured => (class, format!("{sub} · {unmeasured} not measured")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connections_and_clock_always_show_the_rest_only_in_trouble() {
        for id in ALWAYS {
            for class in ["ok", "warn", "bad"] {
                assert!(shows(id, class), "{id} {class}");
            }
        }
        for id in [
            "tile-bridges",
            "tile-devices",
            "tile-subs",
            "tile-network",
            "tile-mdns",
            "tile-event",
        ] {
            assert!(!shows(id, "ok"), "{id} ok is hidden");
            assert!(shows(id, "warn"), "{id} warn shows");
            assert!(shows(id, "bad"), "{id} bad shows");
        }
    }

    #[test]
    fn a_legs_trouble_is_said_in_its_services_words_bad_before_the_video_network_warn_after_the_lamps()
     {
        use map::{Health, Span, State};
        let hl = Health {
            links: 2,
            measured: 2,
            clean: 2,
            ..Health::default()
        };
        let legs = vec![
            (
                "cutters".to_owned(),
                "card MGXU is not on the box".to_owned(),
                State::Bad,
            ),
            (
                "vestibule".to_owned(),
                "HDMI HDMI-1: the connector has no readable EDID".to_owned(),
                State::Bad,
            ),
            ("phone".to_owned(), "weak signal".to_owned(), State::Warn),
        ];
        let lamps = vec![("cam2".to_owned(), crate::lamps::Trouble::Missing)];
        let say = |legs: &[(String, String, State)],
                   lamps: &[(String, crate::lamps::Trouble)],
                   video: Option<&str>| {
            connections_words(
                &hl,
                &Troubles {
                    capture: &[],
                    encoders: &[],
                    lamps,
                    legs,
                    video,
                },
                Span::M5,
            )
        };
        assert_eq!(
            say(&legs, &lamps, Some("video node not answering: cam9")),
            (
                "bad",
                "cutters: card MGXU is not on the box and 1 more".to_owned()
            )
        );
        // The warn leg comes after a camera's tally light.
        assert_eq!(say(&legs[2..], &lamps, None).0, "warn");
        assert!(say(&legs[2..], &lamps, None).1.contains("cam2"));
        assert_eq!(
            say(&legs[2..], &[], None),
            ("warn", "phone: weak signal".to_owned())
        );
        assert_eq!(say(&[], &[], None).0, "ok");
    }

    #[test]
    fn the_connections_tile_says_the_first_trouble_in_its_order() {
        use map::{Health, Span, State};
        let span = Span::M5;
        let q = |name: &str, st: State| (name.to_owned(), format!("quality now: {name}"), st);
        // Every trouble at once: each is said only once those before it go.
        let mut hl = Health {
            links: 9,
            measured: 8,
            clean: 3,
            uncarried: vec![("a → b".into(), 2)],
            lost: vec![("c → d".into(), 1_200), ("e → f".into(), 3)],
            lost_video: vec![("cam1 → strih".into(), 4)],
            quality: vec![
                q("cam2 → strih", State::Bad),
                q("cam3 → strih", State::Warn),
            ],
            warn: 2,
            ..Health::default()
        };
        let capture = vec![("cam4".to_owned(), 7, State::Bad)];
        // The strih's program encoders (#245): one bad, one warn.
        let mut encoders = vec![
            q("strih · camera-box JPEG XS program", State::Bad),
            q("strih · program 2", State::Warn),
        ];
        let trouble = Some("video node not answering: cam9 (timed out)");
        let words = |hl: &Health,
                     capture: &[(String, u64, State)],
                     encoders: &[(String, String, State)],
                     t: Option<&str>| {
            let troubles = Troubles {
                capture,
                encoders,
                lamps: &[],
                legs: &[],
                video: t,
            };
            connections_words(hl, &troubles, span)
        };
        assert_eq!(
            words(&hl, &capture, &encoders, trouble),
            (
                "bad",
                "not carried: a → b (2 channels, no live flow) · 1 not measured".to_owned()
            )
        );
        hl.uncarried.clear();
        assert_eq!(
            words(&hl, &capture, &encoders, trouble),
            (
                "bad",
                "losing audio: c → d (1 200 late) and 1 more · 1 not measured".to_owned()
            )
        );
        hl.lost.clear();
        assert_eq!(
            words(&hl, &capture, &encoders, trouble).1,
            "losing video: cam1 → strih (4 frames damaged or lost) · 1 not measured"
        );
        hl.lost_video.clear();
        assert_eq!(
            words(&hl, &capture, &encoders, trouble).1,
            "camera losing frames: cam4 (7 lost at capture) · 1 not measured"
        );
        // After the capture: an output its node judges bad, named.
        assert_eq!(
            words(&hl, &[], &encoders, trouble),
            (
                "bad",
                "encoder strih · camera-box JPEG XS program (quality now: strih · camera-box JPEG XS program) · 1 not measured"
                    .to_owned()
            )
        );
        encoders.remove(0);
        // A line its quality makes bad, before the network not seen; its
        // "and N more" counts only the bad ones.
        assert_eq!(
            words(&hl, &[], &encoders, trouble),
            (
                "bad",
                "video cam2 → strih (quality now: cam2 → strih) · 1 not measured".to_owned()
            )
        );
        hl.quality.remove(0);
        assert_eq!(
            words(&hl, &[], &encoders, trouble),
            (
                "warn",
                "video node not answering: cam9 (timed out) · 1 not measured".to_owned()
            )
        );
        // An output judged warn, before a line its quality makes warn.
        assert_eq!(
            words(&hl, &[], &encoders, None),
            (
                "warn",
                "encoder strih · program 2 (quality now: strih · program 2) · 1 not measured"
                    .to_owned()
            )
        );
        encoders.clear();
        // A line its quality makes warn, before frames duplicated.
        assert_eq!(
            words(&hl, &[], &[], None),
            (
                "warn",
                "video cam3 → strih (quality now: cam3 → strih) · 1 not measured".to_owned()
            )
        );
        hl.quality.clear();
        assert_eq!(
            words(&hl, &[], &[], None),
            (
                "warn",
                "no late packets in the last 5 minutes · 2 video lines with frames duplicated or skipped · 1 not measured"
                    .to_owned()
            )
        );
        hl.warn = 0;
        hl.links = 8;
        assert_eq!(
            words(&hl, &[], &[], None),
            ("ok", "no late packets in the last 5 minutes".to_owned())
        );
        assert_eq!(
            words(&Health::default(), &[], &[], None),
            ("ok", "nothing measured yet".to_owned())
        );
    }

    #[test]
    fn a_cambox_cameras_tally_light_warns_after_the_quality_and_before_duplicates() {
        use crate::lamps::Trouble;
        use map::{Health, Span, State};
        let span = Span::M5;
        let lamps = [
            ("cam3".to_owned(), Trouble::Wifi),
            ("cam7".to_owned(), Trouble::Missing),
        ];
        let quality = vec![(
            "cam2 → strih".to_owned(),
            "quality now: cam2 → strih".to_owned(),
            State::Warn,
        )];
        let mut hl = Health {
            links: 4,
            measured: 4,
            clean: 4,
            quality,
            warn: 2,
            ..Health::default()
        };
        let say = |hl: &Health, lamps: &[(String, Trouble)], capture: &[(String, u64, State)]| {
            connections_words(
                hl,
                &Troubles {
                    capture,
                    encoders: &[],
                    lamps,
                    legs: &[],
                    video: None,
                },
                span,
            )
        };
        // A camera losing frames and a line's quality come first.
        let capture = [("cam4".to_owned(), 3, State::Bad)];
        assert_eq!(say(&hl, &lamps, &capture).0, "bad");
        // An amber capture loss (#292) after a line's amber quality, before
        // the tally lights.
        let amber = [("cam6".to_owned(), 8, State::Warn)];
        assert_eq!(
            say(&hl, &lamps, &amber).1,
            "video cam2 → strih (quality now: cam2 → strih)"
        );
        let calm = Health {
            quality: Vec::new(),
            ..hl.clone()
        };
        assert_eq!(
            say(&calm, &lamps, &amber),
            (
                "warn",
                "camera losing frames: cam6 (8 lost at capture)".to_owned()
            )
        );
        assert_eq!(
            say(&hl, &lamps, &[]),
            (
                "warn",
                "video cam2 → strih (quality now: cam2 → strih)".to_owned()
            )
        );
        hl.quality.clear();
        // Then the light, before frames duplicated or skipped.
        assert_eq!(
            say(&hl, &lamps, &[]),
            (
                "warn",
                "tally light on WiFi: cam3 · no tally light: cam7".to_owned()
            )
        );
        assert_eq!(
            say(&hl, &lamps[1..], &[]),
            ("warn", "no tally light: cam7".to_owned())
        );
        hl.warn = 0;
        assert_eq!(
            say(&hl, &lamps[1..], &[]),
            ("warn", "no tally light: cam7".to_owned())
        );
        // None: the tile is ok again.
        assert_eq!(
            say(&hl, &[], &[]),
            ("ok", "no late packets in the last 5 minutes".to_owned())
        );
    }
}
