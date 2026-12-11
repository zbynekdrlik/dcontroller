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
    let [devices, subs, clock, network] =
        pages::device_tiles(&d, clocks.as_ref().and_then(|c| c.as_ref().ok()));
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
    let (class, sub) = if let Some((name, n)) = hl.uncarried.first() {
        let more = match hl.uncarried.len() {
            1 => String::new(),
            k => format!(" and {} more", k - 1),
        };
        let ch = if *n == 1 { "channel" } else { "channels" };
        (
            "bad",
            format!("not carried: {name} ({n} {ch}, no live flow){more}"),
        )
    } else if let Some((name, n)) = hl.lost.first() {
        let more = match hl.lost.len() {
            1 => String::new(),
            k => format!(" and {} more", k - 1),
        };
        (
            "bad",
            format!("losing audio: {name} ({} late){more}", map::num(*n)),
        )
    } else if let Some((name, n)) = hl.lost_video.first() {
        let more = match hl.lost_video.len() {
            1 => String::new(),
            k => format!(" and {} more", k - 1),
        };
        (
            "bad",
            format!("losing video: {name} ({} frames lost){more}", map::num(*n)),
        )
    } else if let Some((name, n)) = capture.first() {
        let more = match capture.len() {
            1 => String::new(),
            k => format!(" and {} more", k - 1),
        };
        (
            "bad",
            format!(
                "camera losing frames: {name} ({} lost at capture){more}",
                map::num(*n)
            ),
        )
    } else if let Some(t) = map::quality_words(&hl.quality, map::State::Bad) {
        ("bad", t)
    } else if let Some(t) = &video_trouble {
        ("warn", t.clone())
    } else if let Some(t) = map::quality_words(&hl.quality, map::State::Warn) {
        ("warn", t)
    } else if hl.warn > 0 {
        (
            "warn",
            format!(
                "no late packets in the last {} · {} video {} with frames duplicated or skipped",
                m.span.get().words(),
                hl.warn,
                if hl.warn == 1 { "line" } else { "lines" }
            ),
        )
    } else if hl.measured == 0 {
        ("ok", "nothing measured yet".to_owned())
    } else {
        (
            "ok",
            format!("no late packets in the last {}", m.span.get().words()),
        )
    };
    let unmeasured = hl.links - hl.measured;
    let value = format!("{} / {}", hl.clean, hl.measured);
    let sub = if unmeasured > 0 {
        format!("{sub} · {unmeasured} not measured")
    } else {
        sub
    };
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
        ] {
            assert!(!shows(id, "ok"), "{id} ok is hidden");
            assert!(shows(id, "warn"), "{id} warn shows");
            assert!(shows(id, "bad"), "{id} bad shows");
        }
    }
}
