//! The panel under the Map (#213, owner 8.12.2026: one layout for every
//! choice). A Dante device, an absent device, an ASIO side, a video node,
//! a rig service, a leg, a machine (#260) and every kind of line show the same parts in the
//! same order: title, state, what, figures (`figures.rs`), the chart when
//! there is one, the live channel meters of a chosen Dante line or box
//! (`panelmeters.rs`, #221), tables (`tables.rs`, under a closed "Details",
//! #221), actions (`actions.rs`). It stays mounted across the polls, so its
//! chart keeps its zoom (`Hist`).

use super::*;
use crate::mappage::MapCtl;
use pages::{Hist, RangeHead};
use wasm_bindgen::JsCast;

mod actions;
mod figures;
mod rows;
mod tables;
mod words;

pub(crate) use rows::{Row, chip, kind_of, links_head, num_class, row_marked, row_of};
use rows::{box_chip, video_of};

/// What every part of the panel reads: the whole rig, the view shown, the
/// choice (or the worst line while none is chosen), the history, the Map's
/// state and the device list.
#[derive(Clone, Copy)]
struct Detail {
    all: Memo<map::Graph>,
    graph: Memo<map::Graph>,
    shown: Memo<Option<map::Sel>>,
    h: Hist,
    m: MapCtl,
    ctl: Ctl,
    /// What the actions read of the drawing and of the lines' figures, each
    /// its own memo: they are drawn again when it changes, never on every
    /// read (which threw away what was typed in a service's settings and a
    /// card's note).
    place: Memo<Option<actions::Place>>,
    node: Memo<Option<String>>,
    drawn: Memo<actions::Drawn>,
}

impl Detail {
    /// The box the choice names in the whole rig, of any kind.
    fn chosen_box(&self) -> Option<usize> {
        self.all
            .with(|g| map::chosen_box(g, self.shown.get().as_ref()))
    }
}

/// The panel under the Map (#213): one layout for every choice — title,
/// state, what, figures, the chart when there is one, tables, actions.
/// `all` is the whole rig, `graph` the view shown, `shown` the choice (or
/// the worst line while none is chosen).
#[component]
pub fn MapDetail(
    all: Memo<map::Graph>,
    graph: Memo<map::Graph>,
    shown: Memo<Option<map::Sel>>,
) -> impl IntoView {
    let ctl = expect_context::<Ctl>();
    let h = expect_context::<Hist>();
    let m = expect_context::<MapCtl>();
    let d = Detail {
        all,
        graph,
        shown,
        h,
        m,
        ctl,
        place: Memo::new(move |_| actions::place_of(graph, shown)),
        node: Memo::new(move |_| actions::node_of_service(graph, shown)),
        drawn: Memo::new(move |_| actions::drawn_of(all, m, ctl, shown)),
    };
    let chart_ref = NodeRef::<leptos::html::Div>::new();
    let wired = StoredValue::new(false);
    let chosen_box = move || d.chosen_box();
    // The chosen connection's chart, on every new read and every choice.
    let has_chart = Memo::new(move |_| match shown.get() {
        Some(map::Sel::Link { from, .. }) => h.data.with(|d| {
            d.as_ref()
                .and_then(|r| r.as_ref().ok())
                .is_some_and(|x| !hist::only_source(x, &from).flows.is_empty())
        }),
        // A device: everything it receives, else its bridge's both ways.
        Some(map::Sel::Device { .. }) => {
            h.data.with(|d| {
                d.as_ref()
                    .and_then(|r| r.as_ref().ok())
                    .is_some_and(|x| !x.flows.is_empty())
            }) || h
                .bridge
                .with(|b| b.as_ref().is_some_and(|b| !b.points.is_empty()))
        }
        // A bridge's way, or its ASIO side: the bridge's figures.
        Some(map::Sel::Bridge { .. } | map::Sel::Asio { .. }) => h
            .bridge
            .with(|b| b.as_ref().is_some_and(|b| !b.points.is_empty())),
        Some(map::Sel::Video { .. }) => m
            .video_hist
            .with(|v| matches!(v, Some(Ok(v)) if !v.points.is_empty())),
        Some(map::Sel::Service { .. } | map::Sel::Leg { .. } | map::Sel::Machine { .. }) | None => {
            false
        }
    });
    Effect::new(move |_| {
        let sel = shown.get();
        let (data, bridge) = (h.data.get(), h.bridge.get());
        let video = m.video_hist.get();
        let Some(el) = chart_ref.get() else {
            return;
        };
        if !wired.get_value() {
            wired.set_value(true);
            pages::wire_zoom(el.unchecked_ref(), h.zoom);
        }
        if !has_chart.get() {
            return;
        }
        match (sel, data, bridge) {
            (Some(map::Sel::Link { from, .. }), Some(Ok(hd)), _) => {
                // With its resend bars (#219).
                pages::draw_chart(el.unchecked_ref(), &hist::link_chart_json(&hd, &from, 300));
            }
            (Some(map::Sel::Bridge { to_dante, .. }), _, Some(b)) => {
                pages::draw_chart(
                    el.unchecked_ref(),
                    &hist::bridge_dir_chart_json(&b, to_dante, 300),
                );
            }
            (Some(map::Sel::Device { .. }), Some(Ok(hd)), _) if !hd.flows.is_empty() => {
                pages::draw_chart(el.unchecked_ref(), &hist::chart_json(&hd, 300));
            }
            (Some(map::Sel::Device { .. } | map::Sel::Asio { .. }), _, Some(b)) => {
                pages::draw_chart(el.unchecked_ref(), &hist::bridge_chart_json(&b, 300));
            }
            (Some(map::Sel::Video { id }), _, _) => {
                if let Some(Ok(v)) = video {
                    let name = video_of(m, &id)
                        .map_or(id, |c| format!("{} → {}", map::video_from(&c), c.sink));
                    pages::draw_chart(el.unchecked_ref(), &hist::video_chart_json(&v, &name, 300));
                }
            }
            _ => {}
        }
    });
    let title = move || words::title(d);
    // Its state: a line's, or a box's own (#213: every choice has one); a
    // camera's light not on its cambox carries its action as a hover (#265).
    let state = move || {
        let s = shown.get()?;
        let ((class, text), hover) = match chosen_box() {
            Some(i) => all.with(|g| {
                let (st, word) = map::node_state(g, i);
                let hover = crate::lamps::state_hover(g, i);
                (box_chip(st, word), hover)
            }),
            None => (
                all.with(|g| map::edge_of(g, &s).map(rows::edge_chip))?,
                None,
            ),
        };
        Some(view! { <span class=class data-testid="map-state" title=hover>{text}</span> })
    };
    let what = move || words::what(d);
    let chosen_by = move || {
        let auto =
            shown.get().is_some() && !all.with(|g| m.chosen.get().is_some_and(|c| map::has(g, &c)));
        auto.then(|| view! { <span class="muted small" data-testid="map-auto" title="Click a line for another.">"worst now"</span> })
    };
    // The range picker speaks to a line's figures and any chart.
    let ranged = move || {
        has_chart.get()
            || matches!(
                shown.get(),
                Some(
                    map::Sel::Link { .. }
                        | map::Sel::Bridge { .. }
                        | map::Sel::Video { .. }
                        | map::Sel::Asio { .. }
                )
            )
    };
    view! {
        <section class="panel" data-testid="map-detail"
            style=move || if shown.get().is_some() { "" } else { "display:none" }>
            <header class="panel-head">
                <b data-testid="map-title">{title}</b>
                {state}
                {chosen_by}
                <span class="grow"></span>
                <span class="panel-head" style=move || if ranged() { "margin:0" } else { "display:none" }>
                    <RangeHead prefix="map"/>
                </span>
            </header>
            <p class="muted small" data-testid="map-what">{what}</p>
            <div class="figs" data-testid="map-tiles">{move || figures::figures(d)}</div>
            <div class="chart" node_ref=chart_ref data-testid="map-chart"
                title="How late packets arrive (a bridge: how long it holds a sample). Red bars: audio lost. Green and red bars below: packets a resend recovered and those still missing. Drag to zoom in; double-click to zoom out."
                style=move || if has_chart.get() { "" } else { "display:none" }></div>
            // The live channel meters of what was chosen (#221, mockup v2),
            // then the tables, closed until asked for.
            <crate::panelmeters::PanelMeters shown=shown/>
            <details class="map-details" data-testid="map-details">
                <summary data-testid="map-details-open">"Details"</summary>
                <div class="map-tables" data-testid="map-tables">{move || tables::tables(d)}</div>
            </details>
            <div class="actions" data-testid="map-actions">{move || actions::actions(d)}</div>
        </section>
    }
}
