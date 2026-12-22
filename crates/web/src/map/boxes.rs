//! The Map's boxes as SVG (#213, owner 8.12.2026: one look for every
//! kind): the same frame for a Dante device, an absent one, an ASIO side,
//! a video node and a rig service, its colour only its own trouble; a
//! leg's own box one line; a machine's frame and its rows (#260) from
//! [`machines`]. Every box carries what the page reads off it: its name
//! (`data-node`), its place, the name a drag of it moves (`data-drag`),
//! whether it stands at the top of its column (`data-top`) and what a
//! click on it chooses (`data-sel`). Pure: [`super::svg_with`] calls it.

use super::{
    Graph, Node, NodeKind, Placed, State, drag_owner, esc, in_trouble, machine_of, machines,
    node_sel, short, show,
};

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

    fn hit(&self, n: &Node) -> bool {
        !self.find.is_empty() && n.name.to_lowercase().contains(self.find)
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
            "{}{}{}{}",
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
    if n.kind == NodeKind::Leg {
        // A leg's own box (#198): its name; a click chooses its leg.
        let leg = g
            .edges
            .iter()
            .find(|e| e.to == i && e.leg.is_some())
            .map_or(String::new(), |e| {
                format!(r#" data-edge="{}""#, esc(&e.sel.hash()))
            });
        // In trouble (owner 16.12.2026: a sound card not on its PC) its
        // frame takes the trouble's colour and its second line says why.
        let (state, down) = match m.states[i] {
            State::Warn | State::Bad if !n.lines[0].is_empty() => (
                format!(" {}", m.states[i].class()),
                format!(
                    r#"<text class="sub {}" data-testid="map-node-leg-down" x="{:.1}" y="{:.1}">{}</text>"#,
                    m.states[i].class(),
                    r.x + 12.0,
                    r.y + 38.0,
                    esc(&short(&n.lines[0], 28)),
                ),
            ),
            _ => (String::new(), String::new()),
        };
        let hover = if n.lines[0].is_empty() {
            n.name.clone()
        } else {
            format!("{}: {}", n.name, n.lines[0])
        };
        return format!(
            r#"<g class="node leg{state}{}{}" data-testid="map-node" data-node="{}"{leg} data-place="{}" data-drag="{drag}"{top}{pick}><title>{}</title><rect x="{:.1}" y="{:.1}" width="{:.0}" height="{:.0}" rx="10"/><text class="name" x="{:.1}" y="{:.1}">{}</text>{down}</g>"#,
            if m.ends.contains(&i) { " rel" } else { "" },
            if m.hit(n) { " hit" } else { "" },
            esc(&n.name),
            esc(place),
            esc(&hover),
            r.x,
            r.y,
            r.w,
            r.h,
            r.x + 12.0,
            r.y + 19.0,
            esc(&short(&n.name, 26)),
        );
    }
    let kind = match n.kind {
        NodeKind::Device => "",
        NodeKind::Missing => " missing",
        NodeKind::Asio => " asio",
        // Switched off (contract v2, #260) and standing alone (its status
        // names no machine): dimmed as its row would be.
        NodeKind::Service if n.off => " service off",
        NodeKind::Service => " service",
        // An OBS box's node alike (#259).
        NodeKind::Video if n.off => " video off",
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
    // A rig service's box (#197) carries its id; its name line is the
    // app it says it is.
    let service_attr = n
        .service()
        .map_or_else(String::new, |id| format!(r#" data-service="{}""#, esc(id)));
    let (name_line, sub_line) = if n.kind == NodeKind::Service {
        (&n.lines[0], &n.name)
    } else {
        (&n.name, &n.lines[0])
    };
    let badge = n.badge.as_ref().map_or(String::new(), |(text, good)| {
        format!(
            r#"<text class="badge{}" x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#,
            if *good { "" } else { " bad" },
            r.x + r.w - 10.0,
            r.y + 20.0,
            esc(text)
        )
    });
    let dsync = n.dsync.as_ref().map_or(String::new(), |(text, st)| {
        format!(
            r#"<text class="badge{}" data-testid="map-node-dsync" x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#,
            match st {
                State::Bad => " bad",
                State::Warn => " warn",
                _ => "",
            },
            r.x + r.w - 10.0,
            r.y + 52.0,
            esc(text)
        )
    });
    // A camera's capture state: where the clock's badge is, or under
    // it on a box that has both.
    let capture = n.capture.as_ref().map_or(String::new(), |(text, st)| {
        format!(
            r#"<text class="badge{}" data-testid="map-node-capture" data-state="{}" x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#,
            match st {
                State::Warn | State::Bad => format!(" {}", st.class()),
                State::Ok | State::Unknown => String::new(),
            },
            st.class(),
            r.x + r.w - 10.0,
            r.y + if n.badge.is_some() { 36.0 } else { 20.0 },
            esc(text)
        )
    });
    // A video node's outputs' quality (#245): under the badges above
    // it, coloured by its state.
    let out = n.out.as_ref().map_or(String::new(), |(text, st)| {
        let above = [n.badge.is_some(), n.capture.is_some()]
            .into_iter()
            .filter(|b| *b)
            .count();
        format!(
            r#"<text class="badge{}" data-testid="map-node-out" data-state="{}" x="{:.1}" y="{:.1}" text-anchor="end">{}</text>"#,
            match st {
                State::Warn | State::Bad => format!(" {}", st.class()),
                State::Ok | State::Unknown => String::new(),
            },
            st.class(),
            r.x + r.w - 10.0,
            r.y + 20.0 + 16.0 * above as f64,
            esc(text)
        )
    });
    // What the event set finds wrong with it (#294) takes its third line:
    // the event needs it. Cut to the box; its hover says it whole, and
    // what the line says otherwise that nothing else on the box says.
    let (third, displaced) = if n.ready.is_empty() {
        (third_line(n, r), None)
    } else {
        let words: Vec<&str> = n.ready.iter().map(|e| e.1.as_str()).collect();
        (
            format!(
                r#"<text class="sub bad" data-testid="map-node-ready" x="{:.1}" y="{:.1}">{}</text>"#,
                r.x + 12.0,
                r.y + 52.0,
                esc(&short(&words.join(" · "), 32))
            ),
            displaced(n),
        )
    };
    let room = if n.badge.is_some() || n.capture.is_some() || n.out.is_some() {
        17
    } else {
        24
    };
    format!(
        r#"<g class="node{kind}{health}{}{}{}" data-testid="map-node" data-node="{}"{service_attr} data-place="{}" data-drag="{drag}"{top}{pick}><title>{}</title><rect x="{:.1}" y="{:.1}" width="{:.0}" height="{:.0}" rx="10"/><text class="name" x="{:.1}" y="{:.1}">{}</text><text class="sub" x="{:.1}" y="{:.1}">{}</text>{}{badge}{dsync}{capture}{out}</g>"#,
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
        esc(&with_displaced(
            crate::readiness::with_hover(
                n,
                crate::lamps::with_hover(
                    n,
                    crate::resend::with_hover(
                        n,
                        crate::mdnshub::with_hover(
                            crate::leg::with_hover(
                                match n.same_name {
                                    Some(count) =>
                                        format!("{} (same name: {count} devices)", n.name),
                                    None => n.name.clone(),
                                },
                                n.leg_open
                            ),
                            n.past_hub
                        )
                    )
                )
            ),
            displaced
        )),
        r.x,
        r.y,
        r.w,
        r.h,
        r.x + 12.0,
        r.y + 22.0,
        esc(&short(name_line, room)),
        r.x + 12.0,
        r.y + 39.0,
        esc(&short(sub_line, 32)),
        third,
    )
}

/// A box's third line (`r` its rect) while the event set has nothing on
/// it: two devices with its name (#169), said where its second line is.
/// Else its sources the drawing leaves out while off (#255), named in its
/// hover, instead of their lines across the Map. Else a camera's tally
/// light not on its cambox's USB (#265), its action in the box's hover
/// (the pointer never lands on a box's text). Else its second words.
fn third_line(n: &Node, r: super::Rect) -> String {
    match (n.same_name, n.lamp) {
        (Some(count), _) => format!(
            r#"<text class="sub bad" data-testid="map-node-same-name" x="{:.1}" y="{:.1}">{}</text>"#,
            r.x + 12.0,
            r.y + 52.0,
            esc(&format!("same name: {count} devices"))
        ),
        // Its PC's Dante-leg filter reads open (#272), the meaning in the
        // box's hover.
        (None, _) if n.leg_open => format!(
            r#"<text class="sub bad" data-testid="map-node-leg" x="{:.1}" y="{:.1}">{}</text>"#,
            r.x + 12.0,
            r.y + 52.0,
            esc(crate::leg::OPEN)
        ),
        // Past its PC's mDNS hub (#307), whole in the box's hover.
        (None, _) if n.past_hub => format!(
            r#"<text class="sub warn" data-testid="map-node-mdns" x="{:.1}" y="{:.1}">{}</text>"#,
            r.x + 12.0,
            r.y + 52.0,
            esc(&short(crate::mdnshub::PAST_HUB, 32))
        ),
        // Its lost packets are not asked again (#164), the sources in the
        // box's hover.
        (None, _) if n.resend_missing.is_some() => format!(
            r#"<text class="sub warn" data-testid="map-node-resend" x="{:.1}" y="{:.1}">{}</text>"#,
            r.x + 12.0,
            r.y + 52.0,
            esc(n.resend_missing.as_ref().map_or("", |m| m.words.as_str()))
        ),
        (None, _) if !n.hidden_sources.is_empty() => format!(
            r#"<text class="sub" data-testid="map-node-hidden" data-count="{}" x="{:.1}" y="{:.1}"><title>{}</title>{}</text>"#,
            n.hidden_sources.len(),
            r.x + 12.0,
            r.y + 52.0,
            esc(&show::hidden_hover(&n.hidden_sources)),
            esc(&show::hidden_words(n.hidden_sources.len()))
        ),
        (None, Some(t)) => format!(
            r#"<text class="sub warn" data-testid="map-node-lamp" data-lamp="{}" x="{:.1}" y="{:.1}">{}</text>"#,
            t.key(),
            r.x + 12.0,
            r.y + 52.0,
            esc(t.words())
        ),
        (None, None) => format!(
            r#"<text class="sub" x="{:.1}" y="{:.1}">{}</text>"#,
            r.x + 12.0,
            r.y + 52.0,
            esc(&short(second_words(n), 32))
        ),
    }
}

/// A box's second words: its own, or on an OBS box's node (#259) its
/// service's problem or that it is off, as a service's box says them.
fn second_words(n: &Node) -> &str {
    match &n.program {
        Some(p) if p.health >= State::Warn => &p.words,
        Some(_) if n.off => "off",
        _ => &n.lines[1],
    }
}

/// What a box's third line would say that nothing else on it says, while
/// the event set's entry takes that line (#294): its sources left out
/// with their words, else its second words (a service's problem while its
/// health is in trouble, never its "ok" or "off"; a video node's lost
/// audio) unless an entry says them already (the judge's why is often a
/// service's own first problem). Its same name, firewall and tally light
/// stay in its state's words and its hover.
fn displaced(n: &Node) -> Option<String> {
    let second = second_words(n);
    let said = n.ready.iter().any(|e| e.1.contains(second));
    let trouble = match n.kind {
        NodeKind::Service => n
            .health
            .is_some_and(|h| h >= State::Warn && second != h.class()),
        _ => !n.off,
    };
    if n.same_name.is_some() || n.leg_open || n.past_hub || n.resend_missing.is_some() {
        None
    } else if !n.hidden_sources.is_empty() {
        Some(format!(
            "{}: {}",
            show::hidden_words(n.hidden_sources.len()),
            show::hidden_hover(&n.hidden_sources)
        ))
    } else if n.lamp.is_some() || second.is_empty() || said || !trouble {
        None
    } else {
        Some(second.to_owned())
    }
}

/// `hover` with the displaced line after it ([`displaced`]).
fn with_displaced(hover: String, displaced: Option<String>) -> String {
    match displaced {
        Some(d) => format!("{hover}\n{d}"),
        None => hover,
    }
}
