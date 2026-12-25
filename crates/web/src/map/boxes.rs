//! The Map's boxes as SVG (#213, owner 8.12.2026: one look for every
//! kind): the same frame for a Dante device, an absent one, an ASIO side,
//! a video node and a rig service, its colour only its own trouble; a
//! leg's own box one line; a machine's frame and its rows (#260) from
//! [`machines`]. Every box carries what the page reads off it: its name
//! (`data-node`), its place, the name a drag of it moves (`data-drag`),
//! whether it stands at the top of its column (`data-top`) and what a
//! click on it chooses (`data-sel`). Pure: [`super::svg_with`] calls it.

use super::text::{NAME_H, NAME_PX, SMALL_H, SMALL_PX, width, wrap};
use super::views::{GONE, named_troubles, with_program};
use super::{
    Graph, Node, NodeKind, Placed, State, drag_owner, esc, in_trouble, machine_of, machines,
    node_sel, show,
};

/// The room left of a box's words, over its name and under its last line.
const PAD_X: f64 = 12.0;
const PAD_TOP: f64 = 10.0;
const PAD_END: f64 = 9.0;

/// A line of words under a box's name: its state (muted unless a trouble),
/// what it is called, what else its tag says, its hover.
struct Line {
    testid: &'static str,
    state: State,
    text: String,
    attrs: String,
    hover: String,
}

impl Line {
    fn new(testid: &'static str, state: State, text: impl Into<String>) -> Self {
        Self {
            testid,
            state,
            text: text.into(),
            attrs: String::new(),
            hover: String::new(),
        }
    }
}

/// What a box standing alone says under its name (#345): what is wrong
/// with it, each thing whole on a line of its own, and, for a box that is
/// no Dante device of the network, what it is. A fine Dante device says
/// only its name: the rest is its hover's and its panel's.
fn lines(g: &Graph, i: usize) -> Vec<Line> {
    let n = &g.nodes[i];
    let muted = |t: &str| Line::new("map-node-what", State::Unknown, t);
    let mut out: Vec<Line> = Vec::new();
    match n.kind {
        NodeKind::Leg => {
            // Its trouble, in its leg's words (owner 16.12.2026: a sound
            // card not on its PC).
            if n.health.is_some_and(|h| h >= State::Warn) && !n.lines[0].is_empty() {
                let st = n.health.unwrap_or(State::Bad);
                out.push(Line::new("map-node-leg-down", st, n.lines[0].as_str()));
            }
            return out;
        }
        NodeKind::Missing => {
            out.extend(n.lines.iter().filter(|l| !l.is_empty()).map(|l| muted(l)));
        }
        NodeKind::Asio | NodeKind::Video if !n.lines[0].is_empty() => out.push(muted(&n.lines[0])),
        // A service alone (its status names no machine): where it answers.
        NodeKind::Service if n.app.is_some() => out.push(muted(&n.name)),
        _ => {}
    }
    if n.unreachable {
        out.push(Line::new("map-node-why", State::Bad, "not answering"));
    } else if n.gone {
        out.push(Line::new("map-node-why", State::Unknown, GONE));
    } else if n.off {
        out.push(Line::new("map-node-why", State::Unknown, "off"));
    } else if n.kind == NodeKind::Service && n.health == Some(State::Unknown) {
        // Its status names no health it knows (as its row says).
        out.push(Line::new("map-node-why", State::Unknown, "unknown"));
    }
    // What the event set finds wrong with it first (#294): the event needs
    // it. Its why is often the service's own first problem: said once.
    out.extend(
        n.ready
            .iter()
            .map(|r| Line::new("map-node-ready", State::Bad, r.says.as_str())),
    );
    let told = |words: &str| n.ready.iter().any(|r| r.says.contains(words));
    for (testid, state, words) in named_troubles(n, true) {
        let mut line = Line::new(testid, state, words);
        if let (Some(t), "map-node-lamp") = (n.lamp, testid) {
            line.attrs = format!(r#" data-lamp="{}""#, t.key());
        }
        out.push(line);
    }
    // The service's own problem: a service's box, or a video node's that is
    // the same program (#259).
    let own = match n.kind {
        NodeKind::Service => n
            .health
            .filter(|h| *h >= State::Warn && !n.unreachable)
            .map(|h| (h, n.lines[1].clone())),
        _ => with_program(n, true).1,
    };
    if let Some((state, words)) = own.filter(|o| !told(&o.1)) {
        out.push(Line::new("map-node-why", state, words));
        out.extend(
            n.problems
                .iter()
                .map(|p| Line::new("map-node-why", state, p.as_str())),
        );
    }
    // A video node's second words (its Dante input's loss, #279).
    if n.kind == NodeKind::Video && !n.lines[1].is_empty() && !n.off {
        out.push(muted(&n.lines[1]));
    }
    // Its sources the drawing leaves out while off (#255), named in its
    // hover, instead of their lines across the Map.
    if !n.hidden_sources.is_empty() {
        let count = n.hidden_sources.len();
        out.push(Line {
            attrs: format!(r#" data-count="{count}""#),
            hover: show::hidden_hover(&n.hidden_sources),
            ..Line::new("map-node-hidden", State::Unknown, show::hidden_words(count))
        });
    }
    out
}

/// What a box standing alone says is wrong with it (`map/problems.rs`).
pub(super) fn troubles(g: &Graph, i: usize) -> Vec<(State, String)> {
    lines(g, i)
        .into_iter()
        .filter(|l| l.state >= State::Warn)
        .map(|l| (l.state, l.text))
        .collect()
}

/// A box's name as it reads: a service by its app, one that has never
/// answered by its address.
pub(super) fn name_of(n: &Node) -> &str {
    match (&n.app, n.kind) {
        (Some(app), NodeKind::Service) => app,
        _ => &n.name,
    }
}

/// The word at a box's right: the device the Dante clock comes from.
fn mark(n: &Node) -> &str {
    match &n.badge {
        Some((word, true)) if word == "PTP GM" => "clock",
        _ => "",
    }
}

/// A box's name in lines, in a box `w` wide.
fn names(n: &Node, w: f64) -> Vec<String> {
    let right = match mark(n) {
        "" => 0.0,
        word => width(word, SMALL_PX) + 8.0,
    };
    let title = n.title.as_deref().unwrap_or(name_of(n));
    wrap(title, w - 2.0 * PAD_X - right, NAME_PX)
}

/// How high box `i` stands in a column `w` wide: its words, whole (#345).
pub(super) fn height(g: &Graph, i: usize, w: f64) -> f64 {
    let small: usize = lines(g, i)
        .iter()
        .map(|l| wrap(&l.text, w - 2.0 * PAD_X, SMALL_PX).len())
        .sum();
    PAD_TOP
        + names(&g.nodes[i], w).len() as f64 * NAME_H
        + small as f64 * SMALL_H
        + machines::reached_height(&g.nodes[i], w)
        + PAD_END
}

/// How a drawing marks its boxes.
pub(super) struct Marks<'a> {
    /// Each box's own state (#213): its frame's colour, only for trouble.
    pub states: Vec<State>,
    /// The chosen box, of any kind.
    pub chosen: Option<usize>,
    /// The boxes that stay bright with what is chosen: the ends of the
    /// chosen line or of the chosen box's lines, and a frame with its row.
    pub ends: Vec<usize>,
    /// "Problems only" is on: a box with no trouble steps back.
    pub problems: bool,
    /// A device looked for by name, lower case; empty for none.
    pub find: &'a str,
}

impl Marks<'_> {
    /// A box with no trouble of its own and no line in trouble is calm:
    /// the one rule "only on a problem" uses too (#255).
    fn calm(&self, g: &Graph, i: usize) -> bool {
        self.problems && !in_trouble(g, i)
    }

    /// Drawn by "N hidden", or a PC's frame with such a row.
    fn was_hidden(g: &Graph, i: usize) -> &'static str {
        let holds = |k: usize| machine_of(g, k) == Some(i) && g.nodes[k].shown_hidden;
        if g.nodes[i].shown_hidden {
            " was-hidden"
        } else if (0..g.nodes.len()).any(holds) {
            " with-hidden"
        } else {
            ""
        }
    }

    /// The name looked for is in the device's name or in the box's title.
    fn hit(&self, n: &Node) -> bool {
        let said = |words: &str| words.to_lowercase().contains(self.find);
        !self.find.is_empty() && (said(&n.name) || n.title.as_deref().is_some_and(said))
    }
}

/// Box `i` of `g` as SVG, at its rect in `p`; `place` is its place's name
/// as the page reads it off the box (empty in "no place set").
pub(super) fn svg(g: &Graph, p: &Placed, i: usize, place: &str, m: &Marks) -> String {
    let n = &g.nodes[i];
    let r = p.nodes[i];
    // What a drag of this box moves (#213): the name its place is kept
    // by, the box it hangs from at the top.
    let drag = esc(drag_owner(g, i));
    // A box at the top of its column (#213): `drag.rs` orders a place's
    // column by these.
    let top = if n.of.is_none() { " data-top" } else { "" };
    // What a click on it chooses (#213: every kind of box is chosen).
    let pick = node_sel(g, i).map_or_else(String::new, |s| {
        format!(r#" data-sel="{}""#, esc(&s.hash()))
    });
    // A machine's frame and its rows (#260), with the same marks as
    // every box: its own trouble, chosen or an end of what is chosen,
    // calm, found.
    if n.kind == NodeKind::Machine
        || machine_of(g, i).is_some()
        || machines::rows::framed(g, i).is_some()
    {
        let marks = format!(
            "{}{}{}{}{}",
            Marks::was_hidden(g, i),
            match m.states[i] {
                State::Warn | State::Bad => format!(" {}", m.states[i].class()),
                State::Ok | State::Unknown => String::new(),
            },
            if m.chosen == Some(i) {
                " sel"
            } else if m.ends.contains(&i) {
                " rel"
            } else {
                ""
            },
            if m.calm(g, i) { " calm" } else { "" },
            if m.hit(n) { " hit" } else { "" },
        );
        // What every box's tag says, as the page reads it off the box.
        let data = format!(
            r#" data-place="{}" data-drag="{drag}"{top}{pick}"#,
            esc(place)
        );
        return machines::svg(g, i, r, &marks, &data);
    }
    let kind = match n.kind {
        NodeKind::Device => "",
        NodeKind::Missing => " missing",
        NodeKind::Asio => " asio",
        // Switched off (contract v2, #260) and standing alone (its status
        // names no machine): dimmed as its row would be.
        NodeKind::Service if n.off => " service off",
        // Its PC off (#345): dimmed as an absent device.
        NodeKind::Service if n.gone => " service missing",
        NodeKind::Service => " service",
        // An OBS box's node alike (#259).
        NodeKind::Video if n.off => " video off",
        NodeKind::Video if n.gone => " video missing",
        NodeKind::Video => " video",
        NodeKind::Leg => " leg",
        NodeKind::Machine => " machine",
    };
    // Its frame's colour is its own trouble (#213): a rig service's
    // health, a device's clock, capture or name; ok is no colour.
    let health = match m.states[i] {
        State::Warn | State::Bad => format!(" {}", m.states[i].class()),
        State::Ok | State::Unknown => String::new(),
    };
    // A rig service's box (#197) carries its id; a leg's own box (#198)
    // the leg a click on it chooses.
    let mut attrs = n
        .service()
        .map_or_else(String::new, |id| format!(r#" data-service="{}""#, esc(id)));
    if n.kind == NodeKind::Leg
        && let Some(e) = g.edges.iter().find(|e| e.to == i && e.leg.is_some())
    {
        attrs.push_str(&format!(r#" data-edge="{}""#, esc(&e.sel.hash())));
    }
    let x = r.x + PAD_X;
    let mut y = r.y + PAD_TOP;
    let mut words = String::new();
    let right = mark(n);
    if !right.is_empty() {
        words.push_str(&format!(
            r#"<text class="badge" x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#,
            r.x + r.w - PAD_X,
            y + 14.0,
            esc(right)
        ));
    }
    for part in names(n, r.w) {
        words.push_str(&format!(
            r#"<text class="name" x="{x:.1}" y="{:.1}">{}</text>"#,
            y + 15.0,
            esc(&part)
        ));
        y += NAME_H;
    }
    words.push_str(&machines::reached_svg(n, r.w, x, y));
    y += machines::reached_height(n, r.w);
    for l in lines(g, i) {
        let class = match l.state {
            State::Warn | State::Bad => format!("sub {}", l.state.class()),
            State::Ok | State::Unknown => "sub".to_owned(),
        };
        // One text per thing said, a line of it under the other.
        let parts = wrap(&l.text, r.w - 2.0 * PAD_X, SMALL_PX);
        let spans = machines::spans(x, &parts);
        let hover = if l.hover.is_empty() {
            String::new()
        } else {
            format!("<title>{}</title>", esc(&l.hover))
        };
        words.push_str(&format!(
            r#"<text class="{class}" data-testid="{}" data-state="{}"{} x="{x:.1}" y="{:.1}">{hover}{spans}</text>"#,
            l.testid,
            l.state.class(),
            l.attrs,
            y + 13.0,
        ));
        y += parts.len() as f64 * SMALL_H;
    }
    format!(
        r#"<g class="node{kind}{health}{}{}{}{}" data-testid="map-node" data-node="{}"{attrs} data-place="{}" data-drag="{drag}"{top}{pick}><title>{}</title><rect x="{:.1}" y="{:.1}" width="{:.0}" height="{:.0}" rx="10"/>{words}</g>"#,
        Marks::was_hidden(g, i),
        if m.chosen == Some(i) {
            " sel"
        } else if m.ends.contains(&i) {
            " rel"
        } else {
            ""
        },
        if m.calm(g, i) { " calm" } else { "" },
        if m.hit(n) { " hit" } else { "" },
        esc(&n.name),
        esc(place),
        esc(&hover(n)),
        r.x,
        r.y,
        r.w,
        r.h,
    )
}

/// A box's hover: its name, what it is (its maker, its channels), and what
/// each of its troubles means.
fn hover(n: &Node) -> String {
    let mut first = match n.same_name {
        Some(count) => format!("{} (same name: {count} devices)", n.name),
        None => n.name.clone(),
    };
    for l in n.lines.iter().filter(|l| !l.is_empty()) {
        first.push_str(&format!(" · {l}"));
    }
    let first = crate::mdnshub::with_hover(crate::leg::with_hover(first, n.leg_open), n.past_hub);
    crate::readiness::with_hover(
        n,
        crate::lamps::with_hover(n, crate::resend::with_hover(n, first)),
    )
}
