//! The tables of the panel under the Map (#213: every choice has them): a
//! Dante line's flows and its receiver's other connections, a bridge's two
//! ways, a video line's ends, a box's connections, a service's status, a
//! leg's own row.

use super::super::*;
use super::Detail;
use super::rows::{Row, links_head, row, row_of, video_of};
use crate::mappage::MapCtl;

/// The ways to the chosen box's pages (who needs them needs them fast),
/// then the tables for what is shown.
pub(super) fn tables(d: Detail) -> AnyView {
    view! { {ways(d)} {shown(d)} }.into_any()
}

/// The addresses of the chosen box's pages inside the rig's own network
/// (#345), for when the published names do not answer.
fn ways(d: Detail) -> Option<impl IntoView> {
    let i = d.chosen_box()?;
    let all = d.all.with(|g| map::address::ways(g, i));
    let lines = all.into_iter().map(|w| {
        let links = w.local.into_iter().map(|url| {
            let words = dcontroller_api::typed_inside(&url).to_owned();
            view! { <a href=url target="_blank" rel="noopener noreferrer" data-testid="map-way">{words}</a> }
        });
        view! {
            <p class="ways" data-testid="map-ways">
                <span class="muted">{w.of}</span>
                {links.collect_view()}
            </p>
        }
    });
    Some(lines.collect_view())
}

fn shown(d: Detail) -> AnyView {
    let Some(sel) = d.shown.get() else {
        return ().into_any();
    };
    match sel {
        map::Sel::Link { from, to } => link(d, &from, &to),
        map::Sel::Bridge { .. } => {
            // Its two ways now (#117), as the Devices page showed them.
            let lines =
                d.h.bridge
                    .get()
                    .and_then(|b| b.points.last().cloned())
                    .map(pages::bridge_lines);
            let table =
                d.h.bridge
                    .get()
                    .as_ref()
                    .and_then(hist::bridge_now)
                    .map(pages::bridge_table);
            view! { {lines} {table} }.into_any()
        }
        map::Sel::Video { id } => video(d.m, &id),
        map::Sel::Service { id } => view! { <crate::svcpanel::Status id=id leg=None/> }.into_any(),
        map::Sel::Leg { service, id } => {
            view! { <crate::svcpanel::LegRow service=service id=id/> }.into_any()
        }
        map::Sel::Machine { name } => machine(d, &name),
        // A box's lines in the view shown (#213: what is drawn there).
        map::Sel::Device { .. } | map::Sel::Asio { .. } => {
            d.graph
                .with(|g| match map::chosen_box(g, d.shown.get().as_ref()) {
                    // An OBS box's node (#259): its service's status too.
                    Some(n) => {
                        let status = g.nodes[n].program.as_ref().map(|p| {
                            view! { <crate::svcpanel::Status id=p.id.clone() leg=None/> }
                        });
                        view! { {connections(d.m, g, n)} {status} }.into_any()
                    }
                    None => {
                        view! { <p class="muted" data-testid="map-dev-none">"No connection."</p> }
                            .into_any()
                    }
                })
        }
    }
}

/// A machine's parts (#260): each with what it is and its own state; its
/// name (a service's app, its address under "What") opens that part's
/// panel, as a click on its row does.
fn machine(d: Detail, name: &str) -> AnyView {
    let rows: Vec<(String, String, String, String, map::State, String)> = d.all.with(|g| {
        map::machine_node_of(g, name).map_or_else(Vec::new, |i| {
            map::rows_of(g, i)
                .into_iter()
                .map(|r| {
                    let n = &g.nodes[r];
                    let (state, words) = map::node_state(g, r);
                    let what = match n.kind {
                        map::NodeKind::Service => format!("rig service · {}", n.name),
                        // An OBS box's node is its service too (#259).
                        map::NodeKind::Video => n.program.as_ref().map_or_else(
                            || n.lines[0].clone(),
                            |p| format!("{} · rig service · {}", n.lines[0], p.id),
                        ),
                        map::NodeKind::Missing => format!("Dante device · {}", n.lines[0]),
                        _ if n.lines[0].is_empty() => "Dante device".to_owned(),
                        _ => format!("Dante device · {}", n.lines[0]),
                    };
                    let hash = map::node_sel(g, r).map_or_else(String::new, |s| s.hash());
                    let named = map::machines::part_name(n).to_owned();
                    (n.name.clone(), named, what, hash, state, words)
                })
                .collect()
        })
    });
    if rows.is_empty() {
        return ().into_any();
    }
    let body = rows
        .into_iter()
        .map(|(part, named, what, hash, state, words)| {
            let (class, text) = super::rows::box_chip(state, words);
            view! {
                <tr data-testid="map-machine-part" data-part=part data-state=state.class()>
                    <td><a class="strong" href=hash data-testid="map-machine-part-open">{named}</a></td>
                    <td class="muted">{what}</td>
                    <td><span class=class>{text}</span></td>
                </tr>
            }
        })
        .collect_view();
    view! {
        <div class="table-wrap">
        <table class="grid" data-testid="map-machine-parts">
            <thead><tr><th>"Part"</th><th>"What"</th><th>"State"</th></tr></thead>
            <tbody>{body}</tbody>
        </table>
        </div>
    }
    .into_any()
}

/// A table of a box's connections (#213: every box's panel has one):
/// into it, out of it, inside it; "No connection." when it has none.
fn connections(m: MapCtl, g: &map::Graph, n: usize) -> AnyView {
    let [ins, outs, inside] = map::edges_of(g, n);
    let links = m.links.get();
    let links = links.as_ref().and_then(|r| r.as_ref().ok());
    let rows = |edges: Vec<&map::Edge>, other: fn(&map::Edge) -> usize, word: &str| -> Vec<Row> {
        edges
            .into_iter()
            .map(|e| {
                let name = format!("{word} {}", g.nodes[other(e)].name);
                row_of(g, e, name.trim().to_owned(), links)
            })
            .collect()
    };
    let groups = [
        ("Receives", "map-dev-in", rows(ins, |e| e.from, "from")),
        ("Sends", "map-dev-out", rows(outs, |e| e.to, "to")),
        (
            "Inside (its ASIO bridge)",
            "map-dev-bridge",
            rows(inside, |e| e.from, ""),
        ),
    ];
    let none = groups.iter().all(|(_, _, r)| r.is_empty());
    let span = m.span.get();
    let tables = groups
        .into_iter()
        .filter(|(_, _, r)| !r.is_empty())
        .map(|(title, id, rows)| {
            view! {
                <h3 class="sub">{title}</h3>
                <div class="table-wrap">
                <table class="grid links" data-testid=id>
                    {links_head(span)}
                    <tbody>{rows.into_iter().map(|r| row(r, span)).collect_view()}</tbody>
                </table>
                </div>
            }
        })
        .collect_view();
    view! {
        {tables}
        {none.then(|| view! { <p class="muted" data-testid="map-dev-none">"No connection."</p> })}
    }
    .into_any()
}

/// A Dante line: its flows, and its receiver's other connections, each
/// with its window (#142, as mockup v2): from one connection to the next
/// without going back to the schema.
fn link(d: Detail, from: &str, to: &str) -> AnyView {
    let rows = d.h.data.with(|x| {
        x.as_ref().and_then(|r| r.as_ref().ok()).map(|hd| {
            let one = hist::only_source(hd, from);
            (hist::by_source(&one), hd.tier_s, hd.to - hd.from)
        })
    });
    let accepted = d.m.links.with(|l| {
        map::summary_of(l.as_ref().and_then(|r| r.as_ref().ok()), from, to)
            .is_some_and(|s| s.late_accepted)
    });
    let table = rows.filter(|(g, ..)| !g.is_empty()).map(|(groups, tier, secs)| {
        let body: Vec<AnyView> = groups
            .iter()
            .map(|s| {
                let late = map::late_state(s.late_total, accepted, secs);
                pages::source_row(hist::LINK_COLOR.to_owned(), s, tier, late).into_any()
            })
            .collect();
        view! {
            <div class="table-wrap">
            <table class="grid" data-testid="map-flows">
                <thead><tr><th></th><th>"From"</th><th>"Late (not played)"</th><th>"Worst peak"</th><th>"Latency"</th><th>"Past latency"</th><th>"Distribution"</th></tr></thead>
                <tbody>{body}</tbody>
            </table>
            </div>
        }
    });
    let others: Vec<Row> = d.graph.with(|g| {
        let Some(n) = map::node_of(g, to) else {
            return Vec::new();
        };
        let links = d.m.links.get();
        let links = links.as_ref().and_then(|r| r.as_ref().ok());
        let [ins, outs, inside] = map::edges_of(g, n);
        ins.into_iter()
            .map(|e| (e, format!("from {}", g.nodes[e.from].name)))
            .chain(
                outs.into_iter()
                    .map(|e| (e, format!("to {}", g.nodes[e.to].name))),
            )
            .chain(inside.into_iter().map(|e| (e, String::new())))
            .filter(|(e, _)| {
                !matches!(&e.sel, map::Sel::Link { from: f, to: t }
                    if f.eq_ignore_ascii_case(from) && t.eq_ignore_ascii_case(to))
            })
            .map(|(e, name)| row_of(g, e, name, links))
            .collect()
    });
    let span = d.m.span.get();
    let others = (!others.is_empty()).then(|| {
        view! {
            <h3 class="sub">{format!("Other connections of {to}")}</h3>
            <div class="table-wrap">
            <table class="grid links" data-testid="map-others">
                {links_head(span)}
                <tbody>{others.into_iter().map(|r| row(r, span)).collect_view()}</tbody>
            </table>
            </div>
        }
    });
    view! { {table} {others} }.into_any()
}

/// A video line: where it comes from and goes into, what reports it.
fn video(m: MapCtl, id: &str) -> AnyView {
    let rows = video_of(m, id).map(|c| {
        let from = map::video_from(&c).to_owned();
        let into = if c.sink_input.is_empty() {
            c.sink.clone()
        } else {
            format!("{} · {}", c.sink, c.sink_input)
        };
        let latency = c
            .latency_ms
            .map_or_else(|| "not measured".to_owned(), |l| format!("{l:.1} ms"));
        [
            ("From", from),
            ("Into", into),
            ("Kind", c.kind.clone()),
            ("Reported by", c.node.clone()),
            ("Latency now", latency),
        ]
    });
    // Every loss of the last two days (#283), newest first.
    let losses = m.video_hist.with(|h| match h {
        Some(Ok(h)) => crate::videoloss::rows(h),
        _ => Vec::new(),
    });
    let cut = (losses.len() > crate::videoloss::ROWS).then(
        || view! { <p class="muted small">{format!("the newest {}", crate::videoloss::ROWS)}</p> },
    );
    let losses: Vec<_> = losses.into_iter().take(crate::videoloss::ROWS).collect();
    let losses = (!losses.is_empty()).then(|| {
        view! {
            {cut}
            <div class="table-wrap">
            <table class="grid" data-testid="map-video-losses">
                <thead><tr><th title="The last 48 hours by the minute, whatever the Map's range; the PC as it was at the minute's busiest loss.">"Lost at, last 48 h"</th><th>"Where"</th><th>"PC busy"</th><th>"Programs, % of the PC"</th></tr></thead>
                <tbody>{losses.into_iter().map(|l| view! {
                    <tr data-testid="map-video-loss"><td>{pages::time_text(l.t)}</td><td>{l.place}</td><td class="num">{l.busy}</td><td>{l.top}</td></tr>
                }).collect_view()}</tbody>
            </table>
            </div>
        }
    });
    let conn = rows.map(|rows| {
        view! {
            <div class="table-wrap">
            <table class="grid" data-testid="map-video-conn">
                <tbody>{rows.into_iter().map(|(k, v)| view! { <tr><th>{k}</th><td>{v}</td></tr> }).collect_view()}</tbody>
            </table>
            </div>
        }
    });
    view! { {losses} {conn} }.into_any()
}
