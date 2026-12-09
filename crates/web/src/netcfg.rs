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

use dcontroller_api::NetPort;
use dcontroller_api::netcfg::{Addressing, NetReply, Reboot, SetAddressing, port_name};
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

/// The `what` line's part for a device's interfaces: one as it runs, two
/// each by its name (`primary 10.77.7.104 · DHCP, secondary static …`),
/// then `reboot needed` while a configuration waits; `None` without a
/// network read.
pub fn what(ports: &[NetPort]) -> Option<String> {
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
    if ports.iter().any(|p| p.reboot_needed) {
        out.push_str(" · reboot needed");
    }
    Some(out)
}

/// What a reboot applies: each pending interface's configuration.
pub fn pending(ports: &[NetPort]) -> Vec<String> {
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
        .collect()
}

/// The reboot's confirmation question.
pub fn reboot_question(device: &str, ports: &[NetPort]) -> String {
    format!(
        "Reboot {device}?\nIt applies: {}.\nIts audio stops until it is back.",
        pending(ports).join("; ")
    )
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
/// (shown at the dialog), whether one runs, and the reboot's last answer
/// per device.
#[derive(Clone, Copy)]
pub struct NetCtl {
    pub ports: RwSignal<Option<Vec<NetPort>>>,
    pub draft: RwSignal<Draft>,
    pub answer: RwSignal<Option<(String, bool)>>,
    pub busy: RwSignal<bool>,
    pub reboot_note: RwSignal<Option<(String, String, bool)>>,
}

impl NetCtl {
    pub fn new() -> NetCtl {
        NetCtl {
            ports: RwSignal::new(None),
            draft: RwSignal::new(Draft::default()),
            answer: RwSignal::new(None),
            busy: RwSignal::new(false),
            reboot_note: RwSignal::new(None),
        }
    }
}

/// A reply in words and whether it was taken.
fn said(r: Result<NetReply, String>) -> (String, bool) {
    match r {
        Ok(r) => (r.message, r.ok),
        Err(e) => (format!("not sent: {e}"), false),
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

/// The panel's "Reboot" of `device`, while a configuration waits for it.
#[component]
pub fn RebootButton(device: String, ports: Vec<NetPort>) -> impl IntoView {
    let n = expect_context::<NetCtl>();
    let ctl = expect_context::<Ctl>();
    let name = StoredValue::new(device.clone());
    let go = move |_| {
        if n.busy.get_untracked() {
            return;
        }
        let device = name.get_value();
        if !window()
            .confirm_with_message(&reboot_question(&device, &ports))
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
            title="Restarts the device so it takes its new address; its audio stops until it is back.">"Reboot"</button>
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
            what(std::slice::from_ref(&dhcp)).as_deref(),
            Some("10.77.7.104 · DHCP")
        );
        let mut second = port("10.77.9.230", "255.255.254.0", true);
        second.gateway = "10.77.8.1".into();
        second.dns = "10.77.8.1".into();
        assert_eq!(
            what(&[dhcp.clone(), second.clone()]).as_deref(),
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
            what(&[dhcp.clone(), unplugged]).as_deref(),
            Some("10.77.7.104 · DHCP")
        );
        let pending = NetPort {
            configured: Some(fixed("10.77.7.10")),
            reboot_needed: true,
            ..dhcp.clone()
        };
        assert_eq!(
            what(std::slice::from_ref(&pending)).as_deref(),
            Some("10.77.7.104 · DHCP · reboot needed")
        );
        assert_eq!(what(&[]), None);
        assert_eq!(
            reboot_question("amp", &[pending]),
            "Reboot amp?\nIt applies: primary static 10.77.7.10/24 · gw 10.77.7.1 · DNS 10.77.7.1.\nIts audio stops until it is back."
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
