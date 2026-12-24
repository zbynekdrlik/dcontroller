//! Where a box stands (#122, #260): a place belongs to a name, and a
//! machine with none of its own stands in the one kept under the name it
//! went by before its services named it, else in its first part's. Pure:
//! read off the graph's `places` (name, place); nothing here writes one.

use super::{Graph, NodeKind, machine_node_of, root, rows_of};

/// Where box `i`'s place is kept in `g.places`: under its own name. A
/// machine (#260) with no place of its own takes the place kept under the
/// name it went by before its services named it (`Node.went_by`: the
/// operator's name for it, or its address, so contract v2's word drops no
/// placed machine to "no place set"), else the place of its first part
/// that has one, in its rows' order (its video node, its Dante devices by
/// name, its services), drawn in this view or not (`Node.parts`): one
/// place in every view (#345).
pub(crate) fn placed_at(g: &Graph, i: usize) -> Option<usize> {
    let n = &g.nodes[i];
    if n.kind != NodeKind::Machine {
        return place_at(g, &n.name);
    }
    place_at(g, &n.name)
        .or_else(|| n.went_by.as_deref().and_then(|w| place_at(g, w)))
        .or_else(|| n.parts.iter().find_map(|p| place_at(g, p)))
}

/// Whether box `i` has a place by its own name, the one it went by, or a
/// row view `g` itself has: a place only another view's part gives its PC
/// ([`placed_at`]) is no reason to draw a device that is not there (#345).
pub(super) fn placed_here(g: &Graph, i: usize) -> bool {
    let n = &g.nodes[i];
    place_at(g, &n.name).is_some()
        || n.went_by
            .as_deref()
            .is_some_and(|w| place_at(g, w).is_some())
        || rows_of(g, i)
            .into_iter()
            .any(|r| place_at(g, &g.nodes[r].name).is_some())
}

/// Where the place of the name `name` is kept in `g.places`. A name
/// compares case aside, as everywhere (a join may spell a machine's name
/// anew; the box keeps one place per name): its exact spelling first.
fn place_at(g: &Graph, name: &str) -> Option<usize> {
    g.places.iter().position(|(d, _)| d == name).or_else(|| {
        g.places
            .iter()
            .position(|(d, _)| d.eq_ignore_ascii_case(name))
    })
}

/// The names whose stored place the box called `name` stands by: its own.
/// For a machine (#260) also the name it went by before its services named
/// it and each of its parts' that has one (it takes the first of them
/// while it has none of its own): taking a machine's place away takes all
/// of them, or it would stay where the next one puts it.
pub fn placed_under(g: &Graph, name: &str) -> Vec<String> {
    let Some(i) = machine_node_of(g, name) else {
        return vec![name.to_owned()];
    };
    let went_by = g.nodes[i].went_by.as_deref();
    let mut all: Vec<String> = g
        .places
        .iter()
        .filter(|(d, _)| d.eq_ignore_ascii_case(name))
        .chain(
            g.places
                .iter()
                .filter(|(d, _)| went_by.is_some_and(|w| d.eq_ignore_ascii_case(w))),
        )
        .map(|(d, _)| d.clone())
        .collect();
    for part in &g.nodes[i].parts {
        if let Some(k) = place_at(g, part)
            && !all.contains(&g.places[k].0)
        {
            all.push(g.places[k].0.clone());
        }
    }
    if all.is_empty() {
        all.push(name.to_owned());
    }
    all
}

/// The name the box called `name` is placed under (#260): a machine that
/// stands by another name's place (the one it went by, or a part's) is
/// kept there under that name, so a box dropped before it lands before
/// it. Every other box: its own name.
pub fn placed_as(g: &Graph, name: &str) -> String {
    machine_node_of(g, name)
        .and_then(|m| placed_at(g, m))
        .map_or_else(|| name.to_owned(), |k| g.places[k].0.clone())
}

/// The place box `i` stands in, as the page says it (#260: a machine's
/// may be a part's); `None` in "no place set".
pub fn place_of(g: &Graph, i: usize) -> Option<&str> {
    placed_at(g, root(g, i)).map(|k| g.places[k].1.as_str())
}
