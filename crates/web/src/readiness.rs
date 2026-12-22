//! The venue's event set on the Map (#294, owner 18.12.2026: the stage
//! display, the shading notebook and resolume-pp were off during a rig
//! test and nothing said so): `tile-event` shows while anything the event
//! needs is off or not doing its job (`mapstrip::shows`), red, its
//! headline the counts, its sub each one by name with why, its link the
//! first one's box on the Map (a wired link's: the Switch ports page); and each one's own box (its service, its
//! Dante device, absent too, its video node) or video line is red with
//! its words where it stands ([`with_readiness`]). Pure: the words come
//! from `/api/readiness`, which the server judges.

use dcontroller_api::{ReadKind, Readiness, ReadyItem, ReadyRead, ReadyState};

use crate::map::{self, Graph, Sel, State};
use crate::pages::Tile;

/// The tile's words for a state that is not ok.
fn word(state: ReadyState) -> &'static str {
    match state {
        ReadyState::Off => "off",
        ReadyState::Idle => "not working",
        ReadyState::Ok => "ok",
    }
}

/// What a read names on the Map (an entry's, an alarm's): its service's box, a Dante device's or a
/// video node's box (one choice for both, as a click on either box makes:
/// a video node named like a Dante device is that device's box; a
/// cameraman's screen is its camera's; a link's is the Dante device's it
/// is declared by), or its video line.
pub fn sel(read: &ReadyRead) -> Sel {
    let target = read.target.clone();
    match read.kind {
        ReadKind::Service => Sel::Service { id: target },
        ReadKind::Device | ReadKind::Video | ReadKind::Screen | ReadKind::Link => {
            Sel::Device { name: target }
        }
        ReadKind::VideoLine => Sel::Video { id: target },
    }
}

/// The link of a read (an entry's, an alarm's): its box or line on the Map; a
/// wired link's port is on the Switch ports page.
pub fn hash(read: &ReadyRead) -> String {
    match read.kind {
        ReadKind::Link => "#switches".to_owned(),
        _ => sel(read).hash(),
    }
}

/// Where a click on the tile goes: the first entry not ok.
fn href(item: Option<&ReadyItem>) -> String {
    item.map_or_else(|| "#map".to_owned(), |i| hash(&i.read))
}

/// The strip's event tile: `None` while the box names no event set; `ok`
/// (hidden by `mapstrip::shows`) while every entry is; else `bad` with
/// the counts (`2 off · 1 not working`) and each entry not ok by name and
/// why, in the config's order.
pub fn tile(r: &Readiness) -> Option<Tile> {
    if r.items.is_empty() {
        return None;
    }
    let not_ok: Vec<&ReadyItem> = r.not_ok().collect();
    let count = |s: ReadyState| not_ok.iter().filter(|i| i.state == s).count();
    let value = match (count(ReadyState::Off), count(ReadyState::Idle)) {
        (0, 0) => format!("{} ready", r.items.len()),
        (off, 0) => format!("{off} off"),
        (0, idle) => format!("{idle} not working"),
        (off, idle) => format!("{off} off · {idle} not working"),
    };
    let sub = if not_ok.is_empty() {
        "every machine and screen on".to_owned()
    } else {
        not_ok
            .iter()
            .map(|i| format!("{} {}: {}", i.name, word(i.state), why(i)))
            .collect::<Vec<_>>()
            .join(" · ")
    };
    Some(Tile {
        id: "tile-event",
        title: "Event".to_owned(),
        value,
        sub,
        class: if not_ok.is_empty() { "ok" } else { "bad" },
        href: href(not_ok.first().copied()),
    })
}

/// Why an entry is not ok: the judge's words, else its state's word.
fn why(i: &ReadyItem) -> &str {
    if i.why.is_empty() {
        word(i.state)
    } else {
        &i.why
    }
}

/// An entry's words on its box, its row and its line's hover: `<name>:
/// <why>`.
pub fn box_words(i: &ReadyItem) -> String {
    format!("{}: {}", i.name, why(i))
}

/// Each entry not ok on what its read names on the Map (#294), the box
/// its tile's link chooses (`map::chosen_box`, by its read's kind and
/// target, never its name): a service's box by its id; a Dante device's
/// box, absent too, else a video node's of that name, for a `device` or a
/// `video` read alike. On the box as `Node.ready`, which
/// `views::node_state` makes bad (off or not doing its job alike: the
/// event needs it), so a PC's row says it too (run before the machines).
/// A video line on its line (`Sel::Video`), at least bad, the item's why
/// its words while that makes its state (as `services::merge` does for a
/// sender), its name and why in its hover. An entry the Map draws no box
/// or line for (a wired link named by an address or a port) changes
/// nothing (the strip still says it); an entry ok
/// changes nothing. A box keeps each entry's state word (`off`, `not
/// working`): a PC row says it while nothing of its own is wrong.
pub fn with_readiness(g: &mut Graph, r: &Readiness) {
    for item in r.not_ok() {
        if item.read.kind == ReadKind::VideoLine {
            on_line(g, item);
            continue;
        }
        if let Some(b) = map::chosen_box(g, Some(&sel(&item.read))) {
            g.nodes[b].ready.push((word(item.state), box_words(item)));
        }
    }
}

/// A video line's entry on its line, when the Map draws it.
fn on_line(g: &mut Graph, item: &ReadyItem) {
    let Some(e) = g
        .edges
        .iter_mut()
        .find(|e| matches!(&e.sel, Sel::Video { id } if *id == item.read.target))
    else {
        return;
    };
    if e.state < State::Bad {
        e.state = State::Bad;
        e.words = Some(why(item).to_owned());
        e.trouble = Some(why(item).to_owned());
    }
    e.title.push_str(&format!(" · {}", box_words(item)));
}

/// A box's hover (`title`): its own, then each entry not ok it is on a
/// line of its own (#294: the whole words; the box cuts them).
pub fn with_hover(n: &map::Node, hover: String) -> String {
    n.ready
        .iter()
        .fold(hover, |all, (_, words)| format!("{all}\n{words}"))
}

/// Failed reads of `/api/readiness` in a row after which the tile says
/// the set is not read: two of the page's 10 s reads, so a server
/// restart's one failed read is no colour (web.md: what passes by itself
/// is no alarm until it lasts).
pub const MISSES: u32 = 2;

/// The page's answers of `/api/readiness`: the newest good one, and the
/// failed reads in a row since it with the newest error.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Now {
    pub last: Option<Readiness>,
    pub misses: u32,
    pub error: Option<String>,
}

impl Now {
    /// After one more read.
    pub fn after(&self, read: Result<Readiness, String>) -> Self {
        match read {
            Ok(r) => Self {
                last: Some(r),
                misses: 0,
                error: None,
            },
            Err(e) => Self {
                last: self.last.clone(),
                misses: self.misses.saturating_add(1),
                error: Some(e),
            },
        }
    }

    /// The answer the page shows: the newest good one until [`MISSES`]
    /// reads in a row failed, then none (the tile says "not read", and no
    /// box keeps an entry no read says any more).
    pub fn shown(&self) -> Option<&Readiness> {
        self.last.as_ref().filter(|_| self.misses < MISSES)
    }

    /// The strip's tile: the newest good answer's ([`tile`]); amber "not
    /// read" ([`unread`]) once [`MISSES`] reads in a row failed, unless the
    /// newest good answer named no event set (a box without one never
    /// shows the tile).
    pub fn tile(&self) -> Option<Tile> {
        let named = self.last.as_ref().is_none_or(|r| !r.items.is_empty());
        match &self.error {
            Some(e) if self.misses >= MISSES && named => Some(unread(e)),
            _ => self.last.as_ref().and_then(tile),
        }
    }
}

/// The event tile while `/api/readiness` does not read: amber, the error
/// in its sub, so a read that fails never looks like a ready event.
pub fn unread(error: &str) -> Tile {
    Tile {
        id: "tile-event",
        title: "Event".to_owned(),
        value: "not read".to_owned(),
        sub: error.to_owned(),
        class: "warn",
        href: "#map".to_owned(),
    }
}

#[cfg(test)]
mod tests;
