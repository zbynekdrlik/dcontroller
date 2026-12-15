//! Machines in the panel under the Map (#260, owner 14.12.2026: a box is
//! the machine, its services inside): a part's "Machine" field (the name
//! of the machine to join it to, typed or picked from the machines on the
//! Map, and the way out of it) and a machine's "Name" field. Each change
//! is asked first, stored on the box (`POST /api/machine`) and logged in
//! Changes per part; the grouping itself is pure in `map/machines.rs`.

use dcontroller_api::{MachineReply, MachineSet, Places};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::map::{self, Graph, NodeKind, Sel};
use crate::mappage::MapCtl;

const JOIN_HOVER: &str = "The machine (PC, mediabox, device) this part runs on: joined, it stands in that machine's box on the Map, with the machine's other parts.";
const OUT_HOVER: &str = "Clears the join. A part at the machine's own address, or one that carries the machine's name, stays in its box all the same.";
const HELD_HOVER: &str = "This part stays in its machine whatever its join (its address keeps it there): the machine's name is set on the machine.";
const SAID_HOVER: &str = "Its services say the machine's name (rig-service contract v2): it is set on the machine, not here. An operator's name for it stays stored and is not shown as its name.";
const NAME_HOVER: &str = "The machine's name on the Map. Every part of it is joined to that name, so the machine stays one when an address changes; its place follows the name.";

/// The confirm's question for joining `parts` (the part itself first) to
/// the machine `name`.
pub fn join_question(parts: &[String], name: &str) -> String {
    format!("Join {} to the machine {name}?", parts.join(", "))
}

/// The confirm's question for taking `part` out of the machine `name`.
pub fn out_question(part: &str, name: &str) -> String {
    format!("Take {part} out of the machine {name}?")
}

/// The confirm's question for naming the machine `old` (its address while
/// it has no name) `new`, with the parts that take the name; an empty
/// `new` takes its name away.
pub fn name_question(old: &str, new: &str, parts: &[String]) -> String {
    if new.is_empty() {
        format!(
            "Take the name off the machine {old}? Parts: {}.",
            parts.join(", ")
        )
    } else {
        format!(
            "Name the machine {old}: {new}? Parts: {}.",
            parts.join(", ")
        )
    }
}

/// What the page says after a change.
pub fn done_words(parts: &[String], name: &str) -> String {
    if name.is_empty() {
        format!("{}: in no machine by a join", parts.join(", "))
    } else {
        format!("{}: joined to {name}", parts.join(", "))
    }
}

/// The names a part may be joined to: the machines on the Map that have a
/// name and those the joins name, each once (case aside), by name. A
/// machine still named by its address is not offered: joined to, that
/// address would be its name for good.
pub fn offered(g: &Graph, places: Option<&Places>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let on_map = g
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Machine && !map::machines::unnamed(n))
        .map(|n| n.name.as_str());
    let joined = places.map(Places::machine_names).unwrap_or_default();
    for n in on_map.chain(joined) {
        if !names.iter().any(|x| x.eq_ignore_ascii_case(n)) {
            names.push(n.to_owned());
        }
    }
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// The names offered to `part` (#260, the join-name line): a part its
/// named machine holds whatever its join (`machines::held`) is offered
/// that machine alone; any other part every name [`offered`] lists.
pub fn offered_to(g: &Graph, places: Option<&Places>, part: &str) -> Vec<String> {
    match held(g, places, part) {
        Some(machine) => vec![machine],
        None => offered(g, places),
    }
}

/// The named machine that holds `part` whatever its join
/// (`machines::held`), read off the whole rig's parts and the joins.
pub fn held(g: &Graph, places: Option<&Places>, part: &str) -> Option<String> {
    let joins = places.map_or(&[][..], |p| p.machines.as_slice());
    dcontroller_api::machines::held(&g.parts, joins, part)
}

/// What joining `part` to `name` asks of the server ([`join_request`]),
/// or why nothing is asked: the join would rename the named machine that
/// holds the part (`machines::refused`, the server's own rule too).
pub fn join_asked(
    g: &Graph,
    places: Option<&Places>,
    part: &str,
    name: &str,
) -> Result<MachineSet, String> {
    let req = join_request(g, places, part, name);
    let joins = places.map_or(&[][..], |p| p.machines.as_slice());
    match dcontroller_api::machines::refused(&g.parts, joins, &req) {
        Some(why) => Err(why),
        None => Ok(req),
    }
}

/// What naming the machine `old` (on the Map `g`) `new` asks of the
/// server: every part of it joined to the name, with the name it had (its
/// place is kept under its name and follows it). An empty `new` takes its
/// name off: its parts' joins are cleared, and its place goes to the part
/// that carries the name, else to its first part; so the request names
/// every part, in its rows' order. `None` when there is nothing to ask:
/// the name it has, or a name to take off a machine that has none of its
/// own (no part of it is joined: its video node or its address names it).
pub fn name_request(
    g: &Graph,
    places: Option<&Places>,
    old: &str,
    new: &str,
) -> Option<MachineSet> {
    let i = map::machine_node_of(g, old)?;
    let parts: Vec<String> = map::rows_of(g, i)
        .into_iter()
        .map(|r| g.nodes[r].name.clone())
        .collect();
    let joined = places.is_some_and(|p| parts.iter().any(|x| p.machine_of(x).is_some()));
    if parts.is_empty() || new == old || (new.is_empty() && !joined) {
        return None;
    }
    Some(MachineSet {
        parts,
        machine: new.to_owned(),
        was: Some(old.to_owned()),
    })
}

/// What joining `part` to the machine name `name` asks of the server: the
/// part alone (a machine is one by its name). When the join names the
/// machine the part stands in anew (`machines::named_anew_by`), also the
/// name it had, so its place follows; so too when it gives up the name a
/// machine its services name stands by for its place
/// (`machines::place_given_up_by`, #260), and when a join to its own name
/// leaves its machine of one part as its take-out would
/// (`machines::unnamed_by_own_name`).
pub fn join_request(g: &Graph, places: Option<&Places>, part: &str, name: &str) -> MachineSet {
    let joins = places.map_or(&[][..], |p| p.machines.as_slice());
    MachineSet {
        parts: vec![part.to_owned()],
        machine: name.to_owned(),
        was: map::machines::named_anew_by(g, joins, part, name)
            .or_else(|| map::machines::place_given_up_by(g, joins, part, Some(name)))
            .or_else(|| map::machines::unnamed_by_own_name(g, joins, part, name)),
    }
}

/// What taking `part` out of the machine it is joined to asks: its join
/// cleared. When that takes the machine's name off
/// (`machines::unnamed_by_out`), the request is the one that takes the
/// name off (every row, the name it had), so its place stays with a part.
/// When it gives up the name a machine its services name stands by for
/// its place (`machines::place_given_up_by`, #260), that name goes with
/// it, so the place goes to the part.
pub fn out_request(g: &Graph, places: Option<&Places>, part: &str) -> MachineSet {
    let joins = places.map_or(&[][..], |p| p.machines.as_slice());
    match map::machines::unnamed_by_out(g, joins, part) {
        Some(c) => MachineSet {
            parts: c.rows,
            machine: String::new(),
            was: Some(c.was),
        },
        None => MachineSet {
            parts: vec![part.to_owned()],
            machine: String::new(),
            was: map::machines::place_given_up_by(g, joins, part, None),
        },
    }
}

async fn send(req: &MachineSet) -> Result<Places, String> {
    let res = gloo_net::http::Request::post("/api/machine")
        .json(req)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        let why = res.text().await.unwrap_or_default();
        return Err(format!(
            "not stored: server answered {} {why}",
            res.status()
        ));
    }
    // A refusal (#260: a part its named machine holds) is the server's own
    // words with `ok: false`, nothing stored.
    let reply: MachineReply = res.json().await.map_err(|e| e.to_string())?;
    if reply.ok {
        Ok(reply.places)
    } else {
        Err(format!("not stored: {}", reply.message))
    }
}

/// Asks, then stores `req`: its parts joined to its machine (empty: taken
/// out). The answer or the refusal is the note under `key`; `then` runs
/// once stored.
fn change(
    m: MapCtl,
    key: String,
    question: String,
    req: MachineSet,
    then: impl FnOnce() + 'static,
) {
    if !window().confirm_with_message(&question).unwrap_or(false) {
        return;
    }
    spawn_local(async move {
        match send(&req).await {
            Ok(p) => {
                m.places.set(Some(p));
                m.machine_draft.set(None);
                m.machine_note
                    .set(Some((key, done_words(&req.parts, &req.machine))));
                then();
            }
            Err(e) => m.machine_note.set(Some((key, e))),
        }
    });
}

/// A field's ids: one per key, so two fields can share a page.
fn ids(kind: &str, key: &str) -> (String, String) {
    let slug: String = key
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    (format!("{kind}-of-{slug}"), format!("{kind}s-for-{slug}"))
}

/// A part's machine in its panel (#260): the name it is joined to, a name
/// to join it to (typed, or picked from the machines on the Map), and the
/// way out. `all` is the whole rig.
#[component]
pub fn JoinEdit(part: String, all: Memo<Graph>) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let (input_id, list_id) = ids("machine", &part);
    let part = StoredValue::new(part);
    // The machine its join names, as stored.
    let joined = Memo::new(move |_| {
        m.places.with(|p| {
            p.as_ref()
                .and_then(|p| p.machine_of(&part.get_value()))
                .map(str::to_owned)
        })
    });
    let text = Memo::new(move |_| match m.machine_draft.get() {
        Some((of, t)) if of == part.get_value() => t,
        _ => joined.get().unwrap_or_default(),
    });
    // The machine it stands in on the Map now, by a join or by its address.
    let standing = Memo::new(move |_| {
        all.with(|g| map::machines::standing_in(g, &part.get_value()).map(str::to_owned))
    });
    // The named machine that holds it whatever its join: offered alone,
    // renamed only on the machine itself.
    let held_by =
        Memo::new(move |_| all.with(|g| m.places.with(|p| held(g, p.as_ref(), &part.get_value()))));
    let join = move |_| {
        let (p, name) = (part.get_value(), text.get_untracked().trim().to_owned());
        if name.is_empty() {
            return;
        }
        // The part alone: a machine is one by its name, so the join puts
        // it with whatever carries that name on the Map. Another name on a
        // part its machine holds is asked nothing (the server refuses it
        // too): the note says where the name is set.
        let asked = all.with_untracked(|g| {
            m.places
                .with_untracked(|pl| join_asked(g, pl.as_ref(), &p, &name))
        });
        match asked {
            Ok(req) => change(m, p, join_question(&req.parts, &req.machine), req, || {}),
            Err(why) => m.machine_note.set(Some((p, why))),
        }
    };
    let out = move |_| {
        let p = part.get_value();
        let Some(name) = joined.get_untracked() else {
            return;
        };
        let req = all.with_untracked(|g| {
            m.places
                .with_untracked(|pl| out_request(g, pl.as_ref(), &p))
        });
        change(m, p.clone(), out_question(&p, &name), req, || {});
    };
    let names = move || {
        let offered = all.with(|g| {
            m.places
                .with(|p| offered_to(g, p.as_ref(), &part.get_value()))
        });
        offered
            .into_iter()
            .map(|n| view! { <option value=n></option> })
            .collect_view()
    };
    let note = move || {
        m.machine_note.with(|n| match n {
            Some((of, words)) if *of == part.get_value() => words.clone(),
            _ => String::new(),
        })
    };
    view! {
        <div class="place" data-testid="machine-join" data-part=part.get_value()
            data-machine=move || joined.get().unwrap_or_default()
            data-in=move || standing.get().unwrap_or_default()
            data-held=move || held_by.get().unwrap_or_default()>
            <label for=input_id.clone() title=JOIN_HOVER>"Machine"</label>
            <input id=input_id list=list_id.clone() data-testid="machine-input" maxlength="40"
                placeholder=move || standing.get().unwrap_or_else(|| "a machine's name".to_owned())
                prop:value=move || text.get()
                on:input=move |ev| m.machine_draft.set(Some((part.get_value(), event_target_value(&ev))))/>
            <datalist id=list_id data-testid="machine-names">{names}</datalist>
            <button class="act" data-testid="machine-set" title=JOIN_HOVER on:click=join>"Machine…"</button>
            {move || joined.get().map(|_| view! {
                <button class="act" data-testid="machine-out" title=OUT_HOVER on:click=out>"Take out…"</button>
            })}
            // Held by its machine: its name is set on the machine.
            {move || held_by.get().map(|name| view! {
                <a class="act" data-testid="machine-rename" title=HELD_HOVER
                    href=Sel::Machine { name }.hash()>"Set name…"</a>
            })}
            <span class="muted small" data-testid="machine-note">{note}</span>
        </div>
    }
}

/// A machine's name in its panel (#260): set here, every part of the
/// machine joined to it. `all` is the whole rig.
#[component]
pub fn NameEdit(name: String, all: Memo<Graph>) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let (input_id, _) = ids("machine-name", &name);
    let key = StoredValue::new(format!("machine:{name}"));
    let machine = StoredValue::new(name);
    // Its address stands for its name until it is named.
    let unnamed = Memo::new(move |_| {
        all.with(|g| {
            map::machine_node_of(g, &machine.get_value())
                .is_some_and(|i| map::machines::unnamed(&g.nodes[i]))
        })
    });
    let text = Memo::new(move |_| match m.machine_draft.get() {
        Some((of, t)) if of == key.get_value() => t,
        _ if unnamed.get() => String::new(),
        _ => machine.get_value(),
    });
    let set = move |_| {
        let (old, new) = (machine.get_value(), text.get_untracked().trim().to_owned());
        let asked = all.with_untracked(|g| {
            m.places
                .with_untracked(|p| name_request(g, p.as_ref(), &old, &new))
        });
        let Some(req) = asked else {
            return;
        };
        let question = name_question(&old, &new, &req.parts);
        // The choice follows the machine to its new name; a machine whose
        // name was taken away may be none any more.
        let hash = if new.is_empty() {
            m.view.get_untracked().hash().to_owned()
        } else {
            Sel::Machine { name: new.clone() }.hash()
        };
        let note_key = if new.is_empty() {
            key.get_value()
        } else {
            format!("machine:{new}")
        };
        change(m, note_key, question, req, move || {
            let _ = window().location().set_hash(&hash);
        });
    };
    let note = move || {
        m.machine_note.with(|n| match n {
            Some((of, words)) if *of == key.get_value() => words.clone(),
            _ => String::new(),
        })
    };
    // Its services name it (contract v2): no name is set here; an
    // operator's name still stored is said.
    let said = Memo::new(move |_| {
        all.with(|g| {
            m.places
                .with(|p| named_by_services(g, p.as_ref(), &machine.get_value()))
        })
    });
    view! {
        <div class="place" data-testid="machine-name" data-machine=machine.get_value()
            data-said=move || if said.get().is_some() { "true" } else { "false" }>
            <label for=input_id.clone() title=NAME_HOVER>"Name"</label>
            <input id=input_id data-testid="machine-name-input" maxlength="40"
                placeholder=machine.get_value()
                prop:readonly=move || said.get().is_some()
                prop:value=move || text.get()
                on:input=move |ev| m.machine_draft.set(Some((key.get_value(), event_target_value(&ev))))/>
            {move || said.get().is_none().then(|| view! {
                <button class="act" data-testid="machine-name-set" title=NAME_HOVER on:click=set>"Set name…"</button>
            })}
            {move || said.get().map(|stored| view! {
                <span class="muted small" data-testid="machine-said" title=SAID_HOVER>{said_words(stored.as_deref())}</span>
            })}
            <span class="muted small" data-testid="machine-name-note">{note}</span>
        </div>
    }
}

/// Whether the machine `name` on the Map `g` is named by its services
/// (contract v2, #260): `Some` with an operator's name for it still stored
/// (a join of one of its parts to another name), if any; `None` for a
/// machine named here (a join, its video node, its address).
pub fn named_by_services(g: &Graph, places: Option<&Places>, name: &str) -> Option<Option<String>> {
    let joins = places.map_or(&[][..], |p| p.machines.as_slice());
    dcontroller_api::machines::group(&g.parts, joins)
        .into_iter()
        .find(|m| m.said && m.name.eq_ignore_ascii_case(name))
        .map(|m| m.stored)
}

/// What a machine named by its services says beside its name: so, and an
/// operator's name still stored.
pub fn said_words(stored: Option<&str>) -> String {
    match stored {
        Some(s) => format!("named by its services · stored name {s}"),
        None => "named by its services".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::MachineJoin;

    fn names(n: &[&str]) -> Vec<String> {
        n.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn each_change_asks_in_words_that_name_the_parts_and_the_machine() {
        assert_eq!(
            join_question(&names(&["strih-snv-obs"]), "strih-snv"),
            "Join strih-snv-obs to the machine strih-snv?"
        );
        assert_eq!(
            out_question("strih-snv-obs", "strih-snv"),
            "Take strih-snv-obs out of the machine strih-snv?"
        );
        let parts = names(&["ABLETON-FOH-dlisten", "band-asio-dante"]);
        assert_eq!(
            name_question("10.77.7.30", "fohabl", &parts),
            "Name the machine 10.77.7.30: fohabl? Parts: ABLETON-FOH-dlisten, band-asio-dante."
        );
        assert_eq!(
            name_question("fohabl", "", &parts),
            "Take the name off the machine fohabl? Parts: ABLETON-FOH-dlisten, band-asio-dante."
        );
        assert_eq!(
            done_words(&parts, "fohabl"),
            "ABLETON-FOH-dlisten, band-asio-dante: joined to fohabl"
        );
        assert_eq!(
            done_words(&names(&["strih-snv-obs"]), ""),
            "strih-snv-obs: in no machine by a join"
        );
    }

    #[test]
    fn naming_a_machine_joins_all_its_parts_and_says_the_name_it_had() {
        let node = |name: &str, kind: NodeKind, of: Option<usize>| map::Node {
            of,
            ..map::Node::new(name, kind, [String::new(), String::new()])
        };
        // A machine named by its address (no join yet), one by a join.
        let g = Graph {
            nodes: vec![
                node("10.77.7.30", NodeKind::Machine, None),
                node("ableton-dlisten", NodeKind::Device, Some(0)),
                node("ableton-dsend", NodeKind::Device, Some(0)),
                node("strih-snv", NodeKind::Machine, None),
                node("strih-snv", NodeKind::Video, Some(3)),
                node("10.77.9.202:8790", NodeKind::Service, Some(3)),
            ],
            ..Graph::default()
        };
        let places = Places {
            machines: vec![MachineJoin {
                part: "ableton-dsend".into(),
                machine: "fohabl".into(),
            }],
            ..Places::default()
        };
        // Named: every part, and the name it had (its place follows).
        assert_eq!(
            name_request(&g, None, "10.77.7.30", "fohabl"),
            Some(MachineSet {
                parts: names(&["ableton-dlisten", "ableton-dsend"]),
                machine: "fohabl".into(),
                was: Some("10.77.7.30".into()),
            })
        );
        // The name it has: nothing to ask. A machine the Map has not: none.
        assert_eq!(name_request(&g, None, "strih-snv", "strih-snv"), None);
        assert_eq!(name_request(&g, None, "nobody", "pc"), None);
        // Its name taken off: its joins cleared; every part in its rows'
        // order and the name it had, so its place stays with a part.
        assert_eq!(
            name_request(&g, Some(&places), "10.77.7.30", ""),
            Some(MachineSet {
                parts: names(&["ableton-dlisten", "ableton-dsend"]),
                machine: String::new(),
                was: Some("10.77.7.30".into()),
            })
        );
        // A machine named by its video node has no join to clear: nothing
        // is asked (it would log "unchanged" per part and drop the choice).
        assert_eq!(name_request(&g, Some(&places), "strih-snv", ""), None);
        assert_eq!(name_request(&g, None, "10.77.7.30", ""), None);
    }

    #[test]
    fn a_join_or_a_take_out_that_changes_the_machines_name_says_the_name_it_had() {
        use map::machines::{Kind, Part};
        // The Ableton PC: two Dante devices at one address. The rules are
        // `map::machines`' (tested there on the SNV shape); here the two
        // requests' shape.
        let dante = |name: &str| Part {
            name: name.into(),
            kind: Kind::Dante,
            dante: Some("10.77.7.30".into()),
            host: None,
            under: None,
            listed: true,
            macs: Vec::new(),
            said: None,
            addresses: Vec::new(),
        };
        let g = Graph {
            parts: vec![dante("ableton-dlisten"), dante("ableton-dsend")],
            ..Graph::default()
        };
        let one = |part: &str, machine: &str, was: Option<&str>| MachineSet {
            parts: names(&[part]),
            machine: machine.into(),
            was: was.map(str::to_owned),
        };
        let joined = |parts: &[&str]| Places {
            machines: parts
                .iter()
                .map(|p| MachineJoin {
                    part: (*p).into(),
                    machine: "fohabl".into(),
                })
                .collect(),
            ..Places::default()
        };
        // A join gives the machine (by its address so far) its first name:
        // its place is under the address and follows. With the places not
        // read yet there are no joins: the same.
        for places in [None, Some(&Places::default())] {
            assert_eq!(
                join_request(&g, places, "ableton-dsend", "fohabl"),
                one("ableton-dsend", "fohabl", Some("10.77.7.30"))
            );
        }
        // The one join that names it, changed: named anew. Spelled anew, or
        // with another part joined too: the part alone.
        let last = joined(&["ableton-dsend"]);
        assert_eq!(
            join_request(&g, Some(&last), "ableton-dsend", "abl2"),
            one("ableton-dsend", "abl2", Some("fohabl"))
        );
        assert_eq!(
            join_request(&g, Some(&last), "ableton-dsend", "FohAbl"),
            one("ableton-dsend", "FohAbl", None)
        );
        let both = joined(&["ableton-dlisten", "ableton-dsend"]);
        assert_eq!(
            join_request(&g, Some(&both), "ableton-dsend", "abl2"),
            one("ableton-dsend", "abl2", None)
        );
        // One of two joins taken out: the name stays, the part alone.
        assert_eq!(
            out_request(&g, Some(&both), "ableton-dsend"),
            one("ableton-dsend", "", None)
        );
        // The last join taken out: the machine's name goes with it, so the
        // request takes the name off (every row, the name it had).
        assert_eq!(
            out_request(&g, Some(&last), "ableton-dsend"),
            MachineSet {
                parts: names(&["ableton-dlisten", "ableton-dsend"]),
                machine: String::new(),
                was: Some("fohabl".into()),
            }
        );
        // No join read, or a part that stands in no machine: the part alone.
        assert_eq!(
            out_request(&g, None, "ableton-dsend"),
            one("ableton-dsend", "", None)
        );
        assert_eq!(out_request(&g, Some(&last), "desk"), one("desk", "", None));
        assert_eq!(
            join_request(&g, None, "desk", "regie"),
            one("desk", "regie", None)
        );
    }

    #[test]
    fn a_part_its_named_machine_holds_is_offered_that_machine_and_asks_no_other_name() {
        use map::machines::{Kind, Part};
        // The Ableton PC: three Dante devices at one address; the Yamaha
        // card alone. Named fohabl by one join, every part of it is held.
        let dante = |name: &str, ip: &str| Part {
            name: name.into(),
            kind: Kind::Dante,
            dante: Some(ip.into()),
            host: None,
            under: None,
            listed: true,
            macs: Vec::new(),
            said: None,
            addresses: Vec::new(),
        };
        let g = Graph {
            nodes: vec![map::Node::new(
                "fohabl",
                NodeKind::Machine,
                [String::new(), String::new()],
            )],
            parts: vec![
                dante("ableton-dlisten", "10.77.7.30"),
                dante("ableton-dsend", "10.77.7.30"),
                dante("band-asio-dante", "10.77.7.30"),
                dante("foh-abl-yamaha", "10.77.7.10"),
            ],
            ..Graph::default()
        };
        let places = Places {
            machines: vec![
                MachineJoin {
                    part: "ableton-dsend".into(),
                    machine: "fohabl".into(),
                },
                MachineJoin {
                    part: "x".into(),
                    machine: "regie".into(),
                },
            ],
            ..Places::default()
        };
        assert_eq!(offered_to(&g, Some(&places), "band-asio-dante"), ["fohabl"]);
        assert_eq!(offered_to(&g, Some(&places), "ableton-dsend"), ["fohabl"]);
        // A part alone: every name.
        assert_eq!(
            offered_to(&g, Some(&places), "foh-abl-yamaha"),
            ["fohabl", "regie"]
        );
        // Another name: nothing asked, the reason in words; its own name
        // (any spelling): asked.
        let why = join_asked(&g, Some(&places), "band-asio-dante", "regie").unwrap_err();
        assert_eq!(
            why,
            "band-asio-dante stays in the machine fohabl whatever its join"
        );
        assert!(join_asked(&g, Some(&places), "ableton-dsend", "abl2").is_err());
        assert_eq!(
            join_asked(&g, Some(&places), "band-asio-dante", "FOHABL"),
            Ok(MachineSet {
                parts: names(&["band-asio-dante"]),
                machine: "FOHABL".into(),
                was: None,
            })
        );
        assert!(join_asked(&g, Some(&places), "foh-abl-yamaha", "regie").is_ok());
        // With no name yet (no join), a join gives it its first.
        assert!(join_asked(&g, None, "band-asio-dante", "fohabl").is_ok());
    }

    #[test]
    fn a_lone_part_joined_to_a_pcs_name_is_asked_alone_and_taken_out_with_the_name() {
        use map::machines::{Kind, Part};
        // SNV 15.12.2026: iem-mixer, the one Dante device dcontroller knows
        // of PC iemmixer-snv; the Ableton PC's two devices at one address.
        let dante = |name: &str, ip: &str| Part {
            name: name.into(),
            kind: Kind::Dante,
            dante: Some(ip.into()),
            host: None,
            under: None,
            listed: true,
            macs: Vec::new(),
            said: None,
            addresses: Vec::new(),
        };
        let g = Graph {
            parts: vec![
                dante("ABLETON-FOH-dlisten", "10.77.7.30"),
                dante("ABLETON-FOH-dsend", "10.77.7.30"),
                dante("iem-mixer", "10.77.7.31"),
            ],
            ..Graph::default()
        };
        let one = |machine: &str, was: Option<&str>| MachineSet {
            parts: names(&["iem-mixer"]),
            machine: machine.into(),
            was: was.map(str::to_owned),
        };
        // Joined to the PC's name: the part alone, nothing else to follow
        // (it keeps its place, the machine stands in it).
        assert_eq!(
            join_asked(&g, None, "iem-mixer", "iemmixer-snv"),
            Ok(one("iemmixer-snv", None))
        );
        let joined = Places {
            machines: vec![MachineJoin {
                part: "iem-mixer".into(),
                machine: "iemmixer-snv".into(),
            }],
            ..Places::default()
        };
        // A machine of one part by its own join holds nothing: every name
        // is offered, and named anew in its own field the name it had goes
        // with it (its place follows).
        assert_eq!(held(&g, Some(&joined), "iem-mixer"), None);
        assert_eq!(
            offered_to(&g, Some(&joined), "iem-mixer"),
            offered(&g, Some(&joined))
        );
        assert_eq!(
            join_asked(&g, Some(&joined), "iem-mixer", "iem-pc"),
            Ok(one("iem-pc", Some("iemmixer-snv")))
        );
        // Joined into the Ableton PC by its address: asked, the part alone.
        assert_eq!(
            join_asked(&g, Some(&joined), "iem-mixer", "10.77.7.30"),
            Ok(one("10.77.7.30", None))
        );
        // Taken out: the machine goes, so its name is taken off with the
        // row (a place kept under it goes to the part). Joined to its own
        // name in its field: the machine goes too, and the name it had goes
        // with the join, so that place goes to the part's own name.
        assert_eq!(
            out_request(&g, Some(&joined), "iem-mixer"),
            one("", Some("iemmixer-snv"))
        );
        assert_eq!(
            join_asked(&g, Some(&joined), "iem-mixer", "IEM-MIXER"),
            Ok(one("IEM-MIXER", Some("iemmixer-snv")))
        );
        // Its machine named in its own panel: the row, the name it had.
        let node = |name: &str, kind: NodeKind, of: Option<usize>| map::Node {
            of,
            ..map::Node::new(name, kind, [String::new(), String::new()])
        };
        let drawn = Graph {
            nodes: vec![
                node("iemmixer-snv", NodeKind::Machine, None),
                node("iem-mixer", NodeKind::Device, Some(0)),
            ],
            ..g.clone()
        };
        assert_eq!(
            name_request(&drawn, Some(&joined), "iemmixer-snv", "iem-pc"),
            Some(one("iem-pc", Some("iemmixer-snv")))
        );
        assert_eq!(
            name_request(&drawn, Some(&joined), "iemmixer-snv", ""),
            Some(one("", Some("iemmixer-snv")))
        );
    }

    #[test]
    fn a_machine_its_services_name_is_named_there_and_a_stored_name_is_said() {
        use map::machines::{Kind, Part};
        // cam7's machine service says its name; a part with no word joined
        // to "pp-cam" by the operator before the service said it.
        let part = |name: &str, said: Option<&str>| Part {
            name: name.into(),
            kind: Kind::Service,
            dante: None,
            host: Some("10.77.9.67".into()),
            under: None,
            listed: true,
            macs: Vec::new(),
            said: said.map(Into::into),
            addresses: Vec::new(),
        };
        let g = Graph {
            parts: vec![
                part("10.77.9.67:8893", Some("cam7")),
                part("10.77.9.67:8794", Some("cam7")),
            ],
            ..Graph::default()
        };
        assert_eq!(named_by_services(&g, None, "CAM7"), Some(None));
        let places = Places {
            machines: vec![MachineJoin {
                part: "10.77.9.67:8794".into(),
                machine: "pp-cam".into(),
            }],
            ..Places::default()
        };
        assert_eq!(
            named_by_services(&g, Some(&places), "cam7"),
            Some(Some("pp-cam".to_owned()))
        );
        assert_eq!(named_by_services(&g, None, "strih-snv"), None);
        assert_eq!(said_words(None), "named by its services");
        assert_eq!(
            said_words(Some("pp-cam")),
            "named by its services · stored name pp-cam"
        );
    }

    #[test]
    fn a_part_is_offered_the_machines_on_the_map_and_the_joins_names_once() {
        let node =
            |name: &str, kind: NodeKind| map::Node::new(name, kind, [String::new(), String::new()]);
        // A machine still named by its address is not offered: joined
        // to, the address would be its name for good.
        let mut unnamed = node("10.77.7.30", NodeKind::Machine);
        unnamed.lines[1] = map::machines::NO_NAME.into();
        let g = Graph {
            nodes: vec![
                node("strih-snv", NodeKind::Machine),
                unnamed,
                node("mbc-snv", NodeKind::Device),
            ],
            ..Graph::default()
        };
        let places = Places {
            machines: vec![
                MachineJoin {
                    part: "a".into(),
                    machine: "Strih-SNV".into(),
                },
                MachineJoin {
                    part: "b".into(),
                    machine: "fohabl".into(),
                },
            ],
            ..Places::default()
        };
        assert_eq!(offered(&g, Some(&places)), ["fohabl", "strih-snv"]);
        assert_eq!(offered(&g, None), ["strih-snv"]);
        assert!(offered(&Graph::default(), None).is_empty());
    }
}
