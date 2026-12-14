//! Machines in the panel under the Map (#260, owner 14.12.2026: a box is
//! the machine, its services inside): a part's "Machine" field (the name
//! of the machine to join it to, typed or picked from the machines on the
//! Map, and the way out of it) and a machine's "Name" field. Each change
//! is asked first, stored on the box (`POST /api/machine`) and logged in
//! Changes per part; the grouping itself is pure in `map/machines.rs`.

use dcontroller_api::{MachineSet, Places};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::map::{self, Graph, NodeKind, Sel};
use crate::mappage::MapCtl;

const JOIN_HOVER: &str = "The machine (PC, mediabox, device) this part runs on: joined, it stands in that machine's box on the Map, with the machine's other parts.";
const OUT_HOVER: &str =
    "Clears the join. A part at the machine's own address stays in its box all the same.";
const NAME_HOVER: &str = "The machine's name on the Map. Every part of it is joined to that name, so the machine stays one when an address changes.";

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

/// The names a part may be joined to: the machines on the Map and those
/// the joins name, each once (case aside), by name.
pub fn offered(g: &Graph, places: Option<&Places>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let on_map = g
        .nodes
        .iter()
        .filter(|n| n.kind == NodeKind::Machine)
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
    res.json().await.map_err(|e| e.to_string())
}

/// Asks, then stores: `parts` joined to `name` (empty: taken out). The
/// answer or the refusal is the note under `key`; `then` runs once stored.
fn change(
    m: MapCtl,
    key: String,
    question: String,
    parts: Vec<String>,
    name: String,
    then: impl FnOnce() + 'static,
) {
    if !window().confirm_with_message(&question).unwrap_or(false) {
        return;
    }
    spawn_local(async move {
        let req = MachineSet {
            parts,
            machine: name,
        };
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
    let join = move |_| {
        let (p, name) = (part.get_value(), text.get_untracked().trim().to_owned());
        if name.is_empty() {
            return;
        }
        // With the parts of the machine that carries the name already.
        let parts = all.with_untracked(|g| map::machines::join_parts(g, &p, &name));
        change(m, p, join_question(&parts, &name), parts, name, || {});
    };
    let out = move |_| {
        let p = part.get_value();
        let Some(name) = joined.get_untracked() else {
            return;
        };
        change(
            m,
            p.clone(),
            out_question(&p, &name),
            vec![p],
            String::new(),
            || {},
        );
    };
    let names = move || {
        let offered = all.with(|g| m.places.with(|p| offered(g, p.as_ref())));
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
            data-in=move || standing.get().unwrap_or_default()>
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
        if new == old || (new.is_empty() && unnamed.get_untracked()) {
            return;
        }
        let parts = all.with_untracked(|g| {
            map::machine_node_of(g, &old)
                .map(|i| map::machines::name_parts(g, i, &new))
                .unwrap_or_default()
        });
        if parts.is_empty() {
            return;
        }
        let question = name_question(&old, &new, &parts);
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
        change(m, note_key, question, parts, new, move || {
            let _ = window().location().set_hash(&hash);
        });
    };
    let note = move || {
        m.machine_note.with(|n| match n {
            Some((of, words)) if *of == key.get_value() => words.clone(),
            _ => String::new(),
        })
    };
    view! {
        <div class="place" data-testid="machine-name" data-machine=machine.get_value()>
            <label for=input_id.clone() title=NAME_HOVER>"Name"</label>
            <input id=input_id data-testid="machine-name-input" maxlength="40"
                placeholder=machine.get_value()
                prop:value=move || text.get()
                on:input=move |ev| m.machine_draft.set(Some((key.get_value(), event_target_value(&ev))))/>
            <button class="act" data-testid="machine-name-set" title=NAME_HOVER on:click=set>"Set name…"</button>
            <span class="muted small" data-testid="machine-name-note">{note}</span>
        </div>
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
        // Joined to a machine that stands on the Map: its parts are named
        // too, they take the join with it.
        assert_eq!(
            join_question(&names(&["strih-snv-obs", "strih-snv"]), "strih-snv"),
            "Join strih-snv-obs, strih-snv to the machine strih-snv?"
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
    fn a_part_is_offered_the_machines_on_the_map_and_the_joins_names_once() {
        let node = |name: &str, kind: NodeKind| map::Node {
            name: name.into(),
            kind,
            lines: [String::new(), String::new()],
            badge: None,
            dsync: None,
            capture: None,
            out: None,
            same_name: None,
            hidden_sources: Vec::new(),
            health: None,
            app: None,
            of: None,
            tx: 0,
            rx: 0,
            dim: false,
        };
        let g = Graph {
            nodes: vec![
                node("strih-snv", NodeKind::Machine),
                node("10.77.7.30", NodeKind::Machine),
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
        assert_eq!(
            offered(&g, Some(&places)),
            ["10.77.7.30", "fohabl", "strih-snv"]
        );
        assert_eq!(offered(&g, None), ["10.77.7.30", "strih-snv"]);
        assert!(offered(&Graph::default(), None).is_empty());
    }
}
