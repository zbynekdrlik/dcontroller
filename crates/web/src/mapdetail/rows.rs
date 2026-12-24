//! The rows and chips the Map's panel and tables share (#122, #213): a
//! connection's row with its figures in the window, a state's chip, a
//! figure tile.

use super::super::*;
use crate::mappage::MapCtl;
use dcontroller_api::Links;

/// What kind of connection a chip speaks of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Kind {
    Dante,
    Bridge,
    Video,
    /// A rig service's leg (#198): its own health, as its service reports
    /// it.
    Leg,
}

pub(crate) fn kind_of(sel: &map::Sel) -> Kind {
    match sel {
        map::Sel::Bridge { .. } => Kind::Bridge,
        map::Sel::Video { .. } => Kind::Video,
        map::Sel::Leg { .. } => Kind::Leg,
        _ => Kind::Dante,
    }
}

/// A state's chip, in the window shown (#200, #235).
pub(crate) fn chip(state: map::State, kind: Kind) -> (&'static str, String) {
    chip_in(state, kind, expect_context::<MapCtl>().span.get_untracked())
}

/// [`chip`] in a given window.
fn chip_in(state: map::State, kind: Kind, span: map::Span) -> (&'static str, String) {
    match (state, kind) {
        (map::State::Ok, Kind::Leg) => ("chip ok", "ok".to_owned()),
        (map::State::Warn, Kind::Leg) => ("chip warn", "warn".to_owned()),
        (map::State::Bad, Kind::Leg) => ("chip bad", "bad".to_owned()),
        (map::State::Bad, Kind::Dante) => (
            "chip bad",
            format!("late packets in the last {}", span.words()),
        ),
        (map::State::Warn, Kind::Dante) => (
            "chip warn",
            format!("late packets in the last {}", span.words()),
        ),
        (map::State::Warn, Kind::Bridge) => (
            "chip warn",
            format!("underruns in the last {}", span.words()),
        ),
        (map::State::Bad, Kind::Video) => (
            "chip bad",
            format!("frames damaged or lost in the last {}", span.words()),
        ),
        (map::State::Bad, Kind::Bridge) => (
            "chip bad",
            format!("underruns in the last {}", span.words()),
        ),
        (map::State::Warn, Kind::Video) => (
            "chip warn",
            format!("frames duplicated or skipped in the last {}", span.words()),
        ),
        (map::State::Ok, Kind::Dante) => ("chip ok", "no late packets".to_owned()),
        (map::State::Ok, Kind::Video) => ("chip ok", "no frames damaged or lost".to_owned()),
        (map::State::Ok, Kind::Bridge) => ("chip ok", "no underruns".to_owned()),
        (map::State::Unknown, Kind::Leg) => ("chip none", "unknown".to_owned()),
        (map::State::Unknown, _) => ("chip none", "not measured".to_owned()),
    }
}

/// A line's chip: its kind's words for its state, or the line's own when
/// they say more (#219: still missing, the resend link).
pub(crate) fn edge_chip(e: &map::Edge) -> (&'static str, String) {
    let (class, text) = chip(e.state, kind_of(&e.sel));
    (class, e.words.clone().unwrap_or(text))
}

/// A rig service's leg (#198) as the service last reported it.
pub(crate) fn leg_of(
    m: MapCtl,
    service: &str,
    id: &str,
) -> Option<(
    dcontroller_api::service::Service,
    dcontroller_api::service::Link,
)> {
    m.services.with(|s| {
        let s = s
            .as_ref()?
            .as_ref()
            .ok()?
            .iter()
            .find(|x| x.id.eq_ignore_ascii_case(service))?;
        let l = s.links().into_iter().find(|l| l.id == id)?;
        Some((s.clone(), l))
    })
}

/// A video connection's words: what it carries and who reports it.
pub(crate) fn video_of(m: MapCtl, id: &str) -> Option<dcontroller_api::VideoConn> {
    m.video.with(|v| {
        v.as_ref()
            .and_then(|r| r.as_ref().ok())
            .and_then(|v| v.connections.iter().find(|c| c.id == id).cloned())
    })
}

/// A connection's row: `name` for a Dante connection, the bridge's own
/// wording for its two ways.
pub(crate) fn row_of(g: &map::Graph, e: &map::Edge, name: String, links: Option<&Links>) -> Row {
    let sum = match &e.sel {
        map::Sel::Link { from, to } => map::summary_of(links, from, to).cloned(),
        _ => None,
    };
    let bridge = matches!(e.sel, map::Sel::Bridge { .. });
    Row {
        hash: e.sel.hash(),
        name: match e.sel {
            map::Sel::Bridge { to_dante: true, .. } => format!("{} → Dante", g.nodes[e.from].name),
            map::Sel::Bridge { .. } => format!("Dante → {}", g.nodes[e.to].name),
            _ => name,
        },
        label: e.label.clone(),
        // A rig service's leg (#206): no figure of its own; its hover (its
        // kind first) on the row, as on its line.
        title: if e.leg.is_some() {
            e.title.clone()
        } else {
            String::new()
        },
        lost: e.lost.clone(),
        chip: edge_chip(e),
        sum,
        bridge,
    }
}

/// One connection of the chosen device, as its table shows it.
pub(crate) struct Row {
    pub(crate) hash: String,
    name: String,
    label: String,
    /// The row's hover: a leg's kind, values and problems; else none.
    title: String,
    lost: Option<String>,
    chip: (&'static str, String),
    sum: Option<dcontroller_api::LinkSummary>,
    /// A bridge's own way: no packet history, its underruns as the loss.
    bridge: bool,
}

/// The head of a table of connections: the window's figures name the
/// Map's one time choice (#200).
pub(crate) fn links_head(span: map::Span) -> impl IntoView {
    let w = span.label();
    view! {
        <thead><tr>
            <th>"Connection"</th><th>"Last hour"</th><th>"Latency"</th><th>"Typical"</th>
            <th data-testid="links-head-peak">{format!("Worst peak {w}")}</th>
            <th data-testid="links-head-late-s">{format!("Late seconds {w}")}</th>
            <th data-testid="links-head-late">{format!("Late packets {w}")}</th>
            <th>"State"</th>
        </tr></thead>
    }
}

pub(crate) fn row(r: Row, span: map::Span) -> impl IntoView {
    row_marked(r, false, span)
}

/// A table's number in the colour of its state.
pub(crate) fn num_class(state: map::State) -> &'static str {
    match state {
        map::State::Bad => "num bad strong",
        map::State::Warn => "num warn strong",
        map::State::Ok | map::State::Unknown => "num",
    }
}

/// A connection's row; `on` marks the one that shows below. Its figures
/// are those of `span`, the Map's time choice (#200).
pub(crate) fn row_marked(r: Row, on: bool, span: map::Span) -> impl IntoView {
    let go = {
        let hash = r.hash.clone();
        move |_| {
            let _ = window().location().set_hash(&hash);
        }
    };
    let dash = || "–".to_owned();
    // Late packets and their seconds in the line's own colour (#351).
    let late_class = r
        .sum
        .as_ref()
        .map_or("num", |s| num_class(map::link_state(s, span)));
    let late =
        |n: u64| view! { <td class=late_class data-testid="late-packets">{map::num(n)}</td> };
    // The seconds of the window with a late packet (#130: the Overview's
    // column, now here; the window since #200).
    let f = r.sum.as_ref().map(|s| span.figures(s));
    let late_s = f.map_or_else(dash, |f| map::num(f.late_s));
    let (typical, worst, late_n) = match (&r.sum, f) {
        (Some(s), Some(f)) => (
            hist::ms(s.typical_us),
            hist::ms(f.peak_us),
            late(f.late).into_any(),
        ),
        // A video or bridge line: what it lost in the window.
        _ => (
            dash(),
            dash(),
            view! { <td class=if r.lost.is_some() { "num bad strong" } else { "num" } data-testid="late-packets">{r.lost.clone().unwrap_or_else(|| if r.bridge { "0".to_owned() } else { dash() })}</td> }.into_any(),
        ),
    };
    // A rig service's leg has no figure on its line (#206): a dash.
    let label = if r.label.is_empty() { dash() } else { r.label };
    view! {
        <tr class=if on { "click sel" } else { "click" } data-testid="map-dev-row" data-use="1" data-edge=r.hash.clone()
            title=(!r.title.is_empty()).then_some(r.title) on:click=go>
            <td><a class="strong" href=r.hash.clone() data-testid="map-dev-row-open">{r.name}</a></td>
            <td>{r.sum.as_ref().map(|s| pages::spark_of(&s.spark, "spark"))}</td>
            <td class="num">{label}</td>
            <td class="num">{typical}</td>
            <td class="num">{worst}</td>
            <td class=late_class data-testid="late-seconds">{late_s}</td>
            {late_n}
            <td><span class=r.chip.0>{r.chip.1}</span></td>
        </tr>
    }
}

/// One figure of the chosen connection.
pub(crate) fn tile(
    id: &'static str,
    key: String,
    value: String,
    sub: String,
    bad: bool,
) -> impl IntoView {
    tile_titled(id, key, value, sub, bad, String::new())
}

/// A figure with its explanation in its hover (#192: never standing
/// text); an empty `title` is none.
pub(crate) fn tile_titled(
    id: &'static str,
    key: String,
    value: String,
    sub: String,
    bad: bool,
    title: String,
) -> impl IntoView {
    let state = if bad { map::State::Bad } else { map::State::Ok };
    tile_in(id, key, value, sub, state, title)
}

/// A figure coloured by a state (#245): red for bad, amber for warn
/// (frames duplicated or skipped, a JPEG XS link its node judges warn).
pub(crate) fn tile_in(
    id: &'static str,
    key: String,
    value: String,
    sub: String,
    state: map::State,
    title: String,
) -> impl IntoView {
    let class = match state {
        map::State::Bad => "fig bad",
        map::State::Warn => "fig warn",
        map::State::Ok | map::State::Unknown => "fig",
    };
    view! {
        <div class=class data-testid=id
            title=(!title.is_empty()).then_some(title)>
            <div class="k">{key}</div>
            <div class="v">{value}</div>
            <div class="s">{sub}</div>
        </div>
    }
}

/// A box's own state as its chip (#213): the same words its frame's
/// colour speaks of.
pub(crate) fn box_chip(state: map::State, word: String) -> (&'static str, String) {
    let class = match state {
        map::State::Ok => "chip ok",
        map::State::Warn => "chip warn",
        map::State::Bad => "chip bad",
        map::State::Unknown => "chip none",
    };
    (class, word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_amber_line_never_has_a_green_chip() {
        // Late packets colour a Dante line amber from the second a minute
        // (#345); its panel said "no late packets" in green.
        let span = map::Span::M5;
        assert_eq!(
            chip_in(map::State::Warn, Kind::Dante, span),
            (
                "chip warn",
                format!("late packets in the last {}", span.words())
            )
        );
        for kind in [Kind::Dante, Kind::Video, Kind::Bridge, Kind::Leg] {
            let (class, words) = chip_in(map::State::Warn, kind, span);
            assert_eq!(class, "chip warn", "{kind:?}: {words}");
        }
    }

    #[test]
    fn a_chip_names_the_window_shown_for_every_kind() {
        // #235: the Map opens on 5 min; a bridge's state follows the window
        // (`Span::underruns`, #200), so its words do too.
        for span in map::Span::ALL {
            let words = span.words();
            for (kind, said) in [
                (Kind::Dante, "late packets"),
                (Kind::Video, "frames damaged or lost"),
                (Kind::Bridge, "underruns"),
            ] {
                assert_eq!(
                    chip_in(map::State::Bad, kind, span),
                    ("chip bad", format!("{said} in the last {words}")),
                    "{kind:?} {span:?}"
                );
            }
        }
    }
}
