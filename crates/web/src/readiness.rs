//! The venue's event set on the Map (#294, owner 18.12.2026: the stage
//! display, the shading notebook and resolume-pp were off during a rig
//! test and nothing said so). While the venue is to be ready
//! (`Readiness.due`: a production runs, or an event from two hours before it)
//! the strip names in red everything that is off or not doing its job, each
//! by itself ([`due`], #454), its link its box or line on the Map (a wired
//! link's: the Switch ports page), and that box (its service, its Dante
//! device, absent too, its video node) or video line is red with its words
//! ([`with_readiness`]). At any other time a machine that is off is no
//! fault: a grey tile counts them, no box is coloured. Pure: the words come
//! from `/api/readiness`, which the server judges.

use std::borrow::Cow;

use mcontrol_api::{ReadKind, Readiness, ReadyItem, ReadyRead, ReadyState};

use crate::map::{self, Graph, Sel, State};
use crate::mapstrip::Said;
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

/// The strip's event tile while the event is not due ([`Readiness::due`]):
/// grey, how many are not ready, `None` for none (or the box names no set).
/// Its hover says why, and what hangs on them ([`ReadyItem::part_of`], #454),
/// which the tile itself never counts. A due event's troubles are said each
/// by itself ([`due`]).
pub fn tile(r: &Readiness) -> Option<Tile> {
    let troubles: Vec<&ReadyItem> = r.troubles().collect();
    if r.due || troubles.is_empty() {
        return None;
    }
    Some(Tile {
        id: "tile-event",
        title: "Event",
        words: format!("{} not ready", troubles.len()),
        class: "idle",
        href: href(troubles.first().copied()),
        hover: r
            .not_ok()
            .map(|i| format!("{} {}: {}", i.name, word(i.state), i.why))
            .collect::<Vec<_>>()
            .join("\n"),
    })
}

/// The id of an event's entry in the strip.
pub const EVENT: &str = "event-trouble";

/// The due event's troubles as the strip says them, each by itself (#454):
/// its name, what is wrong in plain words, and in the hover what hangs on it.
pub fn due(r: &Readiness, g: &Graph) -> Vec<Said> {
    if !r.due {
        return Vec::new();
    }
    let line = |i: &ReadyItem| format!("{} {}: {}", i.name, word(i.state), i.why);
    r.troubles()
        .map(|i| {
            let parts = r.not_ok().filter(|x| x.part_of.as_deref() == Some(&i.name));
            let hover: Vec<String> = std::iter::once(i).chain(parts).map(line).collect();
            Said {
                id: EVENT,
                bad: true,
                name: i.name.clone(),
                words: plain(&why(i)).to_owned(),
                hash: drawn_at(g, &i.read),
                hover: hover.join("\n"),
            }
        })
        .collect()
}

/// A service's reason without what says nothing to an operator: that its
/// health is bad (it is red), and the measure in brackets behind it: one
/// with a number (`luma p99 0`, `os error 113`). Other brackets are words.
pub fn plain(why: &str) -> &str {
    let w = why.strip_prefix("health bad: ").unwrap_or(why);
    let measure = |m: &str| {
        m.split(' ')
            .any(|t| t.starts_with(|c: char| c.is_ascii_digit()))
    };
    match w.strip_suffix(')').and_then(|x| x.rsplit_once(" (")) {
        Some((said, m)) if !said.is_empty() && measure(m) => said,
        _ => w,
    }
}

/// Why an entry is not ok: the judge's words, else the word its field holds
/// (`relay unreachable`), else its state's (a status's path and value are for
/// its hover: they say nothing to an operator, #345). A `health`'s word says
/// no more than the state does.
fn why(i: &ReadyItem) -> Cow<'_, str> {
    // The judge's own words of a field: `<pointer> is <value>, wanted <want>`.
    let field = i.why.starts_with('/')
        && (i.why.contains(", wanted ") || i.why.ends_with(" is not in its status"));
    if !i.why.is_empty() && !field {
        return Cow::Borrowed(&i.why);
    }
    let health = |p: &String| p.ends_with("/health");
    match &i.value {
        Some(v) if !v.trim().is_empty() && !i.read.pointer.as_ref().is_some_and(health) => {
            Cow::Owned(v.replace('-', " "))
        }
        _ => Cow::Borrowed(word(i.state)),
    }
}

/// An entry not ok on the box it is about (`Node.ready`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    /// Its state's word: `off`, `not working`.
    pub word: &'static str,
    /// What the box and its row say: `<name>: <why>`, in words.
    pub says: String,
    /// The judge's why whole, for the hover: a status's path and value too.
    pub whole: String,
}

impl Need {
    pub fn of(i: &ReadyItem) -> Self {
        let whole = if i.why.is_empty() {
            word(i.state)
        } else {
            &i.why
        };
        Self {
            word: word(i.state),
            says: format!("{}: {}", i.name, why(i)),
            whole: format!("{}: {whole}", i.name),
        }
    }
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
/// Nothing while the event is not due (#345), nor for an entry that hangs
/// on another one's trouble (#454).
pub fn with_readiness(g: &mut Graph, r: &Readiness) {
    if !r.due {
        return;
    }
    for item in r.troubles() {
        match place(g, &item.read) {
            Some(Place::Line(i)) => needs(&mut g.edges[i], item),
            Some(Place::Box(i)) => g.nodes[i].ready.push(Need::of(item)),
            None => {}
        }
    }
}

/// Where the Map draws what an entry reads.
enum Place {
    Line(usize),
    Box(usize),
}

/// A video line's own line; a wall's entry on its line (#347), a display's
/// on that display (#385), else its service's, device's or node's box.
fn place(g: &Graph, read: &ReadyRead) -> Option<Place> {
    if read.kind == ReadKind::VideoLine {
        let own = |e: &map::Edge| matches!(&e.sel, Sel::Video { id } if *id == read.target);
        return g.edges.iter().position(own).map(Place::Line);
    }
    let named = |e: Option<&String>| {
        let rest = read.pointer.as_deref().zip(e);
        rest.and_then(|(p, e)| p.strip_prefix(e.as_str()))
            .is_some_and(|r| r.starts_with('/'))
    };
    let wall = |e: &map::Edge| named(e.leg.as_ref().and_then(|l| l.entry.as_ref()));
    if let Some(i) = g.edges.iter().position(wall) {
        return Some(Place::Line(i));
    }
    let display = g.nodes.iter().position(|n| named(n.entry.as_ref()));
    display
        .or_else(|| map::chosen_box(g, Some(&sel(read))))
        .map(Place::Box)
}

/// The link of a read (an entry's, an alarm's): to the line or box the Map
/// draws it on, else its read's ([`hash`]).
pub fn drawn_at(g: &Graph, read: &ReadyRead) -> String {
    let at = place(g, read).and_then(|p| match p {
        Place::Line(i) => Some(g.edges[i].sel.clone()),
        Place::Box(i) => map::node_sel(g, i),
    });
    at.map_or_else(|| hash(read), |s| s.hash())
}

/// Line `e` is what the event's entry `item` names, and it is not ok.
fn needs(e: &mut map::Edge, item: &ReadyItem) {
    if e.state < State::Bad {
        e.state = State::Bad;
        e.words = Some(why(item).into_owned());
        e.trouble = Some(why(item).into_owned());
    }
    e.title.push_str(&format!(" · {}", Need::of(item).whole));
}

/// A box's hover (`title`): its own, then each entry not ok it is on a
/// line of its own (#294: the whole words; the box cuts them).
pub fn with_hover(n: &map::Node, hover: String) -> String {
    n.ready
        .iter()
        .fold(hover, |all, need| format!("{all}\n{}", need.whole))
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

/// The event tile while `/api/readiness` does not read: amber, with the
/// error, so a read that fails never looks like a ready event.
pub fn unread(error: &str) -> Tile {
    Tile {
        id: "tile-event",
        title: "Event",
        words: format!("not read: {error}"),
        class: "warn",
        href: "#map".to_owned(),
        hover: String::new(),
    }
}

#[cfg(test)]
mod tests;
