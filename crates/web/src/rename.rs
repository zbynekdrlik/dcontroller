//! The rename dialog: an RX channel's label, sent as one confirmed
//! rename; a device's name or a TX channel's label, carried along (#164):
//! the dialog asks the server for the plan (read live), shows exactly what
//! changes (the subscriptions, the scenes, for a device the place and the
//! history), and runs it only on the operator's confirm. A TX label's
//! "Reset to default" is planned and carried the same way: the server
//! reads the default back after the reset (only the device knows it).

use dcontroller_api::{
    Carried, ChangeResult, ChannelPlan, ChannelRename, DeviceRename, Devices, HistoryKeys, Rename,
    RenamePlan, RenameReply, RenameResult, RenameTarget, SceneRefs, Source, chan,
};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::matrix::affected;
use crate::{Ctl, fetch_devices};

mod channel;

/// What "Reset to default" of a TX label does to its subscriptions.
const RESET_HOVER: &str = "Reads every receiver now and lists what the reset changes: they follow the device's default label";

/// The receivers on a TX label's new name already.
const JOINING_HOVER: &str = "Subscribed to the new label already: they hear this channel once it is renamed; nothing is sent to them";

/// What a carried rename that runs is waiting for (the server's
/// `carry::WAITS`).
const RENAMING_HOVER: &str = "Reads the receivers back until the ones that were connected are connected again: up to a minute, and a little longer when it puts the old name back";

/// A rename the user asked for, waiting in the rename dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct RenameAsk {
    device: String,
    target: RenameTarget,
    current: String,
    /// The subscriptions that name the TX channel.
    affected: Vec<String>,
}

impl RenameAsk {
    /// A rename of TX channel `channel` (`label`) of `device`.
    pub fn tx(d: &Devices, device: &str, channel: u16, label: &str) -> Self {
        RenameAsk {
            device: device.to_owned(),
            target: RenameTarget::Tx(channel),
            current: label.to_owned(),
            affected: affected(d, device, label),
        }
    }

    pub fn rx(device: &str, channel: u16, label: &str) -> Self {
        RenameAsk {
            device: device.to_owned(),
            target: RenameTarget::Rx(channel),
            current: label.to_owned(),
            affected: Vec::new(),
        }
    }

    /// A device rename: what it carries along is the server's plan.
    pub fn device(device: &str) -> Self {
        RenameAsk {
            device: device.to_owned(),
            target: RenameTarget::Device,
            current: device.to_owned(),
            affected: Vec::new(),
        }
    }

    fn title(&self) -> String {
        match self.target {
            RenameTarget::Tx(c) => format!(
                "Rename TX channel {c} \u{201c}{}\u{201d} of {}",
                self.current, self.device
            ),
            RenameTarget::Rx(c) => format!(
                "Rename RX channel {c} \u{201c}{}\u{201d} of {}",
                self.current, self.device
            ),
            RenameTarget::Device => format!("Rename device {}", self.device),
        }
    }
}

/// A carried subscription's state when it is not connected: ` (pending
/// now)`; nothing when connected or not said.
fn state_now(r: &Carried) -> String {
    match r.state.as_deref() {
        Some("connected") | None => String::new(),
        Some(s) => format!(" ({s} now)"),
    }
}

/// Each carried subscription as the dialog lists it: the receiver's
/// channel and the source it will have (`rx 6 · Mic ← new 2 · Mic`).
pub fn plan_rows(ix: &chan::Index, p: &RenamePlan) -> Vec<String> {
    p.subscriptions
        .iter()
        .map(|r| {
            let channel = ix.source_channel(&Source {
                channel: r.channel.clone(),
                device: p.device.clone(),
            });
            format!(
                "{} \u{2190} {} {channel}{}",
                chan::on(&r.rx_device, r.rx_channel, &r.rx_label),
                p.name,
                state_now(r)
            )
        })
        .collect()
}

/// Scenes and their rows: `mixed (4), live (1)`, or `none`.
fn refs_text(scenes: &[SceneRefs]) -> String {
    if scenes.is_empty() {
        return "none".into();
    }
    scenes
        .iter()
        .map(|s| format!("{} ({})", s.name, s.refs))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The scenes that name the device: `mixed (4), live (1)`, or `none`.
pub fn scenes_text(p: &RenamePlan) -> String {
    refs_text(&p.scenes)
}

/// The history kept under the name: `latency as receiver · 12 flow
/// record(s) · last record anew · 3 view(s)`, or `none`.
pub fn history_text(h: &HistoryKeys) -> String {
    let mut parts = Vec::new();
    if h.receiver {
        parts.push("latency as receiver".to_owned());
    }
    if h.flows > 0 {
        parts.push(format!("{} flow record(s)", h.flows));
    }
    if h.known {
        // Dropped and written again under the new name at the next listing.
        parts.push("last record anew".to_owned());
    }
    if h.uses > 0 {
        parts.push(format!("{} view(s)", h.uses));
    }
    if parts.is_empty() {
        "none".into()
    } else {
        parts.join(" \u{b7} ")
    }
}

/// A run's answer as the result line says it.
pub fn outcome(p: &RenamePlan, r: Result<RenameReply<RenameResult>, String>) -> ChangeResult {
    outcome_with(r, "device", |res| {
        format!(
            "{} is {} now: {} subscription(s) read back, scenes {}, place {}",
            p.device,
            res.name,
            res.rows.len(),
            scenes_text(p),
            p.place.as_deref().unwrap_or("none")
        )
    })
}

/// A carried run's answer as the result line says it: `done` when it ran
/// through; else the step it stopped at and what was put back of the
/// renamed `what` (`device`, `label`).
fn outcome_with(
    r: Result<RenameReply<RenameResult>, String>,
    what: &str,
    done: impl FnOnce(&RenameResult) -> String,
) -> ChangeResult {
    let line = |ok: bool, message: String| ChangeResult {
        ok,
        message,
        channel: None,
    };
    let res = match r.and_then(crate::scenes::reply) {
        Ok(res) => res,
        Err(m) => return line(false, m),
    };
    // The inputs somebody re-patched during the run, left as they are.
    let left: String = res
        .steps
        .iter()
        .filter(|s| s.what == "left")
        .map(|s| format!("; {}", s.message))
        .collect();
    if res.ok {
        return line(true, done(&res) + &left);
    }
    let failed = res.steps.iter().find(|s| !s.ok).map_or_else(
        || "stopped".to_owned(),
        |s| format!("stopped at {}: {}", s.what, s.message),
    );
    let restore = || res.steps.iter().filter(|s| s.what.starts_with("restore"));
    let failed_restore = || {
        restore()
            .filter(|s| !s.ok)
            .map(|s| s.message.clone())
            .collect::<Vec<_>>()
    };
    let back = if !res.restored {
        String::new()
    } else if res.kept_new {
        // The rename back failed: the receivers and the stored names went
        // on to the new name. Its failed steps, then where the stored names
        // and the receivers are.
        let mut said: Vec<String> = restore()
            .filter(|s| !s.ok && s.what != "restore read back" && s.what != "restore store")
            .map(|s| s.message.clone())
            .collect();
        said.extend(
            restore()
                .filter(|s| s.what == "restore store" || s.what == "restore read back")
                .map(|s| s.message.clone()),
        );
        format!(
            "; not put back, the {what} stays {}: {}",
            res.name,
            said.join("; ")
        )
    } else if restore().all(|s| s.ok) {
        format!("; put back, the {what} is {}", res.name)
    } else {
        format!(
            "; put back only in part, the {what} is {}: {}",
            res.name,
            failed_restore().join("; ")
        )
    };
    line(false, failed + &back + &left)
}

async fn send_rename(req: &Rename) -> Result<ChangeResult, String> {
    let res = gloo_net::http::Request::post("/api/rename")
        .json(req)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        return Err(format!("server answered {}", res.status()));
    }
    res.json::<ChangeResult>().await.map_err(|e| e.to_string())
}

/// The Map's address of a device's card after a rename: the new name's
/// when the card of the old one is open.
fn follow(old: &str, new: &str) {
    let open = crate::map::Sel::Device {
        name: old.to_owned(),
    }
    .hash();
    let w = window();
    if w.location().hash().unwrap_or_default() == open {
        let to = crate::map::Sel::Device {
            name: new.to_owned(),
        }
        .hash();
        if let Err(e) = w.location().set_hash(&to) {
            leptos::logging::log!("rename: the card's address not moved: {e:?}");
        }
    }
}

#[component]
pub fn RenameDialog() -> impl IntoView {
    let ctl = expect_context::<Ctl>();
    let name = RwSignal::new(String::new());
    let plan: RwSignal<Option<RenamePlan>> = RwSignal::new(None);
    let tx_plan: RwSignal<Option<ChannelPlan>> = RwSignal::new(None);
    // A new ask fills the input with the current name.
    Effect::new(move |_| {
        if let Some(a) = ctl.renaming.get() {
            name.set(a.current.clone());
            plan.set(None);
            tx_plan.set(None);
        }
    });
    let close = move || {
        ctl.renaming.set(None);
        plan.set(None);
        tx_plan.set(None);
    };
    let back = move || {
        plan.set(None);
        tx_plan.set(None);
    };
    let send = move |new: Option<String>| {
        let Some(a) = ctl.renaming.get_untracked() else {
            return;
        };
        ctl.busy.set(true);
        spawn_local(async move {
            let req = Rename {
                device: a.device.clone(),
                target: a.target,
                name: new,
            };
            let r = send_rename(&req).await.unwrap_or_else(|e| ChangeResult {
                ok: false,
                message: e,
                channel: None,
            });
            ctl.result.set(Some(r));
            ctl.devices.set(Some(fetch_devices().await));
            ctl.busy.set(false);
            close();
        });
    };
    let refused = move |m: String| {
        ctl.result.set(Some(ChangeResult {
            ok: false,
            message: m,
            channel: None,
        }));
    };
    // `reset`: a TX label back to the device's default, carried (#164).
    let ask_plan = move |reset: bool| {
        let Some(a) = ctl.renaming.get_untracked() else {
            return;
        };
        let new = if reset {
            String::new()
        } else {
            name.get_untracked().trim().to_owned()
        };
        ctl.busy.set(true);
        spawn_local(async move {
            if let RenameTarget::Tx(channel) = a.target {
                let req = ChannelRename {
                    device: a.device.clone(),
                    channel,
                    name: new,
                    was: None,
                    reset,
                    elsewhere: false,
                };
                match crate::scenes::post_json::<_, RenameReply<ChannelPlan>>(
                    "/api/rename/channel/plan",
                    &req,
                )
                .await
                .and_then(crate::scenes::reply)
                {
                    Ok(p) => tx_plan.set(Some(p)),
                    Err(m) => refused(m),
                }
            } else {
                let req = DeviceRename {
                    device: a.device.clone(),
                    name: new,
                };
                match crate::scenes::post_json::<_, RenameReply<RenamePlan>>(
                    "/api/rename/device/plan",
                    &req,
                )
                .await
                .and_then(crate::scenes::reply)
                {
                    Ok(p) => plan.set(Some(p)),
                    Err(m) => refused(m),
                }
            }
            ctl.busy.set(false);
        });
    };
    let run = move || {
        let Some(p) = plan.get_untracked() else {
            return;
        };
        ctl.busy.set(true);
        spawn_local(async move {
            let r =
                crate::scenes::post_json::<_, RenameReply<RenameResult>>("/api/rename/device", &p)
                    .await;
            // The card follows the new name: done, or kept by a failed run
            // (never a name that only was the last one read).
            let follows = r
                .as_ref()
                .ok()
                .and_then(|x| x.value.as_ref())
                .is_some_and(|v| v.ok || v.kept_new);
            let line = outcome(&p, r);
            if follows {
                follow(&p.device, &p.name);
            }
            ctl.result.set(Some(line));
            ctl.devices.set(Some(fetch_devices().await));
            ctl.busy.set(false);
            close();
        });
    };
    let run_tx = move || {
        let Some(p) = tx_plan.get_untracked() else {
            return;
        };
        ctl.busy.set(true);
        spawn_local(async move {
            let r =
                crate::scenes::post_json::<_, RenameReply<RenameResult>>("/api/rename/channel", &p)
                    .await;
            ctl.result.set(Some(channel::outcome(&p, r)));
            ctl.devices.set(Some(fetch_devices().await));
            ctl.busy.set(false);
            close();
        });
    };
    move || {
        ctl.renaming.get().map(|a| {
            let busy = ctl.busy.get();
            let device = matches!(a.target, RenameTarget::Device);
            // A device's name and a TX label are carried: Next asks the plan.
            let carried = !matches!(a.target, RenameTarget::Rx(_));
            if let (true, Some(p)) = (device, plan.get()) {
                return plan_view(&p, busy, close, back, run).into_any();
            }
            if let Some(p) = tx_plan.get() {
                return channel_plan_view(&p, busy, close, back, run_tx).into_any();
            }
            let warn = (!a.affected.is_empty()).then(|| {
                view! {
                    <p class="warn" data-testid="rename-affected">
                        {format!(
                            "{} subscription(s) on this label: {}",
                            a.affected.len(),
                            a.affected.join(", ")
                        )}
                    </p>
                }
            });
            let current = a.current.clone();
            view! {
                <div class="modal-back">
                    <div class="modal" role="dialog" data-testid="rename-dialog">
                        <p data-testid="rename-title">{a.title()}</p>
                        <input data-testid="rename-input" maxlength="31" prop:value=move || name.get()
                            on:input=move |ev| name.set(event_target_value(&ev)) />
                        {warn}
                        <div class="buttons">
                            <button data-testid="rename-cancel" disabled=busy
                                on:click=move |_| close()>"Cancel"</button>
                            {(!device).then(|| view! {
                                // A TX label's reset is planned and carried
                                // (#164); an RX label's is a bare reset.
                                <button data-testid="rename-reset" disabled=busy
                                    title=carried.then_some(RESET_HOVER)
                                    on:click=move |_| if carried { ask_plan(true) } else { send(None) }>"Reset to default"</button>
                            })}
                            {if carried {
                                view! {
                                    <button class="primary" data-testid="rename-plan"
                                        title="Reads every receiver now and lists what the rename changes"
                                        disabled=move || busy || name.get().trim().is_empty() || name.get().trim() == current
                                        on:click=move |_| ask_plan(false)>
                                        {if busy { "Reading…" } else { "Next" }}
                                    </button>
                                }.into_any()
                            } else {
                                view! {
                                    <button class="primary" data-testid="rename-confirm"
                                        disabled=move || busy || name.get().trim().is_empty() || name.get() == current
                                        on:click=move |_| send(Some(name.get_untracked().trim().to_owned()))>
                                        {if busy { "Sending…" } else { "Rename" }}
                                    </button>
                                }.into_any()
                            }}
                        </div>
                    </div>
                </div>
            }
            .into_any()
        })
    }
}

/// The plan of a device rename, to confirm: every subscription it moves,
/// the receivers off the network it cannot, the scenes, the place and the
/// history.
fn plan_view(
    p: &RenamePlan,
    busy: bool,
    close: impl Fn() + Copy + 'static,
    back: impl Fn() + Copy + 'static,
    run: impl Fn() + Copy + 'static,
) -> impl IntoView {
    let ctl = expect_context::<Ctl>();
    let ix = ctl
        .devices
        .with_untracked(|d| chan::Index::of_maybe(d.as_ref().and_then(|d| d.as_ref().ok())));
    let table = vec![
        ("Scenes", "rename-plan-scenes", scenes_text(p)),
        (
            "Place",
            "rename-plan-place",
            p.place.clone().unwrap_or_else(|| "none".into()),
        ),
        (
            "Show on the Map",
            "rename-plan-show",
            p.show.words().to_owned(),
        ),
        (
            "Machine",
            "rename-plan-machine",
            p.machine.clone().unwrap_or_else(|| "none".into()),
        ),
        ("History", "rename-plan-history", history_text(&p.history)),
    ];
    let title = format!("Rename device {} to {}?", p.device, p.name);
    let shown = Shown {
        title,
        rows: plan_rows(&ix, p),
        off: p.not_carried.clone(),
        joining: None,
        table,
    };
    carry_view(shown, busy, close, back, run)
}

/// The plan of a TX channel's rename, to confirm: every subscription it
/// moves, the receivers off the network it cannot, the scenes' rows.
fn channel_plan_view(
    p: &ChannelPlan,
    busy: bool,
    close: impl Fn() + Copy + 'static,
    back: impl Fn() + Copy + 'static,
    run: impl Fn() + Copy + 'static,
) -> impl IntoView {
    let mut table = vec![("Scenes", "rename-plan-scenes", refs_text(&p.scenes))];
    if !p.joining_scenes.is_empty() {
        table.push((
            "Scenes on it already",
            "rename-plan-joining-scenes",
            refs_text(&p.joining_scenes),
        ));
    }
    let shown = Shown {
        title: channel::title(p),
        rows: channel::rows(p),
        off: p.not_carried.clone(),
        joining: Some((channel::joining_head(p), channel::joining_rows(p)))
            .filter(|(_, rows)| !rows.is_empty()),
        table,
    };
    carry_view(shown, busy, close, back, run)
}

/// What a carried rename's plan shows: its title, the subscriptions it
/// moves, the receivers off the network, and a table of what else moves
/// (head, testid, value).
struct Shown {
    title: String,
    rows: Vec<String>,
    off: Vec<String>,
    /// A TX label's receivers on the new label already: their head and rows.
    joining: Option<(String, Vec<String>)>,
    table: Vec<(&'static str, &'static str, String)>,
}

/// A carried rename's plan, to confirm (the device's and a TX channel's).
fn carry_view(
    shown: Shown,
    busy: bool,
    close: impl Fn() + Copy + 'static,
    back: impl Fn() + Copy + 'static,
    run: impl Fn() + Copy + 'static,
) -> impl IntoView {
    let Shown {
        title,
        rows,
        off,
        joining,
        table,
    } = shown;
    let joining = joining.map(|(head, rows)| {
        view! {
            <h4 title=JOINING_HOVER>{head}</h4>
            <ul class="plan" data-testid="rename-plan-joining">
                {rows.into_iter()
                    .map(|l| view! { <li data-testid="rename-plan-join">{l}</li> })
                    .collect_view()}
            </ul>
        }
    });
    let count = rows.len();
    let off = (!off.is_empty()).then(|| {
        view! {
            <p class="warn" data-testid="rename-plan-off"
                title="Not on the network now: they cannot be re-subscribed and come back unresolved">
                {format!("Off the network, not carried: {}", off.join(", "))}
            </p>
        }
    });
    let table = table
        .into_iter()
        .map(|(head, id, value)| view! { <tr><th>{head}</th><td data-testid=id>{value}</td></tr> })
        .collect_view();
    view! {
        <div class="modal-back">
            <div class="modal" role="dialog" data-testid="rename-dialog">
                <p data-testid="rename-title">{title}</p>
                <h4>{format!("Subscriptions ({count})")}</h4>
                <ul class="plan" data-testid="rename-plan-subs">
                    {if rows.is_empty() {
                        view! { <li>"none"</li> }.into_any()
                    } else {
                        rows.into_iter()
                            .map(|l| view! { <li data-testid="rename-plan-sub">{l}</li> })
                            .collect_view()
                            .into_any()
                    }}
                </ul>
                {joining}
                {off}
                <table class="settings" data-testid="rename-plan">{table}</table>
                <div class="buttons">
                    <button data-testid="rename-cancel" disabled=busy on:click=move |_| close()>"Cancel"</button>
                    <button data-testid="rename-back" disabled=busy
                        on:click=move |_| back()>"Back"</button>
                    <button class="primary" data-testid="rename-carry-confirm" disabled=busy
                        title=busy.then_some(RENAMING_HOVER)
                        on:click=move |_| run()>{if busy { "Renaming…" } else { "Rename" }}</button>
                </div>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::{ApplyRow, Carried, Channels, Device, RenameStep, SceneRefs, TxChannel};

    fn plan() -> RenamePlan {
        let row = |rx: &str, n: u16, label: &str, ch: &str, state: Option<&str>| Carried {
            rx_device: rx.into(),
            rx_channel: n,
            rx_label: label.into(),
            channel: ch.into(),
            state: state.map(Into::into),
        };
        RenamePlan {
            device: "mics".into(),
            name: "wireless-mics".into(),
            subscriptions: vec![
                row("band", 6, "Vocal mic", "Vocal mic", Some("connected")),
                row("iem", 3, "Vocal 02", "Hand mic", Some("pending")),
            ],
            scenes: vec![SceneRefs {
                name: "mixed".into(),
                refs: 4,
            }],
            place: Some("STAGE".into()),
            ..RenamePlan::default()
        }
    }

    fn ix() -> chan::Index {
        let tx = |n: u16, l: &str| TxChannel {
            channel: n,
            label: l.into(),
        };
        chan::Index::of(&Devices {
            devices: vec![Device {
                name: "mics".into(),
                channels: Some(Channels {
                    tx: vec![tx(1, "Hand mic"), tx(2, "Vocal mic")],
                    rx: vec![],
                }),
                ..Device::default()
            }],
            ..Devices::default()
        })
    }

    #[test]
    fn the_plan_lists_each_receiver_with_the_source_it_will_have() {
        assert_eq!(
            plan_rows(&ix(), &plan()),
            vec![
                "band 6 · Vocal mic ← wireless-mics 2 · Vocal mic".to_string(),
                "iem 3 · Vocal 02 ← wireless-mics 1 · Hand mic (pending now)".to_string(),
            ]
        );
        // A channel the index does not know keeps the `?`.
        assert_eq!(
            plan_rows(&chan::Index::default(), &plan())[0],
            "band 6 · Vocal mic ← wireless-mics ? · Vocal mic"
        );
        assert_eq!(scenes_text(&plan()), "mixed (4)");
        assert_eq!(scenes_text(&RenamePlan::default()), "none");
        assert_eq!(history_text(&HistoryKeys::default()), "none");
        assert_eq!(
            history_text(&HistoryKeys {
                receiver: true,
                flows: 12,
                known: true,
                uses: 3
            }),
            "latency as receiver · 12 flow record(s) · last record anew · 3 view(s)"
        );
    }

    #[test]
    fn a_runs_answer_reads_done_refused_or_put_back() {
        let reply = |ok: bool, message: &str, value: Option<RenameResult>| {
            Ok(RenameReply {
                ok,
                message: message.into(),
                value,
            })
        };
        let step = |what: &str, ok: bool, m: &str| RenameStep {
            what: what.into(),
            ok,
            message: m.into(),
        };
        let done = RenameResult {
            name: "wireless-mics".into(),
            ok: true,
            rows: vec![ApplyRow::default(), ApplyRow::default()],
            ..RenameResult::default()
        };
        let r = outcome(&plan(), reply(true, "", Some(done)));
        assert!(r.ok);
        assert_eq!(
            r.message,
            "mics is wireless-mics now: 2 subscription(s) read back, scenes mixed (4), place STAGE"
        );
        let r = outcome(
            &plan(),
            reply(
                false,
                "the scenes naming it changed since the plan: look at it again; nothing changed",
                None,
            ),
        );
        assert!(!r.ok);
        assert!(r.message.starts_with("the scenes naming it changed"));
        assert_eq!(
            outcome(&plan(), Err("server answered 500".into())).message,
            "server answered 500"
        );
        let back = RenameResult {
            name: "mics".into(),
            ok: false,
            restored: true,
            steps: vec![
                step("rename", true, "done"),
                step(
                    "subscription",
                    false,
                    "iem 3 · Vocal 02: device refused: busy",
                ),
                step("restore name", true, "done"),
                step("restore read back", true, "2 subscription(s) back at mics"),
            ],
            ..RenameResult::default()
        };
        let r = outcome(&plan(), reply(true, "", Some(back.clone())));
        assert!(!r.ok);
        assert_eq!(
            r.message,
            "stopped at subscription: iem 3 · Vocal 02: device refused: busy; put back, the device is mics"
        );
        let mut part = back;
        part.steps[3] = step(
            "restore read back",
            false,
            "not back at mics: iem 3 · Vocal 02 (Unresolved)",
        );
        assert!(outcome(&plan(), reply(true, "", Some(part)))
            .message
            .ends_with("; put back only in part, the device is mics: not back at mics: iem 3 · Vocal 02 (Unresolved)"));
        // The rename back failed: the receivers and the stored names went
        // on to the new name (the server's own step texts).
        let on = RenameResult {
            name: "wireless-mics".into(),
            ok: false,
            restored: true,
            kept_new: true,
            steps: vec![
                step("rename", true, "done"),
                step("read back", true, "2 subscription(s) at wireless-mics"),
                step("store", false, "the stored names did not move: disk full"),
                step("restore name", false, "device refused: no"),
                step(
                    "restore store",
                    false,
                    "place, scenes and history stay under mics: their move failed",
                ),
                step(
                    "restore read back",
                    true,
                    "2 subscription(s) at wireless-mics, the name was not put back",
                ),
            ],
            ..RenameResult::default()
        };
        assert_eq!(
            outcome(&plan(), reply(true, "", Some(on.clone()))).message,
            "stopped at store: the stored names did not move: disk full; not put back, the device stays wireless-mics: device refused: no; place, scenes and history stay under mics: their move failed; 2 subscription(s) at wireless-mics, the name was not put back"
        );
        // When their move went with it, the line says so too.
        let mut moved = on;
        moved.steps[2] = step(
            "subscription",
            false,
            "foh 1 · Hand 1: device refused: busy",
        );
        moved.steps[4] = step("restore store", true, "place STAGE; scenes mixed");
        assert_eq!(
            outcome(&plan(), reply(true, "", Some(moved))).message,
            "stopped at subscription: foh 1 · Hand 1: device refused: busy; not put back, the device stays wireless-mics: device refused: no; place STAGE; scenes mixed; 2 subscription(s) at wireless-mics, the name was not put back"
        );
        // Its name not read: no "stays", the server's own words (the result
        // its unit test produces, not a text built here).
        let unknown: RenameResult = serde_json::from_str(include_str!(
            "../../server/src/carry/fixtures/device-name-unread.json"
        ))
        .unwrap();
        let m = outcome(&plan(), reply(true, "", Some(unknown))).message;
        assert!(!m.contains("stays"), "{m}");
        assert_eq!(
            m,
            "stopped at store: the stored names did not move: disk full; put back only in part, the device is wireless-mics: device refused: no; name not read: the subscriptions are left as they are, the device was wireless-mics when last read"
        );
    }
}
