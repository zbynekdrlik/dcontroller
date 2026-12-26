//! The figures of the panel under the Map (#213: every choice has them):
//! a line's in the window chosen, a box's own (its state, its lines), a
//! service's and a leg's as the service reports them.

use super::super::*;
use super::Detail;
use super::rows::{leg_of, tile, tile_in, tile_titled, video_of};

/// The tiles for what is shown.
pub(super) fn figures(d: Detail) -> AnyView {
    let Some(sel) = d.shown.get() else {
        return ().into_any();
    };
    match sel {
        map::Sel::Device { name } => device(d, &name),
        map::Sel::Machine { name } => machine(d, &name),
        map::Sel::Asio { .. } => asio(d),
        map::Sel::Service { id } => service(d, &id, true),
        map::Sel::Leg { service, id } => leg(d, &service, &id),
        map::Sel::Video { id } => video(d, &id),
        map::Sel::Link { from, to } => link(d, &from, &to),
        map::Sel::Bridge { to_dante, .. } => bridge(d, to_dante),
    }
}

/// A machine (#260): how many parts it has and how many are in trouble,
/// and its lines in the view shown (its rows').
fn machine(d: Detail, name: &str) -> AnyView {
    let parts = d.all.with(|g| {
        map::machine_node_of(g, name).map(|i| {
            let rows = map::rows_of(g, i);
            let bad = rows
                .iter()
                .filter(|&&r| map::node_state(g, r).0 >= map::State::Warn)
                .count();
            let off = rows.iter().filter(|&&r| map::away(&g.nodes[r])).count();
            (rows.len(), bad, off, map::node_state(g, i).0)
        })
    });
    let Some((count, bad, off, state)) = parts else {
        return ().into_any();
    };
    // Trouble first; else the parts that are off the network.
    let parts_words = match (bad, off) {
        (0, 0) => "all fine".to_owned(),
        (0, off) => format!("{off} offline"),
        (bad, _) => format!("{bad} in trouble"),
    };
    let lines = d.graph.with(|g| {
        map::machine_node_of(g, name).map_or((0, 0), |i| {
            let rows = map::rows_of(g, i);
            let of: Vec<&map::Edge> = g
                .edges
                .iter()
                .filter(|e| rows.contains(&e.from) || rows.contains(&e.to))
                .collect();
            (
                of.len(),
                of.iter().filter(|e| e.state >= map::State::Warn).count(),
            )
        })
    });
    let words = |n: usize| match n {
        0 => "all fine".to_owned(),
        n => format!("{n} in trouble"),
    };
    view! {
        {tile_in("map-fig-parts", "Parts".to_owned(), count.to_string(), parts_words, state, String::new())}
        {tile("map-fig-lines", "Lines here".to_owned(), lines.0.to_string(), words(lines.1), lines.1 > 0)}
    }
    .into_any()
}

/// A device, absent device or video node: its own state, its lines; what
/// the rig service says that is the same program (#259, an OBS box's).
fn device(d: Detail, name: &str) -> AnyView {
    // The quality of the JPEG XS outputs it reports (#245: the strih's
    // program encoder), a figure each.
    // None of a node whose PC is off (#345).
    let sent: Vec<dcontroller_api::VideoConn> = d.m.video.with(|v| match v {
        Some(Ok(v)) if !map::pc_off(v, name) => {
            map::outs_of(v, name).into_iter().cloned().collect()
        }
        _ => Vec::new(),
    });
    // What a camera sends (#381).
    let camera = d.m.video.with(|v| match v {
        Some(Ok(v)) => map::camera_sends(v, name).cloned(),
        _ => None,
    });
    let camera = camera.and_then(|c| quality("map-fig-jxs", &c, "JPEG XS".to_owned()));
    let encoders = sent
        .iter()
        .filter_map(|c| quality("map-fig-encoder", c, map::encoder_name(c)))
        .collect_view();
    // Its lines in the view shown (#213: what is drawn there).
    d.graph.with(|g| {
        let Some(n) = map::node_of(g, name).or_else(|| map::video_node_of(g, name)) else {
            return ().into_any();
        };
        let node = &g.nodes[n];
        let program = node.program.as_ref().map(|p| service(d, &p.id, false));
        let [ins, outs, inside] = map::edges_of(g, n);
        let bad = |l: &[&map::Edge]| l.iter().filter(|e| e.state >= map::State::Warn).count();
        let count = |l: &[&map::Edge]| match (l.len(), bad(l)) {
            (0, _) => "none".to_owned(),
            (k, 0) => format!("{k} · all clean"),
            (k, b) => format!("{k} · {b} in trouble"),
        };
        let (st, word) = map::node_state(g, n);
        // Its service's trouble alone is its Health tile's.
        let said = node.program.as_ref().is_some_and(|p| p.words == word);
        let word_of = |b: Option<&String>| b.map_or_else(|| "–".to_owned(), Clone::clone);
        let own = match node.kind {
            map::NodeKind::Missing => tile(
                "map-fig-state",
                "On the network".to_owned(),
                "no".to_owned(),
                node.lines[1].clone(),
                false,
            )
            .into_any(),
            // Amber or red by its rate (#292).
            map::NodeKind::Video => tile_in(
                "map-fig-state",
                "Capture".to_owned(),
                word_of(node.capture.as_ref().map(|c| &c.0)),
                node.lines[0].clone(),
                node.capture.as_ref().map_or(map::State::Ok, |c| c.1),
                String::new(),
            )
            .into_any(),
            _ => tile(
                "map-fig-state",
                "Clock".to_owned(),
                word_of(node.badge.as_ref().map(|c| &c.0)),
                node.dsync.as_ref().map_or_else(String::new, |c| c.0.clone()),
                node.badge.as_ref().is_some_and(|c| !c.1),
            )
            .into_any(),
        };
        view! {
            {own}
            {program}
            {camera}
            {encoders}
            {tile("map-fig-in", "Receives".to_owned(), ins.len().to_string(), count(&ins), bad(&ins) > 0)}
            {tile("map-fig-out", "Sends".to_owned(), outs.len().to_string(), count(&outs), bad(&outs) > 0)}
            {(!inside.is_empty()).then(|| tile("map-fig-inside", "Inside".to_owned(), inside.len().to_string(), count(&inside), bad(&inside) > 0))}
            {(st >= map::State::Warn && !said).then(|| tile_in("map-fig-trouble", "Its own trouble".to_owned(), "yes".to_owned(), word.clone(), st, String::new()))}
        }
        .into_any()
    })
}

/// An ASIO side: its bridge's two ways now and its underruns.
fn asio(d: Detail) -> AnyView {
    match d.h.bridge.get().as_ref() {
        None => {
            view! { <p class="status" data-testid="map-wait">"Reading the bridge's figures…"</p> }
                .into_any()
        }
        Some(b) => {
            let (a, z) = (hist::bridge_dir(b, true), hist::bridge_dir(b, false));
            let under =
                a.as_ref().map_or(0, |x| x.underruns) + z.as_ref().map_or(0, |x| x.underruns);
            let held = |x: Option<&hist::BridgeDir>| {
                x.map_or_else(|| "–".to_owned(), |x| hist::ms(x.now_us))
            };
            view! {
                {tile("map-held-dante", "Held to Dante".to_owned(), held(a.as_ref()), "now".to_owned(), false)}
                {tile("map-held-asio", "Held to ASIO".to_owned(), held(z.as_ref()), "now".to_owned(), false)}
                {tile("map-underruns", "Underruns in this range".to_owned(), map::num(under), "both ways".to_owned(), under > 0)}
            }
            .into_any()
        }
    }
}

/// A rig service: its health, problems, legs and version. In the panel of
/// its video node (#259, not `whole`) its health with its first problem and
/// its version: the node's tiles count its lines, the details list its
/// problems.
fn service(d: Detail, id: &str, whole: bool) -> AnyView {
    d.m.services.with(|s| {
        let Some(Ok(all)) = s else {
            return ().into_any();
        };
        let Some(x) = all.iter().find(|x| x.id.eq_ignore_ascii_case(id)) else {
            return ().into_any();
        };
        // As its box says it (#345).
        let (state, word, why) = crate::services::now(x);
        let ill = state >= map::State::Warn;
        let lamps = x.lamps().unwrap_or_default();
        // Those in use (#345): the rest is no connection of now.
        let legs: Vec<_> = x.links().into_iter().filter(|l| !l.off).collect();
        let bad_legs = legs
            .iter()
            .filter(|l| {
                d.m.video.with(|v| {
                    let v = v.as_ref().and_then(|v| v.as_ref().ok());
                    crate::services::leg_now(v, all, x, &lamps, l).0 >= map::State::Warn
                })
            })
            .count();
        view! {
            {tile("map-fig-health", "Health".to_owned(), word.to_owned(), why, ill)}
            {whole.then(|| tile("map-fig-problems", "Problems".to_owned(), x.problems.len().to_string(), String::new(), ill && !x.problems.is_empty()))}
            {whole.then(|| tile("map-fig-legs", "Legs".to_owned(), legs.len().to_string(), if bad_legs > 0 { format!("{bad_legs} in trouble") } else { String::new() }, bad_legs > 0))}
            {tile("map-fig-version", "Version".to_owned(), x.version.clone().unwrap_or_else(|| "–".to_owned()), [x.app.clone(), x.run_id.as_ref().map(|r| format!("run {r}"))].into_iter().flatten().collect::<Vec<_>>().join(" · "), false)}
        }
        .into_any()
    })
}

/// A leg: its latency, health, way and problems, as its service says.
fn leg(d: Detail, service: &str, id: &str) -> AnyView {
    let Some((s, l)) = leg_of(d.m, service, id) else {
        return ().into_any();
    };
    // As its line is drawn (#345).
    let (state, words) = d.m.services.with(|all| {
        let all = all.as_ref().and_then(|a| a.as_deref().ok());
        d.m.video.with(|v| {
            let v = v.as_ref().and_then(|v| v.as_ref().ok());
            let lamps = s.lamps().unwrap_or_default();
            crate::services::leg_now(v, all.unwrap_or_default(), &s, &lamps, &l)
        })
    });
    let ill = state >= map::State::Warn;
    let way = if l.way().is_empty() {
        "–".to_owned()
    } else {
        l.way().to_owned()
    };
    view! {
        {tile("map-fig-latency", "Latency".to_owned(), l.latency_us.filter(|_| !l.off).map_or_else(|| "–".to_owned(), map::ms_short), "as its service names it".to_owned(), false)}
        {tile("map-fig-health", "Health".to_owned(), if l.off { "off" } else { state.class() }.to_owned(), words.unwrap_or_default(), ill)}
        {tile("map-fig-way", "Way".to_owned(), way, l.kind.clone(), false)}
        {tile("map-fig-problems", "Problems".to_owned(), l.problems.len().to_string(), String::new(), ill && !l.problems.is_empty())}
    }
    .into_any()
}

/// A JPEG XS line's quality now (#245, camera-box issue 1589): its bpp
/// with its node's own line, its problems; none for a link that names no
/// quality.
fn quality(id: &'static str, c: &dcontroller_api::VideoConn, key: String) -> Option<AnyView> {
    let health = c.quality_health.clone();
    if health.is_none() && c.bpp.is_none() && c.quality_detail.is_none() {
        return None;
    }
    // Amber for warn, red for bad, as its node judges it now.
    let state = map::quality_state(c).unwrap_or(map::State::Unknown);
    let bpp = map::bpp_text(c);
    let value = if bpp.is_empty() {
        health.clone().unwrap_or_else(|| "–".to_owned())
    } else {
        bpp
    };
    let detail = c.quality_detail.clone().unwrap_or_default();
    let problems = health.map(|_| {
        let p = &c.quality_problems;
        let id = if id == "map-fig-encoder" {
            "map-fig-encoder-problems"
        } else {
            "map-video-problems"
        };
        let st = if p.is_empty() { map::State::Ok } else { state };
        tile_in(
            id,
            "Problems".to_owned(),
            p.len().to_string(),
            p.join("; "),
            st,
            String::new(),
        )
    });
    Some(
        view! {
            {tile_in(id, key, value, detail, state, QUALITY_HOVER.to_owned())}
            {problems}
        }
        .into_any(),
    )
}

const QUALITY_HOVER: &str =
    "Bits per pixel, frames per second and loss in the newest 5 s, as the video node judges it.";

/// A video line: its latency, its quality (#245) and frames lost,
/// duplicated, skipped.
fn video(d: Detail, id: &str) -> AnyView {
    let c = video_of(d.m, id);
    let span = d.m.span.get();
    let last = c.as_ref().map_or_else(String::new, |c| {
        format!(
            "{} in the last {}",
            map::num(map::video_window(c, span).0),
            span.words()
        )
    });
    // Nobody reads it while its line is quiet (#345).
    let line = map::Sel::Video { id: id.to_owned() };
    let quiet = d
        .all
        .with(|g| map::edge_of(g, &line).is_some_and(|e| e.quiet));
    let quality = c
        .as_ref()
        .filter(|_| !quiet)
        .and_then(|c| quality("map-video-quality", c, "Quality now".to_owned()));
    match d.m.video_hist.get() {
        None => view! {
            <p class="status" data-testid="map-wait">"Reading the video figures…"</p>
            {quality}
        }
        .into_any(),
        Some(Err(e)) => {
            view! { <p class="status error">{format!("Not readable: {e}")}</p> {quality} }
                .into_any()
        }
        Some(Ok(v)) => {
            let sum =
                |f: fn(&dcontroller_api::VideoPoint) -> u64| v.points.iter().map(f).sum::<u64>();
            let (lost, dup, skip) = (sum(|p| p.lost), sum(|p| p.duplicated), sum(|p| p.skipped));
            let range_s = v.to.saturating_sub(v.from).unsigned_abs();
            let most = v
                .points
                .iter()
                .filter_map(|p| p.latency_ms)
                .fold(None, |a: Option<f64>, x| Some(a.map_or(x, |a| a.max(x))));
            // A JPEG XS link's loss is damaged pictures, its slices beside.
            let jxs = c.as_ref().is_some_and(|c| c.kind == "jxs");
            let slices = sum(|p| p.slices);
            let (loss, loss_sub, loss_hover) = if jxs {
                (
                    "Damaged pictures",
                    format!("in this range · {last} · {} slices lost", map::num(slices)),
                    DAMAGED_HOVER,
                )
            } else {
                ("Frames lost", format!("in this range · {last}"), "")
            };
            let resend = c.as_ref().and_then(|c| video_resend(c, &v));
            let why = c.as_ref().filter(|_| jxs).and_then(|c| video_why(c, &v));
            let fmt = |x: Option<f64>| x.map_or_else(|| "–".to_owned(), |x| format!("{x:.1} ms"));
            view! {
                {tile("map-video-latency", "Latency now".to_owned(), fmt(c.as_ref().and_then(|c| c.latency_ms)), format!("most in this range {}", fmt(most)), false)}
                {quality}
                {tile_titled("map-video-lost", loss.to_owned(), map::num(lost), loss_sub, lost > 0, loss_hover.to_owned())}
                {why}
                {resend}
                // Duplicated or skipped is amber by its rate, as its line
                // (#245, #292).
                {tile_in("map-video-dup", "Frames duplicated".to_owned(), map::num(dup), "in this range: a frame shown twice".to_owned(), map::unlost_state(dup, range_s), String::new())}
                {tile_in("map-video-skipped", "Frames skipped".to_owned(), map::num(skip), "in this range: dropped as late".to_owned(), map::unlost_state(skip, range_s), String::new())}
            }
            .into_any()
        }
    }
}

/// A JPEG XS line's resend (#281): its reserve now, and in the chart's
/// range what was asked again, what came in time and what came too late;
/// nothing while its node publishes none of it.
fn video_resend(
    c: &dcontroller_api::VideoConn,
    v: &dcontroller_api::VideoHistory,
) -> Option<impl IntoView + use<>> {
    let reserve = c.resend_hold_ms.map(|ms| {
        let value = if ms == 0 {
            "off".to_owned()
        } else {
            format!("{ms} ms")
        };
        tile_titled(
            "map-video-reserve",
            "Resend reserve".to_owned(),
            value,
            "now".to_owned(),
            false,
            RESERVE_HOVER.to_owned(),
        )
    });
    let counts = c.resend.map(|_| {
        let mut r = dcontroller_api::VideoResend::default();
        v.points
            .iter()
            .filter_map(|p| p.resend)
            .for_each(|x| r += x);
        let range = "in this range".to_owned();
        view! {
            {tile_titled("map-video-asked", "Asked again".to_owned(), format!("{} + {}", map::num(r.asked_packets), map::num(r.asked_slices)),
                format!("packets + whole slices {range}"), false, ASKED_HOVER.to_owned())}
            {tile_titled("map-video-recovered", "Recovered".to_owned(), map::num(r.recovered),
                format!("packets {range}"), false, SAVED_HOVER.to_owned())}
            {tile_titled("map-video-too-late", "Too late".to_owned(), map::num(r.too_late),
                format!("slices {range}"), r.too_late > 0, TOO_LATE_HOVER.to_owned())}
        }
    });
    (reserve.is_some() || counts.is_some()).then(|| view! { {reserve} {counts} })
}

/// Where a JPEG XS line lost its pictures in the chart's range (#283): the
/// main place, and its PC's last loss; nothing while it lost none.
fn video_why(
    c: &dcontroller_api::VideoConn,
    v: &dcontroller_api::VideoHistory,
) -> Option<impl IntoView + use<>> {
    let r = crate::videoloss::reason(&c.node, v)?;
    let last = crate::videoloss::last(v).map(|l| {
        tile_titled(
            "map-video-last-loss",
            format!("Last loss on {}", c.node),
            pages::time_text(l.t),
            l.words(),
            false,
            LAST_LOSS_HOVER.to_owned(),
        )
    });
    Some(view! {
        {tile_titled("map-video-why", "Where it was lost".to_owned(), r.main.to_owned(), r.detail, true, WHY_HOVER.to_owned())}
        {last}
    })
}

const WHY_HOVER: &str = "Each lost picture by what its receiving PC counted within 30 s. The packets are the whole PC's, not this line's alone.";
const LAST_LOSS_HOVER: &str =
    "How busy the whole PC was then, and its busiest programs, each in percent of the whole PC.";
const DAMAGED_HOVER: &str =
    "Pictures shown with a slice of the one before in place of a lost one, or too broken to show.";
const RESERVE_HOVER: &str = "How long the receiver waits for a lost packet to come again.";
const ASKED_HOVER: &str = "Lost on the way and asked again from the sender, each counted once.";
const SAVED_HOVER: &str =
    "Packets that came after they were asked again, in time for their picture.";
const TOO_LATE_HOVER: &str = "Slices still missing when their picture had to be shown.";

/// A Dante line: its latency, typical lateness, worst peak, late packets.
fn link(d: Detail, from: &str, to: &str) -> AnyView {
    let sum =
        d.m.links
            .with(|l| map::summary_of(l.as_ref().and_then(|r| r.as_ref().ok()), from, to).cloned());
    let span = d.m.span.get();
    let accepted = sum.as_ref().is_some_and(|s| s.late_accepted);
    let last = sum.as_ref().map_or_else(
        || "not measured".to_owned(),
        |s| format!("{} in the last {}", map::num(span.late(s)), span.words()),
    );
    match d.h.data.get() {
        None => {
            view! { <p class="status" data-testid="map-wait">"Reading the history…"</p> }.into_any()
        }
        Some(Err(e)) => {
            view! { <p class="status error">{format!("Not readable: {e}")}</p> }.into_any()
        }
        Some(Ok(hd)) => {
            let one = hist::only_source(&hd, from);
            // No latency recorded yet (a new receiver's flows are read
            // within a minute): the resend counts the server has still show.
            let Some(s) = hist::by_source(&one).into_iter().next() else {
                return view! {
                    <p class="status" data-testid="map-nothing">{format!("Nothing recorded for {from} → {to} in this range.")}</p>
                    {resend(d, &hd, from, to)}
                }
                .into_any();
            };
            let lat = s
                .latencies
                .iter()
                .map(|&l| hist::ms(l))
                .collect::<Vec<_>>()
                .join(", ");
            let over = s.peak_latency_us > 0 && s.peak_us > s.peak_latency_us;
            // One judge for its late packets (#351), here over the range.
            let late = map::late_state(s.late_total, accepted, hd.to - hd.from);
            let peak = if over { late } else { map::State::Ok };
            let range = if accepted && s.late_total > 0 {
                "in this range, accepted"
            } else {
                "in this range"
            };
            let share = if s.peak_latency_us > 0 {
                format!(
                    "{} % of the latency",
                    u64::from(s.peak_us) * 100 / u64::from(s.peak_latency_us)
                )
            } else {
                String::new()
            };
            view! {
                {tile("map-latency", format!("Latency (set on {to})"), if lat.is_empty() { "–".to_owned() } else { lat }, "a packet later than this is not played".to_owned(), false)}
                {tile("map-typical", "Typical lateness".to_owned(), hist::typical_us(&s).map_or_else(|| "–".to_owned(), hist::ms), "most packets arrive this late".to_owned(), false)}
                {tile_in("map-worst", "Worst peak".to_owned(), hist::ms(s.peak_us), if over { "over the latency".to_owned() } else { share }, peak, String::new())}
                {tile_in("map-late", "Late packets (not played)".to_owned(), map::num(s.late_total), format!("{range} · {last}"), late, String::new())}
                {resend(d, &hd, from, to)}
            }
            .into_any()
        }
    }
}

/// A Dante line's resend (#219): recovered and still missing in the
/// chart's range, only while the link is on or with counts; what the late
/// originals filled (dstack v0.6.278), only when there is any.
fn resend(
    d: Detail,
    hd: &dcontroller_api::History,
    from: &str,
    to: &str,
) -> Option<impl IntoView + use<>> {
    let line = d.m.links.with(|l| {
        crate::resend::line_of(l.as_ref().and_then(|r| r.as_ref().ok()), from, to).cloned()
    });
    let (rec, miss) = crate::resend::range_sums(hd, from);
    let filled = crate::resend::range_filled(hd, from);
    if !line.as_ref().is_some_and(|l| l.on) && rec + miss + filled == 0 {
        return None;
    }
    let exact = line.as_ref().is_some_and(|l| l.exact);
    let span = d.m.span.get();
    let (wrec, wmiss) = line
        .as_ref()
        .map_or((0, 0), |l| crate::resend::in_window(l, span));
    let wfilled = line
        .as_ref()
        .map_or(0, |l| l.filled_late[crate::resend::window_of(span)]);
    let last = |n: u64| {
        format!(
            "in this range · {} in the last {}",
            map::num(n),
            span.words()
        )
    };
    Some(view! {
        {tile_titled("map-recovered", "Recovered".to_owned(), map::num(rec), last(wrec), false,
            RECOVERED_HOVER.to_owned())}
        {tile_titled("map-missing", "Still missing".to_owned(), map::num(miss), last(wmiss), miss > 0,
            missing_hover(exact).to_owned())}
        {(filled > 0).then(|| tile_titled("map-filled", "Filled late".to_owned(), map::num(filled), last(wfilled), false,
            FILLED_HOVER.to_owned()))}
    })
}

/// A bridge's way: held now, most in the range, underruns.
fn bridge(d: Detail, to_dante: bool) -> AnyView {
    match d
        .h
        .bridge
        .get()
        .as_ref()
        .and_then(|b| hist::bridge_dir(b, to_dante))
    {
        None => {
            view! { <p class="status" data-testid="map-wait">"Reading the bridge's figures…"</p> }
                .into_any()
        }
        Some(x) => {
            let cause = match x.cause.as_str() {
                "none" | "" => String::new(),
                "driver" => " · latest cause: driver callback late".to_owned(),
                other => format!(" · latest cause: {other}"),
            };
            view! {
                {tile("map-held", "Held in the bridge".to_owned(), hist::ms(x.now_us), if x.measured { "now, from one card to the other".to_owned() } else { "now, from its settings (the device gives no measured time)".to_owned() }, false)}
                {tile("map-most", "Most in this range".to_owned(), hist::ms(x.most_us), String::new(), false)}
                {tile("map-underruns", "Underruns in this range".to_owned(), map::num(x.underruns), format!("blocks played as silence{cause}"), x.underruns > 0)}
            }
            .into_any()
        }
    }
}

/// The Still missing tile's hover: the receiver's own count (dstack
/// v0.6.278) or the estimate of an older one.
fn missing_hover(exact: bool) -> &'static str {
    if exact { EXACT_HOVER } else { ABOUT_HOVER }
}

const RECOVERED_HOVER: &str = "Lost on the wire, asked again from its source and played in time.";
const FILLED_HOVER: &str = "Lost on the wire at first, then the late original came in time and was played: no resend needed.";
const EXACT_HOVER: &str = "Lost and not recovered in time: gaps the audio had. The receiver's own count of packets given up at the playout point.";
const ABOUT_HOVER: &str = "Lost and not recovered in time: gaps the audio had. About: lost minus recovered, a hole counted once it is open at two reads in a row (the receiver runs dstack older than 0.6.278).";
