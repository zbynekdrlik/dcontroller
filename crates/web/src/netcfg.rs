//! A device's addressing on the Map panel (#224): its `what` line says per
//! interface how it takes its address ("10.77.7.104 · DHCP", or static with
//! its mask, gateway and DNS) and "reboot needed" while a configuration
//! waits for the next reboot. Two actions in the panel's actions part:
//! "Set IP…" opens the dialog (interface, DHCP or static: address, mask,
//! gateway, DNS) whose Set sends `POST /api/addressing`; dstack's own
//! refusal shows at the dialog. While a configuration is pending, "Reboot"
//! (confirmed, naming what it applies) sends `POST /api/reboot`; the server
//! follows the device's return and logs it. Nothing is sent without the
//! dialog's Set or the reboot's confirm. The dialog is mounted once, outside
//! the device poll, its draft in the [`NetCtl`] context.
//!
//! The port mode (#268): on a device that offers it (two interfaces, a mode
//! that reads), the `what` line says "Ports: redundant" or "Ports:
//! switched", then "after reboot: …" while the configured one differs;
//! "Set ports…" (confirmed, naming the device and the other mode) sends
//! `POST /api/ports`, and the same "Reboot" runs it.

use dcontroller_api::NetPort;
use dcontroller_api::netcfg::{
    Addressing, LeaderReply, NetReply, PortMode, PortModes, PortsReply, Reboot, SetAddressing,
    SetPortMode, port_name,
};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::{Ctl, fetch_devices};

/// The interfaces worth saying: one with an address, or with something
/// configured for it.
fn shown(ports: &[NetPort]) -> Vec<(u8, &NetPort)> {
    ports
        .iter()
        .enumerate()
        .filter(|(_, p)| (!p.ip.is_empty() && p.ip != "0.0.0.0") || p.configured.is_some())
        .map(|(i, p)| (u8::try_from(i).unwrap_or(1), p))
        .collect()
}

/// What an interface runs: `10.77.7.104 · DHCP`, or `static 10.77.9.230/23
/// · gw 10.77.8.1 · DNS 10.77.8.1`.
pub fn running(p: &NetPort) -> String {
    if p.static_ip {
        Addressing::Static {
            ip: p.ip.clone(),
            netmask: p.netmask.clone(),
            gateway: p.gateway.clone(),
            dns: p.dns.clone(),
        }
        .words()
    } else {
        format!("{} · DHCP", p.ip)
    }
}

/// The port mode in the `what` line: `Ports: redundant`, then `after
/// reboot: switched` while the configured one differs.
pub fn ports_words(m: &PortModes) -> String {
    let mut out = format!("Ports: {}", m.current.word());
    if m.reboot_needed {
        out.push_str(&format!(" · after reboot: {}", m.configured.word()));
    }
    out
}

/// The `what` line's part for a device's interfaces: one as it runs, two
/// each by its name (`primary 10.77.7.104 · DHCP, secondary static …`),
/// then its port mode ([`ports_words`]), then `reboot needed` while a
/// configuration or a port mode waits; `None` without a network read.
pub fn what(ports: &[NetPort], modes: Option<&PortModes>) -> Option<String> {
    let list = shown(ports);
    if list.is_empty() {
        return None;
    }
    let mut out = if list.len() == 1 && list[0].0 == 0 {
        running(list[0].1)
    } else {
        list.iter()
            .map(|(i, p)| format!("{} {}", port_name(*i), running(p)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if let Some(m) = modes {
        out.push_str(&format!(" · {}", ports_words(m)));
    }
    if waits(ports, modes) {
        out.push_str(" · reboot needed");
    }
    Some(out)
}

/// A configuration or a port mode waits for the device's reboot.
pub fn waits(ports: &[NetPort], modes: Option<&PortModes>) -> bool {
    ports.iter().any(|p| p.reboot_needed) || modes.is_some_and(|m| m.reboot_needed)
}

/// What a reboot applies: each pending interface's configuration, then a
/// pending port mode (`ports switched`).
pub fn pending(ports: &[NetPort], modes: Option<&PortModes>) -> Vec<String> {
    ports
        .iter()
        .enumerate()
        .filter(|(_, p)| p.reboot_needed)
        .filter_map(|(i, p)| {
            let c = p.configured.as_ref()?;
            Some(format!(
                "{} {}",
                port_name(u8::try_from(i).unwrap_or(1)),
                c.words()
            ))
        })
        .chain(
            modes
                .filter(|m| m.reboot_needed)
                .map(|m| format!("ports {}", m.configured.word())),
        )
        .collect()
}

/// The reboot's confirmation question.
pub fn reboot_question(device: &str, ports: &[NetPort], modes: Option<&PortModes>) -> String {
    format!(
        "Reboot {device}?\nIt applies: {}.\nIts audio stops until it is back.",
        pending(ports, modes).join("; ")
    )
}

/// The port-mode set's confirmation question: the device and the mode
/// asked, and that the device must reboot to run it, unless it runs it now
/// (a pending mode taken back).
pub fn ports_question(device: &str, mode: PortMode, current: PortMode) -> String {
    let reboot = if mode == current {
        ""
    } else {
        "\nThe device must reboot to run it."
    };
    format!("Set ports of {device} to {}?{reboot}", mode.word())
}

/// The dialog's fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub device: String,
    pub port: u8,
    pub fixed: bool,
    pub ip: String,
    pub netmask: String,
    pub gateway: String,
    pub dns: String,
}

impl Draft {
    /// The dialog for interface `port` of `device`, filled with what it
    /// runs now (a DHCP lease's figures as a start for a static address).
    pub fn of(device: &str, ports: &[NetPort], port: u8) -> Draft {
        let p = ports.get(usize::from(port)).cloned().unwrap_or_default();
        let none = |a: &str| {
            if a == "0.0.0.0" {
                String::new()
            } else {
                a.to_owned()
            }
        };
        Draft {
            device: device.to_owned(),
            port,
            fixed: p.static_ip,
            ip: none(&p.ip),
            netmask: none(&p.netmask),
            gateway: none(&p.gateway),
            dns: none(&p.dns),
        }
    }

    /// What the dialog's Set sends.
    pub fn request(&self) -> SetAddressing {
        let t = |s: &str| s.trim().to_owned();
        SetAddressing {
            device: self.device.clone(),
            port: self.port,
            addressing: if self.fixed {
                Addressing::Static {
                    ip: t(&self.ip),
                    netmask: t(&self.netmask),
                    gateway: t(&self.gateway),
                    dns: t(&self.dns),
                }
            } else {
                Addressing::Dhcp
            },
        }
    }

    /// A new gateway; the DNS server follows it while the two were one
    /// address (dstack's write is safe only with both the same, #224).
    pub fn set_gateway(&mut self, v: String) {
        if self.dns == self.gateway {
            self.dns = v.clone();
        }
        self.gateway = v;
    }

    /// What Set sends, in words: `primary → static 10.77.7.10/24 · …`.
    pub fn sends(&self) -> String {
        format!(
            "{} → {}",
            port_name(self.port),
            self.request().addressing.words()
        )
    }
}

/// A field's hover: why the DNS server is the gateway's address.
fn hover_of(id: &str) -> &'static str {
    match id {
        "netcfg-gateway" | "netcfg-dns" => SAME_ADDRESS_HOVER,
        _ => "",
    }
}

const SAME_ADDRESS_HOVER: &str = "The same address for both: dstack has not proven the order of the two in the write on a device yet, so the server refuses two that differ.";

/// The dialog and the reboot's state, kept past the panel's rebuilds: the
/// device's interfaces when the dialog opened, the draft, the last answer
/// (shown at the dialog), whether one runs, and the reboot's and the port
/// mode set's last answer per device.
#[derive(Clone, Copy)]
pub struct NetCtl {
    pub ports: RwSignal<Option<Vec<NetPort>>>,
    pub draft: RwSignal<Draft>,
    pub answer: RwSignal<Option<(String, bool)>>,
    pub busy: RwSignal<bool>,
    pub reboot_note: RwSignal<Option<(String, String, bool)>>,
    pub ports_note: RwSignal<Option<(String, String, bool)>>,
    pub leader_note: RwSignal<Option<(String, String, bool)>>,
}

impl NetCtl {
    pub fn new() -> NetCtl {
        NetCtl {
            ports: RwSignal::new(None),
            draft: RwSignal::new(Draft::default()),
            answer: RwSignal::new(None),
            busy: RwSignal::new(false),
            reboot_note: RwSignal::new(None),
            ports_note: RwSignal::new(None),
            leader_note: RwSignal::new(None),
        }
    }
}

/// A reply in words and whether it was taken. With no reply the server may
/// have done it all the same: Changes says.
fn said<T>(r: Result<dcontroller_api::SceneReply<T>, String>) -> (String, bool) {
    match r {
        Ok(r) => (r.message, r.ok),
        Err(e) => (
            format!("no answer: {e}. It may be done: see Changes"),
            false,
        ),
    }
}

/// The panel's "Set IP…" action of `device` (its interfaces `ports`).
#[component]
pub fn SetIp(device: String, ports: Vec<NetPort>) -> impl IntoView {
    let n = expect_context::<NetCtl>();
    let open = move |_| {
        n.draft.set(Draft::of(&device, &ports, 0));
        n.ports.set(Some(ports.clone()));
        n.answer.set(None);
    };
    view! {
        <button class="act" data-testid="map-set-ip" on:click=open
            title="Sets an interface's address on the device: DHCP or static. It takes effect at the device's reboot.">"Set IP…"</button>
    }
}

/// The panel's "Set ports…" of `device`, whose port mode is `modes`: it
/// offers the mode the device is not configured to.
#[component]
pub fn SetPorts(device: String, modes: PortModes) -> impl IntoView {
    let n = expect_context::<NetCtl>();
    let ctl = expect_context::<Ctl>();
    let name = StoredValue::new(device);
    let mode = modes.configured.other();
    let go = move |_| {
        if n.busy.get_untracked() {
            return;
        }
        let device = name.get_value();
        if !window()
            .confirm_with_message(&ports_question(&device, mode, modes.current))
            .unwrap_or(false)
        {
            return;
        }
        n.busy.set(true);
        spawn_local(async move {
            let r = crate::scenes::post_json::<_, PortsReply>(
                "/api/ports",
                &SetPortMode {
                    device: device.clone(),
                    mode,
                },
            )
            .await;
            let (text, ok) = said(r);
            n.ports_note.set(Some((device, text, ok)));
            ctl.devices.set(Some(fetch_devices().await));
            n.busy.set(false);
        });
    };
    let note = move || {
        n.ports_note
            .get()
            .filter(|(of, ..)| *of == name.get_value())
            .map(|(_, text, ok)| {
                view! { <span class=if ok { "muted small" } else { "bad small" } data-testid="map-ports-note">{text}</span> }
            })
    };
    view! {
        <button class="act" data-testid="map-set-ports" data-value=mode.word()
            prop:disabled=move || n.busy.get() on:click=go
            title="Sets the device's port mode: redundant (the secondary port is a network of its own) or switched (one more port of the primary's network). It runs after the device's reboot.">"Set ports…"</button>
        {note}
    }
}

/// The panel's "Preferred leader on…" / "off…" of `device`, whose setting
/// is `on` and whose clock id is `clock` (#334): it offers the other one.
#[component]
pub fn SetLeader(device: String, clock: String, on: bool) -> impl IntoView {
    let n = expect_context::<NetCtl>();
    let ctl = expect_context::<Ctl>();
    let name = StoredValue::new(device);
    let to = !on;
    let go = move |_| {
        if n.busy.get_untracked() {
            return;
        }
        let device = name.get_value();
        if !window()
            .confirm_with_message(&crate::clock::leader_question(&device, to))
            .unwrap_or(false)
        {
            return;
        }
        n.busy.set(true);
        let clock = clock.clone();
        spawn_local(async move {
            let ask = dcontroller_api::netcfg::SetLeader {
                device: device.clone(),
                clock: clock.clone(),
                on: to,
            };
            let r = crate::scenes::post_json::<_, LeaderReply>("/api/leader", &ask).await;
            let (text, ok) = said(r);
            n.leader_note.set(Some((device, text, ok)));
            ctl.devices.set(Some(fetch_devices().await));
            n.busy.set(false);
        });
    };
    view! {
        <button class="act" data-testid="map-set-leader" data-value=if to { "on" } else { "off" }
            prop:disabled=move || n.busy.get() on:click=go>
            {if to { "Preferred leader on…" } else { "Preferred leader off…" }}
        </button>
    }
}

/// What the last set of `device`'s preferred leader came to; it stays when
/// a read of its clock fails and the button goes.
#[component]
pub fn LeaderNote(device: String) -> impl IntoView {
    let n = expect_context::<NetCtl>();
    move || {
        n.leader_note
            .get()
            .filter(|(of, ..)| crate::hist::same_name(of, &device))
            .map(|(_, text, ok)| {
                view! { <span class=if ok { "muted small" } else { "bad small" } data-testid="map-leader-note">{text}</span> }
            })
    }
}

/// The panel's "Reboot" of `device`, while a configuration or a port mode
/// waits for it.
#[component]
pub fn RebootButton(
    device: String,
    ports: Vec<NetPort>,
    modes: Option<PortModes>,
) -> impl IntoView {
    let n = expect_context::<NetCtl>();
    let ctl = expect_context::<Ctl>();
    let name = StoredValue::new(device.clone());
    let go = move |_| {
        if n.busy.get_untracked() {
            return;
        }
        let device = name.get_value();
        if !window()
            .confirm_with_message(&reboot_question(&device, &ports, modes.as_ref()))
            .unwrap_or(false)
        {
            return;
        }
        n.busy.set(true);
        spawn_local(async move {
            let r = crate::scenes::post_json::<_, NetReply>(
                "/api/reboot",
                &Reboot {
                    device: device.clone(),
                },
            )
            .await;
            let (text, ok) = said(r);
            n.reboot_note.set(Some((device, text, ok)));
            ctl.devices.set(Some(fetch_devices().await));
            n.busy.set(false);
        });
    };
    let note = move || {
        n.reboot_note
            .get()
            .filter(|(of, ..)| *of == name.get_value())
            .map(|(_, text, ok)| {
                view! { <span class=if ok { "muted small" } else { "bad small" } data-testid="map-reboot-note">{text}</span> }
            })
    };
    view! {
        <button class="act" data-testid="map-reboot" prop:disabled=move || n.busy.get() on:click=go
            title="Restarts the device so it takes its new address or port mode; its audio stops until it is back.">"Reboot"</button>
        {note}
    }
}

/// The "Set IP…" dialog, mounted once. Built again only when it opens or
/// closes, its interface or its mode changes (memos): typing in a field
/// keeps its focus.
#[component]
pub fn Dialog() -> impl IntoView {
    let n = expect_context::<NetCtl>();
    let ctl = expect_context::<Ctl>();
    let close = move || {
        n.ports.set(None);
        n.answer.set(None);
    };
    let set = move |_| {
        if n.busy.get_untracked() {
            return;
        }
        let req = n.draft.get_untracked().request();
        n.busy.set(true);
        spawn_local(async move {
            let r = crate::scenes::post_json::<_, NetReply>("/api/addressing", &req).await;
            if let Ok(reply) = &r
                && let Some(ports) = &reply.value
            {
                n.ports.set(Some(ports.clone()));
            }
            n.answer.set(Some(said(r)));
            ctl.devices.set(Some(fetch_devices().await));
            n.busy.set(false);
        });
    };
    let port = Memo::new(move |_| n.draft.with(|d| d.port));
    let fixed = Memo::new(move |_| n.draft.with(|d| d.fixed));
    let open = Memo::new(move |_| n.ports.with(Option::is_some));
    move || {
        if !open.get() {
            return None;
        }
        let device = n.draft.with_untracked(|d| d.device.clone());
        let ports = n.ports.get_untracked().unwrap_or_default();
        // What the chosen interface runs: as read when the dialog opened,
        // then as a set read it back.
        let now = move || {
            let p = port.get();
            let runs = n.ports.with(|ps| {
                ps.as_ref()
                    .and_then(|ps| ps.get(usize::from(p)))
                    .map_or_else(|| "not read".to_owned(), running)
            });
            format!("{} now: {runs}", port_name(p))
        };
        let picker = (ports.len() > 1).then(|| {
            let device = device.clone();
            view! {
                <label for="netcfg-port">"Interface"</label>
                <select id="netcfg-port" data-testid="netcfg-port"
                    on:change=move |ev| {
                        let p = if event_target_value(&ev) == "1" { 1 } else { 0 };
                        let ports = n.ports.get_untracked().unwrap_or_default();
                        n.draft.set(Draft::of(&device, &ports, p));
                    }>
                    <option value="0" prop:selected=move || port.get() == 0>"primary"</option>
                    <option value="1" prop:selected=move || port.get() == 1>"secondary"</option>
                </select>
            }
        });
        let mode = move |want: bool, label: &'static str, value: &'static str| {
            view! {
                <button class=move || if fixed.get() == want { "seg on" } else { "seg" } data-testid="netcfg-mode" data-value=value
                    aria-pressed=move || if fixed.get() == want { "true" } else { "false" }
                    on:click=move |_| n.draft.update(|x| x.fixed = want)>{label}</button>
            }
        };
        let input = move |id: &'static str,
                          label: &'static str,
                          get: fn(&Draft) -> String,
                          put: fn(&mut Draft, String)| {
            view! {
                <label for=id title=hover_of(id)>{label}</label>
                <input id=id data-testid=id prop:value=move || n.draft.with(get)
                    on:input=move |ev| {
                        let v = event_target_value(&ev);
                        n.draft.update(|d| put(d, v));
                    }/>
            }
        };
        let fields = move || {
            fixed.get().then(|| {
                view! {
                    {input("netcfg-ip", "Address", |d| d.ip.clone(), |d, v| d.ip = v)}
                    {input("netcfg-mask", "Netmask", |d| d.netmask.clone(), |d, v| d.netmask = v)}
                    {input("netcfg-gateway", "Gateway (empty: none)", |d| d.gateway.clone(), Draft::set_gateway)}
                    {input("netcfg-dns", "DNS (empty: none)", |d| d.dns.clone(), |d, v| d.dns = v)}
                }
            })
        };
        let answer = move || {
            n.answer.get().map(|(text, ok)| {
                view! { <p class=if ok { "ok" } else { "warn" } data-testid="netcfg-note">{text}</p> }
            })
        };
        Some(view! {
            <div class="modal-back">
                <div class="modal" role="dialog" data-testid="netcfg-dialog">
                    <p data-testid="netcfg-title">{format!("Set IP of {device}")}</p>
                    <p class="muted small" data-testid="netcfg-now" title="What the interface runs now.">{now}</p>
                    {picker}
                    <div class="seg-group">{mode(false, "DHCP", "dhcp")}{mode(true, "Static", "static")}</div>
                    {fields}
                    <p class="muted small" data-testid="netcfg-sends"
                        title="Set writes this to the device; it takes effect at its reboot (the Reboot action).">{move || n.draft.with(Draft::sends)}</p>
                    {answer}
                    <div class="buttons">
                        <button data-testid="netcfg-cancel" prop:disabled=move || n.busy.get() on:click=move |_| close()>
                            {move || if n.answer.with(Option::is_some) { "Close" } else { "Cancel" }}
                        </button>
                        <button class="primary" data-testid="netcfg-set" prop:disabled=move || n.busy.get() on:click=set>
                            {move || if n.busy.get() { "Sending…" } else { "Set" }}
                        </button>
                    </div>
                </div>
            </div>
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(ip: &str, mask: &str, fixed: bool) -> NetPort {
        NetPort {
            link_mbit: 1000,
            ip: ip.into(),
            netmask: mask.into(),
            gateway: "10.77.7.1".into(),
            dns: "10.77.7.1".into(),
            static_ip: fixed,
            ..NetPort::default()
        }
    }

    fn fixed(ip: &str) -> Addressing {
        Addressing::Static {
            ip: ip.into(),
            netmask: "255.255.255.0".into(),
            gateway: "10.77.7.1".into(),
            dns: "10.77.7.1".into(),
        }
    }

    #[test]
    fn the_what_line_says_each_interfaces_addressing_and_a_pending_reboot() {
        let dhcp = port("10.77.7.104", "255.255.255.0", false);
        assert_eq!(
            what(std::slice::from_ref(&dhcp), None).as_deref(),
            Some("10.77.7.104 · DHCP")
        );
        let mut second = port("10.77.9.230", "255.255.254.0", true);
        second.gateway = "10.77.8.1".into();
        second.dns = "10.77.8.1".into();
        assert_eq!(
            what(&[dhcp.clone(), second.clone()], None).as_deref(),
            Some(
                "primary 10.77.7.104 · DHCP, secondary static 10.77.9.230/23 · gw 10.77.8.1 · DNS 10.77.8.1"
            )
        );
        // A secondary with no address and nothing configured is not said.
        let unplugged = NetPort {
            ip: "0.0.0.0".into(),
            ..NetPort::default()
        };
        assert_eq!(
            what(&[dhcp.clone(), unplugged], None).as_deref(),
            Some("10.77.7.104 · DHCP")
        );
        let pending = NetPort {
            configured: Some(fixed("10.77.7.10")),
            reboot_needed: true,
            ..dhcp.clone()
        };
        assert_eq!(
            what(std::slice::from_ref(&pending), None).as_deref(),
            Some("10.77.7.104 · DHCP · reboot needed")
        );
        assert_eq!(what(&[], None), None);
        assert_eq!(
            reboot_question("amp", &[pending], None),
            "Reboot amp?\nIt applies: primary static 10.77.7.10/24 · gw 10.77.7.1 · DNS 10.77.7.1.\nIts audio stops until it is back."
        );
    }

    #[test]
    fn the_what_line_says_the_port_mode_and_the_reboot_it_waits_for() {
        let dhcp = port("10.77.7.106", "255.255.255.0", false);
        let no_link = NetPort {
            ip: "172.31.17.18".into(),
            netmask: "255.255.0.0".into(),
            ..NetPort::default()
        };
        let rack = [dhcp.clone(), no_link];
        let now = PortModes::new(PortMode::Redundant, PortMode::Redundant);
        let line = what(&rack, Some(&now)).unwrap();
        assert!(line.ends_with(" · Ports: redundant"), "{line}");
        assert!(!line.contains("reboot"), "{line}");
        assert!(!waits(&rack, Some(&now)));
        let set = PortModes::new(PortMode::Redundant, PortMode::Switched);
        let line = what(&rack, Some(&set)).unwrap();
        assert!(
            line.ends_with(" · Ports: redundant · after reboot: switched · reboot needed"),
            "{line}"
        );
        assert!(waits(&rack, Some(&set)));
        let back = PortModes::new(PortMode::Switched, PortMode::Switched);
        assert_eq!(ports_words(&back), "Ports: switched");
        // The reboot names what it applies: an addressing and the mode.
        let pending = NetPort {
            configured: Some(fixed("10.77.7.10")),
            reboot_needed: true,
            ..dhcp
        };
        assert_eq!(
            reboot_question("rack", std::slice::from_ref(&pending), Some(&set)),
            "Reboot rack?\nIt applies: primary static 10.77.7.10/24 · gw 10.77.7.1 · DNS 10.77.7.1; ports switched.\nIts audio stops until it is back."
        );
        assert_eq!(
            reboot_question("rack", &rack, Some(&set)),
            "Reboot rack?\nIt applies: ports switched.\nIts audio stops until it is back."
        );
        // The set asks for the mode by name, and says the reboot runs it.
        assert_eq!(
            ports_question("rack", PortMode::Switched, PortMode::Redundant),
            "Set ports of rack to switched?\nThe device must reboot to run it."
        );
        // A pending mode taken back: the mode it runs needs no reboot.
        assert_eq!(
            ports_question("rack", PortMode::Redundant, PortMode::Redundant),
            "Set ports of rack to redundant?"
        );
    }

    #[test]
    fn a_lost_answer_never_says_that_nothing_was_sent() {
        let (text, ok) = said::<bool>(Err("server answered 502".into()));
        assert!(!ok);
        assert_eq!(
            text,
            "no answer: server answered 502. It may be done: see Changes"
        );
    }

    #[test]
    fn the_dialog_starts_from_what_the_interface_runs_and_sends_what_it_says() {
        let ports = [port("10.77.7.104", "255.255.255.0", false)];
        let mut d = Draft::of("amp", &ports, 0);
        assert!(!d.fixed);
        assert_eq!(d.ip, "10.77.7.104");
        assert_eq!(d.request().addressing, Addressing::Dhcp);
        assert_eq!(d.sends(), "primary → DHCP");
        d.fixed = true;
        d.ip = " 10.77.7.10 ".into();
        assert_eq!(d.request().addressing, fixed("10.77.7.10"));
        assert_eq!(
            d.sends(),
            "primary → static 10.77.7.10/24 · gw 10.77.7.1 · DNS 10.77.7.1"
        );
        // A gateway of none is no field value.
        let mut none = port("10.77.9.230", "255.255.254.0", true);
        none.gateway = "0.0.0.0".into();
        let d = Draft::of("amp", &[ports[0].clone(), none], 1);
        assert!(d.fixed);
        assert_eq!((d.port, d.gateway.as_str()), (1, ""));
        assert_eq!(
            d.sends(),
            "secondary → static 10.77.9.230/23 · DNS 10.77.7.1"
        );
    }

    #[test]
    fn the_dns_server_follows_the_gateway_while_they_are_one_address() {
        let mut d = Draft::of("amp", &[port("10.77.7.104", "255.255.255.0", false)], 0);
        d.set_gateway("10.77.7.254".into());
        assert_eq!(
            (d.gateway.as_str(), d.dns.as_str()),
            ("10.77.7.254", "10.77.7.254")
        );
        // Once the DNS server is its own, it stays.
        d.dns = "10.77.7.53".into();
        d.set_gateway("10.77.7.1".into());
        assert_eq!(
            (d.gateway.as_str(), d.dns.as_str()),
            ("10.77.7.1", "10.77.7.53")
        );
    }
}
