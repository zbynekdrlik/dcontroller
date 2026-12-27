//! The actions of the panel under the Map (#213: the last part of every
//! choice's panel): where to go from here, and what can be done — a box's
//! place field (for the name its drag moves), a device's card, an absent
//! device's "forget", a video node's "leave out", a service's settings.

use super::super::*;
use super::Detail;
use crate::mappage::{MapCtl, load_links, put_place, send_leave_out};

/// A device that was on the network and is not now (#122): when it was
/// last seen, what it was, and the way to forget it once it is gone for
/// good (an explicit, confirmed, logged action).
#[component]
fn AbsentDevice(absent: dcontroller_api::Absent) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let name = StoredValue::new(absent.device.name.clone());
    let note = RwSignal::new(String::new());
    let what = [
        absent.device.manufacturer.clone(),
        absent.device.model.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    let forget = move |_| {
        let device = name.get_value();
        let ask = format!(
            "Forget {device}? Its box, its place and its last subscriptions leave the Map. It comes back when it is on the network again."
        );
        if !window().confirm_with_message(&ask).unwrap_or(false) {
            return;
        }
        spawn_local(async move {
            let req = dcontroller_api::Forget {
                device: device.clone(),
            };
            let res = async {
                let r = gloo_net::http::Request::post("/api/forget")
                    .json(&req)
                    .map_err(|e| e.to_string())?
                    .send()
                    .await
                    .map_err(|e| e.to_string())?;
                if r.ok() {
                    Ok(())
                } else {
                    Err(format!("server answered {}", r.status()))
                }
            }
            .await;
            match res {
                Ok(()) => {
                    note.set(format!("{device} forgotten"));
                    // The drawing or the table it was chosen in (#221).
                    let _ = window().location().set_hash(m.view.get_untracked().hash());
                }
                Err(e) => note.set(format!("Not forgotten: {e}")),
            }
        });
    };
    view! {
        <div class="panel absent" data-testid="map-dev-absent">
            {absent.elsewhere.as_ref().map(|e| view! {
                <p data-testid="map-dev-elsewhere"><b>"Seen on another network"</b>
                    <span title="Not the Dante network: dcontroller does not control it there.">{format!(" · {} on {}", e.address, e.interface)}</span></p>
            })}
            <p><b>"Not on the network"</b>{format!(" · last seen {}", map::ago_text(absent.ago_s))}
                <span class="muted">{format!(" ({})", pages::time_text(absent.last_seen as i64))}</span></p>
            <p class="muted small" title="Its lines are the subscriptions it had when last seen, not measured.">{format!("{what} · last record")}</p>
            <button class="act" data-testid="map-forget" on:click=forget>{format!("Forget {}", absent.device.name)}</button>
            <span class="muted small" data-testid="map-forget-note">{move || note.get()}</span>
        </div>
    }
}

/// A video node's action (#182): the way to leave it out of the Map when it is no part of the editing rig (explicit, confirmed,
/// logged).
#[component]
fn VideoNodeCard(name: String) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let node = StoredValue::new(name.clone());
    let note = RwSignal::new(String::new());
    let leave = move |_| {
        let node = node.get_value();
        let ask = format!(
            "Leave {node} out of the Map? Its box, its lines and its warnings go; it is still read. \"Put back\" on the Video view brings it back."
        );
        if !window().confirm_with_message(&ask).unwrap_or(false) {
            return;
        }
        spawn_local(async move {
            match send_leave_out(&node, true).await {
                Ok(()) => {
                    note.set(format!("{node} left out of the Map"));
                    load_links(m);
                    let _ = window().location().set_hash(m.view.get_untracked().hash());
                }
                Err(e) => note.set(format!("Not left out: {e}")),
            }
        });
    };
    view! {
        <div data-testid="map-video-node">
            <button class="act" data-testid="map-leave-out" on:click=leave
                title="Reported by camera-box. A camera with another role than the editing rig can leave the Map.">{format!("Leave {name} out of the Map")}</button>
            <span class="muted small" data-testid="map-leave-out-note">{move || note.get()}</span>
        </div>
    }
}

/// A device's place on the Map (#122): named here, stored on the box and
/// logged with the changes. Devices of one place stand in one area.
#[component]
fn PlaceEdit(
    device: String,
    /// Names the box in the field's label: a box that stands under another
    /// moves that one's place (#213).
    #[prop(optional)]
    named: bool,
    /// Where it stands while it has no place of its own (#260: a machine
    /// takes its first part's): what the field shows then. Empty: nowhere.
    #[prop(optional)]
    standing: String,
    /// The whole rig: a machine's place may be kept under a part's name.
    all: Memo<map::Graph>,
) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    // The field's ids: one per device, so two fields can share a page.
    let slug: String = device
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let (input_id, list_id) = (format!("place-of-{slug}"), format!("places-for-{slug}"));
    let label = if named {
        format!("Place of {device} on the Map")
    } else {
        "Place on the Map".to_owned()
    };
    let dev = StoredValue::new(device);
    let standing = StoredValue::new(standing);
    let text = Memo::new(move |_| {
        let d = dev.get_value();
        match m.place_draft.get() {
            Some((of, t)) if of == d => t,
            _ => m.places.with(|p| {
                p.as_ref()
                    .and_then(|p| p.places.iter().find(|x| x.device == d))
                    .map(|x| x.place.clone())
                    .unwrap_or_else(|| standing.get_value())
            }),
        }
    });
    let save = move |_| {
        let req = dcontroller_api::Place {
            device: dev.get_value(),
            place: text.get_untracked().trim().to_owned(),
            before: None,
        };
        spawn_local(async move {
            let said = if req.place.is_empty() {
                format!("{}: no place", req.device)
            } else {
                format!("{}: in {}", req.device, req.place)
            };
            match put_place(all, req).await {
                Ok(p) => {
                    m.places.set(Some(p));
                    m.place_draft.set(None);
                    m.place_note.set(said);
                }
                Err(e) => m.place_note.set(e),
            }
        });
    };
    let names = move || {
        m.places.with(|p| {
            p.as_ref().map(|p| {
                p.names
                    .iter()
                    .map(|n| view! { <option value=n.clone()></option> })
                    .collect_view()
            })
        })
    };
    view! {
        <div class="place" data-testid="place-edit" data-device=dev.get_value()>
            <label for=input_id.clone()>{label}</label>
            <input id=input_id list=list_id.clone() data-testid="place-input" maxlength="40"
                placeholder="Stage, FOH 1 … (empty: none)"
                prop:value=move || text.get()
                on:input=move |ev| m.place_draft.set(Some((dev.get_value(), event_target_value(&ev))))/>
            <datalist id=list_id data-testid="place-names">{names}</datalist>
            <button class="act" data-testid="place-save" on:click=save>"Set place"</button>
            <span class="muted small" data-testid="place-note">{move || m.place_note.get()}</span>
        </div>
    }
}

/// The name a drag of the chosen box moves, whether it is another's, and
/// the place that name stands in now.
pub(super) type Place = (String, bool, String);

/// The chosen box's [`Place`] in the view shown (#213: a box standing under
/// another moves that one; #260: a machine with no place of its own stands
/// in a part's). A leg that ends at a box of its own: that box's.
pub(super) fn place_of(graph: Memo<map::Graph>, shown: Memo<Option<map::Sel>>) -> Option<Place> {
    graph.with(|g| {
        let sel = shown.get()?;
        let i = match &sel {
            map::Sel::Leg { .. } => map::edge_of(g, &sel)
                .map(|e| e.to)
                .filter(|&i| matches!(g.nodes[i].kind, map::NodeKind::Leg | map::NodeKind::Screen)),
            _ => map::chosen_box(g, Some(&sel)),
        }?;
        let owner = map::drag_owner(g, i).to_owned();
        let other = owner != g.nodes[i].name;
        let standing = map::place_of(g, i).unwrap_or_default().to_owned();
        Some((owner, other, standing))
    })
}

/// The display leg `id` of `service` ends at (#385), by its box's name.
fn screen_of(all: Memo<map::Graph>, service: &str, id: &str) -> Option<String> {
    let sel = map::Sel::Leg {
        service: service.to_owned(),
        id: id.to_owned(),
    };
    all.with(|g| {
        let n = &g.nodes[map::edge_of(g, &sel)?.to];
        (n.kind == map::NodeKind::Screen).then(|| n.name.clone())
    })
}

/// The video node that is the chosen service's program (#259: an OBS box's
/// service is its node's part, and the node is what stands in a machine).
pub(super) fn node_of_service(
    graph: Memo<map::Graph>,
    shown: Memo<Option<map::Sel>>,
) -> Option<String> {
    let Some(map::Sel::Service { id }) = shown.get() else {
        return None;
    };
    graph.with(|g| {
        let n = &g.nodes[map::service_node_of(g, &id)?];
        n.program.as_ref().map(|_| n.name.clone())
    })
}

/// What the actions read of the drawing and of the lines' figures, which
/// change with every read. Read there, every read made the actions anew: a
/// button replaced between its press and its release took no click
/// (`resend.spec.ts` on a busy machine).
#[derive(Clone, Default, PartialEq)]
pub(super) struct Drawn {
    /// A Dante line's receiver answers for its resend link (#219).
    resend: bool,
    /// A video line's two ends.
    ends: Option<(String, String)>,
    /// It is a video node with a box of its own.
    video_box: bool,
    /// The rig service that is the same program (#259, an OBS box's).
    program: Option<String>,
    /// The sources of its resend links that are on though it has no line
    /// from them now (#219): switched off here, the only place left for them
    /// (an automatic link goes with its flow).
    orphans: Vec<String>,
    card: Card,
}

/// What a device's card and actions show of it: without what changes by
/// itself (when it was read, its clock's frequency, which its row reads
/// itself, how many seconds ago an absent one was heard).
#[derive(Clone, Default, PartialEq)]
struct Card {
    found: Option<dcontroller_api::Device>,
    /// Not on the network: its last record, if this server listed it before
    /// (#122).
    absent: Option<dcontroller_api::Absent>,
    /// Renamed outside dcontroller, receivers left on the old name (#217):
    /// on the card of either name.
    renamed: Option<dcontroller_api::Renamed>,
    /// Two or more devices answer under this name (#169).
    twins: Option<dcontroller_api::SameName>,
}

impl Card {
    fn of(d: &dcontroller_api::Devices, name: &str) -> Self {
        let mut found = d
            .devices
            .iter()
            .find(|v| hist::same_name(&v.name, name))
            .cloned();
        if let Some(f) = &mut found {
            f.read_at = None;
            if let Some(c) = &mut f.clock {
                c.frequency_ppb = 0;
            }
        }
        let mut absent = d
            .absent
            .iter()
            .find(|v| hist::same_name(&v.device.name, name))
            .filter(|_| found.is_none())
            .cloned();
        if let Some(a) = &mut absent {
            a.ago_s = map::ago_step(a.ago_s);
        }
        Self {
            found,
            absent,
            renamed: crate::renamed::of(d, name).cloned(),
            twins: crate::samename::of(d, name).cloned(),
        }
    }
}

/// [`Drawn`] of what is chosen.
pub(super) fn drawn_of(
    all: Memo<map::Graph>,
    m: super::MapCtl,
    ctl: super::Ctl,
    shown: Memo<Option<map::Sel>>,
) -> Drawn {
    let name = match shown.get() {
        Some(map::Sel::Device { name }) => name,
        Some(map::Sel::Link { from, to }) => {
            let resend = m.links.with(|l| {
                crate::resend::switchable(l.as_ref().and_then(|r| r.as_ref().ok()), &from, &to)
            });
            return Drawn {
                resend,
                ..Drawn::default()
            };
        }
        Some(map::Sel::Video { id }) => {
            return Drawn {
                ends: super::rows::video_of(m, &id)
                    .map(|c| (map::video_from(&c).to_owned(), c.sink)),
                ..Drawn::default()
            };
        }
        _ => return Drawn::default(),
    };
    let card = ctl.devices.with(|x| match x {
        Some(Ok(d)) => Card::of(d, &name),
        _ => Card::default(),
    });
    all.with(|g| {
        let node = map::video_node_of(g, &name).map(|i| &g.nodes[i]);
        let orphans = m.links.with(|l| {
            let l = l.as_ref().and_then(|r| r.as_ref().ok());
            crate::resend::device_of(l, &name)?;
            let on = l?.resend.iter().filter(|x| {
                let line = map::Sel::Link {
                    from: x.from.clone(),
                    to: name.clone(),
                };
                x.on && !x.automatic
                    && x.to.eq_ignore_ascii_case(&name)
                    && map::edge_of(g, &line).is_none()
            });
            Some(on.map(|x| x.from.clone()).collect())
        });
        Drawn {
            resend: false,
            ends: None,
            video_box: node.is_some(),
            program: node.and_then(|n| n.program.as_ref()).map(|p| p.id.clone()),
            orphans: orphans.unwrap_or_default(),
            card,
        }
    })
}

/// The actions for what is shown.
pub(super) fn actions(d: Detail) -> AnyView {
    let Some(sel) = d.shown.get() else {
        return ().into_any();
    };
    let dev = |name: &str| {
        map::Sel::Device {
            name: name.to_owned(),
        }
        .hash()
    };
    let place = d.place.get().map(|(name, other, standing)| {
        view! { <PlaceEdit device=name named=other standing=standing all=d.all/> }
    });
    match sel {
        map::Sel::Link { from, to } => {
            let changes = format!("#changes/{}", map::encode(&to));
            // Its resend switch (#219): only when the receiver answers and
            // the switch does something.
            let switch = d.drawn.get().resend.then(|| view! { <crate::resend::Switch from=from.clone() to=to.clone()/> });
            view! {
                {switch}
                <a class="act" href=dev(&to) data-testid="map-act-latency">{format!("Change the latency of {to}")}</a>
                <a class="act" href=dev(&to) data-testid="map-act-to">{format!("Device {to}")}</a>
                <a class="act" href=dev(&from) data-testid="map-act-from">{format!("Device {from}")}</a>
                <a class="act" href="#routing" data-testid="map-act-routing">"Open in Routing"</a>
                <a class="act" href=changes data-testid="map-changes">{format!("Changes of {to}")}</a>
            }
            .into_any()
        }
        map::Sel::Bridge { device, .. } => view! {
            <a class="act" href=dev(&device) data-testid="map-act-device">{format!("Device {device}")}</a>
        }
        .into_any(),
        map::Sel::Video { .. } => d
            .drawn
            .get()
            .ends
            .map(|(a, b)| {
                view! {
                    <a class="act" href=dev(&a) data-testid="map-act-from">{format!("Device {a}")}</a>
                    <a class="act" href=dev(&b) data-testid="map-act-to">{format!("Device {b}")}</a>
                }
            })
            .into_any(),
        map::Sel::Asio { device } => view! {
            <a class="act" href=dev(&device) data-testid="map-act-device">{format!("Device {device}")}</a>
            {place}
        }
        .into_any(),
        // A tally service's lights (#246) are its actions: each light's
        // number is set here, not under the closed details.
        map::Sel::Service { id } => {
            let node = d.node.get();
            let part = node.clone().unwrap_or_else(|| id.clone());
            // One that carries no signal stands only while in trouble,
            // whatever is set: nothing to set (#385).
            let service = id.clone();
            let helper = Memo::new(move |_| {
                d.all.with(|g| {
                    map::service_node_of(g, &service)
                        .is_some_and(|i| map::helper(g.nodes[i].app.as_deref()))
                })
            });
            let show = part.clone();
            view! {
                {node.map(|n| view! { <a class="act" href=dev(&n) data-testid="map-act-device">{format!("Device {n}")}</a> })}
                {place}
                <crate::machine::JoinEdit part=part all=d.all/>
                {move || (!helper.get()).then(|| view! { <crate::mapshow::ShowEdit device=show.clone()/> })}
                <crate::tally::Lights id=id.clone()/>
                <crate::svcpanel::Settings id=id/>
            }
            .into_any()
        }
        // A machine (#260): its place (the name a drag of it moves) and
        // its name.
        map::Sel::Machine { name } => view! {
            {place}
            <crate::machine::NameEdit name=name.clone() all=d.all/>
            <crate::mapshow::ShowEdit device=dcontroller_api::machine_key(&name)/>
            // Its services, each switched on or off here (#260 step 3).
            <crate::svcswitch::Switches machine=name all=d.all/>
        }
        .into_any(),
        map::Sel::Leg { service, id } => view! {
            <a class="act" href=map::Sel::Service { id: service.clone() }.hash() data-testid="map-act-service">"Its service and settings"</a>
            // A display is a device of its own (#385): when it is drawn.
            {screen_of(d.all, &service, &id).map(|name| view! { <crate::mapshow::ShowEdit device=name/> })}
            {place}
        }
        .into_any(),
        map::Sel::Device { name } => device(d, &name, place.into_any()),
    }
}

/// A device's, an absent device's or a video node's actions: its place,
/// its card (settings, rename), or the way to forget it or leave it out.
fn device(d: Detail, name: &str, place: AnyView) -> AnyView {
    let Drawn {
        video_box,
        program,
        orphans,
        card:
            Card {
                found,
                absent,
                renamed,
                twins,
            },
        ..
    } = d.drawn.get();
    let changes = format!("#changes/{}", map::encode(name));
    // Its addressing (#224) and port mode (#268): set, and the reboot that
    // applies them.
    let net = found
        .as_ref()
        .and_then(|v| {
            v.network
                .clone()
                .filter(|n| !n.is_empty())
                .map(|n| (v.name.clone(), n, v.port_mode))
        })
        .map(|(device, ports, modes)| {
            let pending = crate::netcfg::waits(&ports, modes.as_ref());
            let set_ports = modes.map(|m| {
                view! { <crate::netcfg::SetPorts device=device.clone() modes=m/> }
            });
            view! {
                <crate::netcfg::SetIp device=device.clone() ports=ports.clone()/>
                {set_ports}
                {pending.then(|| view! { <crate::netcfg::RebootButton device=device ports=ports modes=modes/> })}
            }
        });
    // Its preferred leader setting (#334), when it has one.
    let leader = found
        .as_ref()
        .and_then(|v| {
            let c = v.clock.as_ref()?;
            Some((v.name.clone(), c.id.clone(), c.preferred?))
        })
        .map(|(device, clock, on)| {
            view! { <crate::netcfg::SetLeader device=device clock=clock on=on/> }
        });
    let body = match (found, absent) {
        (Some(dev), _) => view! {
            <div class="device map-device" data-testid="map-device-body"><DeviceBody dev=dev/></div>
        }
        .into_any(),
        (None, Some(a)) => view! { <AbsentDevice absent=a/> }.into_any(),
        // A video node (#182): the way off the Map.
        (None, None) if video_box => view! { <VideoNodeCard name=name.to_owned()/> }.into_any(),
        // The old name of a renamed device: its card says where it went.
        (None, None) if renamed.is_some() => ().into_any(),
        (None, None) => view! {
            <p class="muted" data-testid="map-dev-absent">"Not on the network: never seen."</p>
        }
        .into_any(),
    };
    let name = name.to_owned();
    view! {
        {twins.map(|s| view! {
            <p class="alarm" data-testid="map-dev-same-name">
                {format!("Same name: {}. This card may mix what each of them says.", crate::samename::one(&s))}
                <span class="alarm-note">{crate::samename::BLIND}</span>
            </p>
        })}
        {renamed.map(|r| view! { <crate::renamed::Card r=r/> })}
        {crate::renamed::note(&name)}
        {(!video_box).then(|| view! { <a class="act" href=changes data-testid="map-changes">{format!("Changes of {name}")}</a> })}
        {net}
        {leader}
        <crate::netcfg::LeaderNote device=name.clone()/>
        {orphans.into_iter().map(|from| view! { <crate::resend::Switch from=from to=name.clone() named=true/> }).collect_view()}
        {program.map(|id| view! { <a class="act" href=map::Sel::Service { id }.hash() data-testid="map-act-service">"Its service and settings"</a> })}
        {place}
        // The machine it runs on (#260): a Dante device's, a video node's.
        <crate::machine::JoinEdit part=name.clone() all=d.all/>
        // When its box is drawn (#255): a Dante device's, listed or not, a
        // video node's.
        <crate::mapshow::ShowEdit device=name.clone()/>
        {body}
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::Card;
    use dcontroller_api::{Absent, Device, Devices};

    #[test]
    fn a_card_is_the_same_while_only_time_passes() {
        let dev = |name: &str| Device {
            name: name.into(),
            read_at: Some(100),
            clock: Some(dcontroller_api::Clock {
                frequency_ppb: -1200,
                ..dcontroller_api::Clock::default()
            }),
            ..Device::default()
        };
        let d = Devices {
            devices: vec![dev("desk")],
            absent: vec![Absent {
                device: dev("rack"),
                last_seen: 10,
                ago_s: 120,
                elsewhere: None,
            }],
            ..Devices::default()
        };
        let mut later = d.clone();
        later.devices[0].read_at = Some(103);
        later.devices[0].clock.as_mut().unwrap().frequency_ppb = -1199;
        later.absent[0].ago_s = 150;
        for name in ["desk", "rack"] {
            assert!(Card::of(&d, name) == Card::of(&later, name), "{name}");
        }
        assert!(Card::of(&d, "DESK").found.is_some());
        assert!(Card::of(&d, "rack").absent.is_some());
        // Said in hours, then in days.
        for (a, b) in [(7200, 7260), (3 * 86_400, 3 * 86_400 + 7200)] {
            let mut at = [d.clone(), d.clone()];
            at[0].absent[0].ago_s = a;
            at[1].absent[0].ago_s = b;
            assert!(Card::of(&at[0], "rack") == Card::of(&at[1], "rack"), "{a}");
        }
        // What it says changed: the next minute, the device itself.
        later.absent[0].ago_s = 180;
        later.devices[0].error = Some("no answer".into());
        for name in ["desk", "rack"] {
            assert!(Card::of(&d, name) != Card::of(&later, name), "{name}");
        }
    }
}
