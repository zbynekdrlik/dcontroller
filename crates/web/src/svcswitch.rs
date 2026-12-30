//! Switching a rig service on or off in its machine's panel (#260 step 3,
//! mockup `docs/mockups/map-machines-v1.html`: "Switch on… / Switch off…"
//! per service; `docs/rig-service-contract.md` §3). Each service row of the
//! machine is listed with its state; one that says its state and takes a
//! switch has its button. A click asks first, then `POST
//! /api/services/{id}/state`; the server sends it with the box's token,
//! reads it back and logs it in Changes. The answer (a refusal in the
//! service's own words) stays beside its row, in the [`SwitchCtl`]
//! context: the actions are drawn again whenever the graph changes, and a
//! switch changes the graph (the row dims).

use leptos::prelude::*;
use leptos::task::spawn_local;
use mcontrol_api::service::{Service, StateReply, StateSet};

use crate::map::{self, Graph};
use crate::mappage::{self, MapCtl};

const SWITCH_HOVER: &str = "Switches the service's function on or off on its machine (rig-service contract v2). Off: it uses no CPU beyond its API, holds no device and sends nothing to the rig; its API stays reachable.";

/// The last switch's answer and the one running, by service id.
#[derive(Clone, Copy)]
pub struct SwitchCtl {
    pub note: RwSignal<Option<(String, String)>>,
    pub busy: RwSignal<Option<String>>,
}

impl SwitchCtl {
    pub fn new() -> Self {
        SwitchCtl {
            note: RwSignal::new(None),
            busy: RwSignal::new(None),
        }
    }
}

/// One service of a machine as its panel lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchRow {
    pub id: String,
    /// Its app and version, as its row on the Map.
    pub name: String,
    /// `on`, `off`, or `unreachable`; an older service that says no state
    /// is on (contract §7).
    pub state: &'static str,
    /// The state its button asks for; `None`: no button (it says no state,
    /// `switchable: false`, or it does not answer).
    pub to: Option<&'static str>,
    /// What it says is wrong with it now, and whether that is `bad` (#449:
    /// OBS is on, its broadcast comes); `None`: well, or it does not answer.
    pub problem: Option<(String, bool)>,
}

/// The service rows of the machine `machine` in `g`, in its rows' order,
/// with what `services` says of each.
pub fn rows(g: &Graph, services: &[Service], machine: &str) -> Vec<SwitchRow> {
    let Some(m) = map::machine_node_of(g, machine) else {
        return Vec::new();
    };
    map::rows_of(g, m)
        .into_iter()
        .filter_map(|r| {
            let n = &g.nodes[r];
            let id = n.service()?;
            let s = services.iter().find(|s| s.id == id)?;
            let (state, to) = if s.unreachable() {
                ("unreachable", None)
            } else if s.off() {
                ("off", s.switchable().then_some("on"))
            } else {
                ("on", s.switchable().then_some("off"))
            };
            Some(SwitchRow {
                id: s.id.clone(),
                // An OBS box's row (#259) goes by its node's name.
                name: n.program.as_ref().map_or_else(
                    || map::machines::part_name(n).to_owned(),
                    map::Program::label,
                ),
                state,
                to,
                problem: s
                    .problems
                    .first()
                    .filter(|_| state != "unreachable" && s.health.as_deref() != Some("ok"))
                    .map(|p| (p.clone(), s.health.as_deref() == Some("bad"))),
            })
        })
        .collect()
}

/// A switch's button: `Switch on…` or `Switch off…`.
pub fn button(to: &str) -> String {
    format!("Switch {to}…")
}

/// The confirm's question (under 60 characters for a short name).
pub fn question(to: &str, name: &str, machine: &str) -> String {
    format!("Switch {to} {name} on {machine}?")
}

/// The note after an answer: its words.
pub fn note_of(reply: &Result<StateReply, String>) -> String {
    match reply {
        Ok(r) => r.message.clone(),
        Err(e) => format!("its answer did not come: {e}"),
    }
}

async fn send(id: &str, to: &str) -> Result<StateReply, String> {
    let url = format!(
        "/api/services/{}/state",
        String::from(js_sys::encode_uri_component(id))
    );
    let res = gloo_net::http::Request::post(&url)
        .json(&StateSet {
            state: to.to_owned(),
        })
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        return Err(format!("server answered {}", res.status()));
    }
    res.json().await.map_err(|e| e.to_string())
}

/// The services of the machine `machine` with their state and switches;
/// nothing for a machine with no service. `all` is the whole rig.
#[component]
pub fn Switches(machine: String, all: Memo<Graph>) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let c = expect_context::<SwitchCtl>();
    let machine = StoredValue::new(machine);
    let list = Memo::new(move |_| {
        all.with(|g| {
            m.services.with(|s| match s {
                Some(Ok(s)) => rows(g, s, &machine.get_value()),
                _ => Vec::new(),
            })
        })
    });
    let row = move |r: SwitchRow| {
        let id = StoredValue::new(r.id.clone());
        let switch = r.to.map(|to| {
            let name = r.name.clone();
            let click = move |_| {
                let q = question(to, &name, &machine.get_value());
                if !window().confirm_with_message(&q).unwrap_or(false) {
                    return;
                }
                let id = id.get_value();
                c.busy.set(Some(id.clone()));
                c.note.set(Some((id.clone(), format!("switching {to}…"))));
                spawn_local(async move {
                    let reply = send(&id, to).await;
                    c.note.set(Some((id, note_of(&reply))));
                    c.busy.set(None);
                    // The state read back is the server's newest read.
                    mappage::fetch_links(m).await;
                });
            };
            view! {
                <button class="act" data-testid="svc-switch" data-to=to title=SWITCH_HOVER
                    disabled=move || c.busy.get().is_some()
                    on:click=click>{button(to)}</button>
            }
        });
        let note = move || {
            c.note.with(|n| match n {
                Some((of, words)) if *of == id.get_value() => words.clone(),
                _ => String::new(),
            })
        };
        let word = match r.state {
            "on" => "on-w",
            "off" => "off-w",
            _ => "bad-w",
        };
        view! {
            <div class="svc-switch" data-testid="svc-switch-row" data-service=r.id.clone() data-state=r.state>
                <span class="strong">{r.name.clone()}</span>
                <span class=word data-testid="svc-switch-state">{r.state}</span>
                {switch}
                {r.problem.map(|(words, bad)| view! {
                    <span class=if bad { "small bad-w" } else { "small warn-w" }
                        data-testid="svc-switch-problem">{words}</span>
                })}
                <span class="muted small" data-testid="svc-switch-note">{note}</span>
            </div>
        }
    };
    move || {
        let all = list.get();
        (!all.is_empty()).then(|| {
            view! {
                <div class="svc-switches" data-testid="svc-switches">
                    {all.into_iter().map(row).collect_view()}
                </div>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcontrol_api::service::ServiceMachine;

    fn service(id: &str, app: &str, state: Option<&str>) -> Service {
        Service {
            id: id.into(),
            host: "10.77.9.67".into(),
            app: Some(app.into()),
            health: Some("ok".into()),
            age_s: Some(1),
            state: state.map(Into::into),
            machine: Some(ServiceMachine {
                name: "cam7".into(),
                addresses: vec!["10.77.9.67".into()],
            }),
            ..Service::default()
        }
    }

    #[test]
    fn a_machines_services_are_listed_with_their_state_and_a_switch_where_they_take_one() {
        // cam7 borrowed from PP for vdisplay only: vdisplay on, capture off,
        // an intercom that does not answer, the machine service (switchable:
        // false), an older tally (no state: on, no switch).
        let mut machine = service("10.77.9.67:8893", "machine", Some("on"));
        machine.switchable = Some(false);
        let mut intercom = service("10.77.9.67:8790", "intercom", Some("on"));
        intercom.error = Some("connection refused".into());
        let mut tally = service("10.77.9.67:9240", "tally", None);
        tally.machine = None;
        tally.listed_by = Some(machine.id.clone());
        let services = vec![
            service("10.77.9.67:8795", "vdisplay", Some("on")),
            service("10.77.9.67:8794", "capture", Some("off")),
            intercom,
            machine,
            tally,
        ];
        let d = mcontrol_api::Devices::default();
        let mut g = map::build(&d, None, map::Span::H1);
        crate::services::with_services(&mut g, &services, &d, None);
        let g = map::machines::with_machines(&g, &d, None, &services, &[]);
        let got: Vec<(String, &str, Option<&str>)> = rows(&g, &services, "cam7")
            .into_iter()
            .map(|r| (r.id, r.state, r.to))
            .collect();
        assert_eq!(
            got,
            [
                ("10.77.9.67:8790".to_owned(), "unreachable", None),
                ("10.77.9.67:8794".to_owned(), "off", Some("on")),
                ("10.77.9.67:8795".to_owned(), "on", Some("off")),
                ("10.77.9.67:8893".to_owned(), "on", None),
                ("10.77.9.67:9240".to_owned(), "on", None),
            ]
        );
        assert!(rows(&g, &services, "strih-snv").is_empty());
        // What is wrong with one now stands beside its state, the newest
        // read's; not what one that does not answer said last.
        let mut ill = services.clone();
        for (i, health) in [(0, "warn"), (1, "bad"), (2, "bad"), (4, "ok")] {
            ill[i].health = Some(health.into());
            ill[i].problems = vec![format!("{health} {i}"), "another".into()];
        }
        let said: Vec<Option<(String, bool)>> = rows(&g, &ill, "cam7")
            .into_iter()
            .map(|r| r.problem)
            .collect();
        assert_eq!(
            said,
            [
                None,
                Some(("bad 1".to_owned(), true)),
                Some(("warn 0".to_owned(), false)),
                None,
                None,
            ]
        );
        assert_eq!(button("off"), "Switch off…");
        let q = question("off", "vdisplay 0.1.43", "mediabox-besiedka-snv");
        assert_eq!(q, "Switch off vdisplay 0.1.43 on mediabox-besiedka-snv?");
        assert!(q.chars().count() < 60);
        assert_eq!(
            note_of(&Ok(StateReply {
                message: "refused by the service: HTTP 409: another change runs".into(),
                ..StateReply::default()
            })),
            "refused by the service: HTTP 409: another change runs"
        );
        // The page lost the answer, the switch may have worked.
        assert_eq!(
            note_of(&Err("timeout".into())),
            "its answer did not come: timeout"
        );
    }
}
