//! The Changes page (#123, #142): the changes log, newest first, by its
//! filter (everything, changes made, what devices did, what is opened in
//! the app), each row with its device a link to the Map. Mounted once while
//! it shows (#224): a read that changes the device list reads the changes
//! again in place, so its filter, rows shown and scroll hold.

use leptos::prelude::*;
use leptos::task::spawn_local;
use mcontrol_api::{ChangeEntry, Source, chan};

use crate::{ChangesOnly, Ctl, changes, map, pages, source_text};

fn name_text(n: &Option<String>) -> String {
    n.clone().unwrap_or_else(|| "default".to_owned())
}

/// A logged value of `kind` as shown: a name, or what its absence means.
/// A missing tally camera (#246: a refusal has no after) is `—`, never
/// "default", which only a rename's or a setting's absence means.
fn value_text(kind: &str, n: &Option<String>) -> String {
    match (kind, n) {
        // A tally light, a rig test start (#259), an event or a lock: no
        // value is a dash, never "default".
        ("tally" | "rig-test" | "event" | "lock" | "computer", None) => "\u{2014}".to_owned(),
        _ => name_text(n),
    }
}

/// Its values are names or words; any other kind's are sources.
fn by_name(kind: &str) -> bool {
    matches!(
        kind,
        "rename"
            | "setting"
            | "multicast"
            | "status"
            | "place"
            | "scene"
            | "service"
            | "port"
            | "resend"
            | "addressing"
            | "tally"
            | "rig-test"
            | "event"
            | "lock"
            | "computer"
    )
}

/// [`change_target`] with the device's name a link to its place on the Map
/// (#123), as on every other page.
fn target_view(ix: &chan::Index, e: &ChangeEntry) -> AnyView {
    let text = change_target(ix, e);
    match changes::device_of(e).and_then(|d| changes::around(&text, d).map(|p| (d, p))) {
        Some((d, (before, after))) => {
            let link = pages::box_link(changes::box_of(e, d), d);
            view! { {before.to_owned()}{link}{after.to_owned()} }.into_any()
        }
        None => text.into_any(),
    }
}

/// What a logged change changed, in words; `ix` numbers a source (#176).
fn change_target(ix: &chan::Index, e: &ChangeEntry) -> String {
    match (e.kind.as_str(), e.what.as_str()) {
        ("rename", "device") => format!("rename device {}", e.rx_device),
        ("rename", "carry") => format!("rename device {}, carried along", e.rx_device),
        ("rename", "restore") => format!("put back device {}", e.rx_device),
        // A TX label carried along (#164): its receivers and scene rows.
        ("rename", "carry tx") => format!(
            "rename TX {} @ {}, carried along",
            e.rx_channel, e.rx_device
        ),
        ("rename", "restore tx") => format!("put back TX {} @ {}", e.rx_channel, e.rx_device),
        // A rename seen (#217): the place and the history followed it.
        ("rename", "follow") => format!(
            "place and history of {} follow its new name {}",
            e.name_before.as_deref().unwrap_or("?"),
            e.rx_device
        ),
        // A renamed device's receivers re-routed to its new name (#217).
        ("rename", "reroute") => format!(
            "re-route the receivers of {} to device {}",
            e.name_before.as_deref().unwrap_or("?"),
            e.rx_device
        ),
        ("rename", "tx") => format!("rename TX {} @ {}", e.rx_channel, e.rx_device),
        // An RX label renamed: the saved scenes' rows of it take it (#164).
        ("rename", "scene rx label") => format!(
            "scene rows of RX {} @ {} take its label",
            e.rx_channel, e.rx_device
        ),
        ("rename", _) => format!("rename RX {} @ {}", e.rx_channel, e.rx_device),
        ("setting", w) => format!("{} @ {}", w.replace('_', " "), e.rx_device),
        ("multicast", "delete") => format!(
            "delete multicast flow slot {} @ {}",
            e.rx_channel, e.rx_device
        ),
        ("multicast", _) => format!("new multicast flow @ {}", e.rx_device),
        ("scene", w) => format!("scene {w}: {}", e.rx_label),
        ("place", "order") => format!("order of the places on the Map: {}", e.rx_label),
        // When a device is drawn (#255): before and after in words.
        ("place", "show") => format!("show on the Map @ {}", e.rx_device),
        // A part's join to a machine (#260): the machine before and after.
        ("place", "machine") => format!("machine on the Map @ {}", e.rx_device),
        ("place", _) => format!("place on the Map @ {}", e.rx_device),
        // A service switched on or off (#260): its app and machine.
        ("service", "state") => format!("on/off of {} @ {}", e.rx_label, e.rx_device),
        ("service", _) => format!("{} settings @ {}", e.rx_label, e.rx_device),
        // The venue's rig test started (#259 step 3): asked the minutes,
        // after the run's id; its check (step 4) has no minutes.
        ("rig-test", "check") => format!("rig check @ {}", e.rx_device),
        ("rig-test", "cameras") => format!("cameras put back @ {}", e.rx_device),
        ("rig-test", _) => format!("rig test @ {}", e.rx_device),
        // The plan of the venue's events (#386): a weekday or a date.
        ("event", _) => format!("events of {}", e.rx_label),
        // Who works in a set (#406): the lock's name.
        ("lock", "person-back" | "give") => format!("{} given back", e.rx_label),
        ("lock", _) => format!("{} taken", e.rx_label),
        // A computer that updates itself (#478): asked what it changes.
        ("computer", _) => format!("{} changes itself", e.rx_label),
        // A tally light's number (#246): its letter, its service.
        ("tally", w) => format!("tally light {w} @ {} {}", e.rx_label, e.rx_device),
        // A device seen on a new switch port (#215), by its name and MAC.
        ("port", _) => format!("plugged in {} ({})", e.rx_device, e.rx_label),
        // A resend link switched (#219): receiver ← source.
        ("resend", _) => format!("resend @ {} \u{2190} {}", e.rx_device, e.rx_label),
        // A device's addressing (#224): set on an interface, the reboot
        // that applies it, its return.
        ("addressing", "set") => format!("set IP of {} @ {}", e.rx_label, e.rx_device),
        // Its port mode (#268).
        ("addressing", "ports") => format!("set ports @ {}", e.rx_device),
        // Its preferred leader setting (#334).
        ("addressing", "leader") => format!("set preferred leader @ {}", e.rx_device),
        ("addressing", "reboot") => format!("reboot @ {}", e.rx_device),
        ("addressing", _) => format!("back after the reboot @ {}", e.rx_device),
        ("status", "mdns") => format!("mDNS sender {} ({})", e.rx_label, e.rx_device),
        ("status", "mdns-browser") => {
            format!("96 s browser {} ({})", e.rx_label, e.rx_device)
        }
        ("status", "network-floor") => format!("dstack {} at {}", e.rx_device, e.rx_label),
        ("status", "same-name") => format!("same name {} ({})", e.rx_device, e.rx_label),
        ("status", _) => format!(
            "{} \u{2190} {}",
            chan::on(&e.rx_device, e.rx_channel, &e.rx_label),
            source_text(ix, &e.after)
        ),
        _ => chan::on(&e.rx_device, e.rx_channel, &e.rx_label),
    }
}

/// How often each view and thing was opened (#142): what the design
/// should serve first.
#[component]
fn UsageTable(usage: RwSignal<Option<Result<mcontrol_api::Usage, String>>>) -> impl IntoView {
    move || {
        match usage.get() {
        None => view! { <p class="status">"Reading…"</p> }.into_any(),
        Some(Err(e)) => view! { <p class="status error">{format!("Use not readable: {e}")}</p> }.into_any(),
        Some(Ok(u)) if u.rows.is_empty() => {
            view! { <p class="status" data-testid="usage-empty">"Nothing opened yet."</p> }.into_any()
        }
        Some(Ok(u)) => view! {
            <p class="status" data-testid="usage-summary">{format!("Opened in the last {} days", u.days)}</p>
            <div class="table-wrap">
            <table class="grid" data-testid="usage-table">
                <thead><tr><th>"Page"</th><th>"What"</th><th class="num">"Times"</th><th>"Last"</th></tr></thead>
                <tbody>
                    {u.rows.into_iter().map(|r| {
                        let href = if r.target.is_empty() { format!("#{}", r.view) } else { format!("#{}/{}", r.view, r.target) };
                        view! {
                            <tr data-testid="usage-row">
                                <td>{r.view.clone()}</td>
                                <td><a href=href data-testid="usage-open">{if r.target.is_empty() { "the page".to_owned() } else { r.target.clone() }}</a></td>
                                <td class="num">{r.count}</td>
                                <td>{pages::time_text(r.last)}</td>
                            </tr>
                        }
                    }).collect_view()}
                </tbody>
            </table>
            </div>
            // Each control used (#200): what the layout should put first.
            <div class="table-wrap">
            <table class="grid" data-testid="usage-controls">
                <thead><tr><th>"Control"</th><th>"Value"</th><th class="num">"Times"</th><th class="num">"Days"</th><th>"Last"</th></tr></thead>
                <tbody>
                    {u.controls.into_iter().map(|c| view! {
                        <tr data-testid="usage-control" data-control=c.control.clone() data-value=c.value.clone()>
                            <td class="mono">{c.control.clone()}</td>
                            <td>{c.value.clone()}</td>
                            <td class="num">{c.count}</td>
                            <td class="num">{c.days}</td>
                            <td>{pages::time_text(c.last)}</td>
                        </tr>
                    }).collect_view()}
                </tbody>
            </table>
            </div>
        }.into_any(),
    }
    }
}

async fn fetch_changes() -> Result<Vec<ChangeEntry>, String> {
    let res = gloo_net::http::Request::get("/api/changes")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        return Err(format!("server answered {}", res.status()));
    }
    res.json::<Vec<ChangeEntry>>()
        .await
        .map_err(|e| e.to_string())
}

/// The changes log, newest first.
/// One logged change or network alarm, as its own row.
fn change_row(ix: &chan::Index, e: &ChangeEntry) -> AnyView {
    let when = pages::time_text(e.at as i64);
    let names = by_name(&e.kind);
    let cell = |n: &Option<String>, s: &Option<Source>| {
        if names {
            value_text(&e.kind, n)
        } else {
            source_text(ix, s)
        }
    };
    let class = if !e.ok {
        "err"
    } else if e.outside() {
        "ext"
    } else {
        ""
    };
    let who = if e.outside()
        || e.user == "device status"
        || e.user == "flow check"
        || e.user == "switch read"
    {
        // #175: who asked for an outside subscription change, as the
        // device recorded it, or plainly that nobody can tell.
        let by = (e.outside() && e.kind == "subscription").then(|| {
            let text = e
                .controller
                .as_ref()
                .map_or_else(|| "unknown controller".to_owned(), |c| format!("by {c}"));
            view! { <div class="who-by" data-testid="change-controller">{text}</div> }
        });
        view! { <span class="chip info">{e.by().to_owned()}</span>{by} }.into_any()
    } else {
        e.user.clone().into_any()
    };
    view! {
        <tr data-testid="change-row" data-kind=e.kind.clone() class=class>
            <td>{when}</td>
            <td>{who}</td>
            <td>{target_view(ix, e)}</td>
            <td>{cell(&e.name_before, &e.before)}</td>
            <td>{cell(&e.name_asked, &e.requested)}</td>
            <td>{cell(&e.name_after, &e.after)}</td>
            <td>{e.message.clone()}</td>
        </tr>
    }
    .into_any()
}

/// One connection's outage as one row (#123): from its stop to its return.
fn outage_row(o: &changes::Outage) -> AnyView {
    let time = |t: u64| pages::time_text(t as i64);
    let when = time(o.start.or(o.end).unwrap_or(0));
    let link = map::Sel::Link {
        from: o.from.clone(),
        to: o.to.clone(),
    }
    .hash();
    let why = o.reasons.join(", ");
    let (detail, result) = match (o.start, o.end) {
        (Some(a), Some(b)) => (
            // The end's date only when it is another day.
            format!("not receiving {} – {}", time(a), {
                let (ta, tb) = (time(a), time(b));
                match (ta.rsplit_once(' '), tb.rsplit_once(' ')) {
                    (Some((da, _)), Some((db, clock))) if da == db => clock.to_owned(),
                    _ => tb,
                }
            }),
            format!(
                "received again after {} · was: {why}",
                changes::span(o.seconds().unwrap_or(0))
            ),
        ),
        (Some(a), None) => (
            format!("not receiving since {}", time(a)),
            format!("stopped receiving: {why}"),
        ),
        (None, _) => (
            "its stop is no longer in the log".to_owned(),
            "receiving again".to_owned(),
        ),
    };
    let open = o.end.is_none();
    view! {
        <tr data-testid="change-row" data-kind="status" data-outage=if open { "open" } else { "over" }
            class=if open { "err" } else { "" }>
            <td>{when}</td>
            <td><span class="chip info">"device status"</span></td>
            <td>
                <a class="strong" href=link data-testid="problem-open">{format!("{} \u{2192} {}", o.from, o.to)}</a>
                <br/><span class="muted small">{o.channels.join(", ")}</span>
            </td>
            <td colspan="3">{detail}</td>
            <td>{result}</td>
        </tr>
    }
    .into_any()
}

/// How many rows the Changes page shows before "show older".
const CHANGES_PAGE: usize = 100;

#[component]
pub fn ChangeLog() -> impl IntoView {
    let list = RwSignal::new(None::<Result<Vec<ChangeEntry>, String>>);
    // Read on open and again, in place, whenever the device list changes
    // (a change on the network shows): the page is never built again for
    // it, so its choices and scroll hold. An answer shows when it is newer
    // than the one shown ([`pages::Turns`]).
    let devices = expect_context::<Ctl>().devices;
    let turns = StoredValue::new(pages::Turns::default());
    Effect::new(move |_| {
        devices.track();
        let Some(mine) = turns.try_update_value(pages::Turns::start) else {
            return;
        };
        spawn_local(async move {
            let new = Some(fetch_changes().await);
            // The page may be gone by now (another page opened): its values
            // are disposed then, and only the `try_` calls are safe.
            if turns.try_update_value(|t| t.take(mine)) == Some(true) {
                list.set(new);
            }
        });
    });
    // 0: everything, 1: changes made, 2: what devices did, 3: what is
    // opened in the app (#142).
    let filter = RwSignal::new(0u8);
    let usage = RwSignal::new(None::<Result<mcontrol_api::Usage, String>>);
    Effect::new(move |_| {
        if filter.get() == 3 {
            spawn_local(async move { usage.set(Some(pages::get_json("/api/usage").await)) });
        }
    });
    let limit = RwSignal::new(CHANGES_PAGE);
    // `#changes/<device>`: only what concerns that device (a connection's
    // "Changes of" link on the Map, #142); the hash listener keeps it.
    let ChangesOnly(only) = expect_context::<ChangesOnly>();
    move || {
        let only = only.get();
        match list.get() {
            None => view! { <p class="status">"Loading…"</p> }.into_any(),
            Some(Err(e)) => {
                view! { <p class="status error">{format!("Changes not readable: {e}")}</p> }
                    .into_any()
            }
            Some(Ok(v)) => {
                // The log names a source by its label: its number is today's
                // (#176), from the device list.
                // Each answer draws the rows again, so the numbers are the
                // device list's of that moment (#176).
                let ix = devices.with_untracked(|d| {
                    chan::Index::of_maybe(d.as_ref().and_then(|d| d.as_ref().ok()))
                });
                let mut items = changes::fold(&v, &ix);
                if let Some(name) = &only {
                    items.retain(|i| i.concerns(name));
                }
                let made = items.iter().filter(|i| !i.is_status()).count();
                let status = items.len() - made;
                let f = filter.get();
                let visible: Vec<&changes::Item> = items
                    .iter()
                    .filter(|i| match f {
                        1 => !i.is_status(),
                        2 => i.is_status(),
                        _ => true,
                    })
                    .collect();
                let (total, max) = (visible.len(), limit.get());
                let rows = visible
                    .into_iter()
                    .take(max)
                    .map(|i| match i {
                        changes::Item::Change(e) | changes::Item::Alarm(e) => change_row(&ix, e),
                        changes::Item::Outage(o) => outage_row(o),
                    })
                    .collect_view();
                // The value is the filter's name: the labels carry live counts.
                let seg = move |k: u8, label: String, id: &'static str| {
                    view! {
                        <button data-testid=id data-value=id.trim_start_matches("changes-") class=move || if filter.get() == k { "seg on" } else { "seg" }
                            on:click=move |_| { limit.set(CHANGES_PAGE); filter.set(k); }>{label}</button>
                    }
                };
                let older = (total > max).then(|| view! {
                <button class="act" data-testid="changes-older" on:click=move |_| limit.update(|l| *l += CHANGES_PAGE)>
                    {format!("Show older ({} more)", total - max)}
                </button>
            });
                view! {
                <div class="bar">
                    <div class="seg-group" data-testid="changes-filter">
                        {seg(0, format!("All {}", items.len()), "changes-all")}
                        {seg(1, format!("Changes made {made}"), "changes-made")}
                        {seg(2, format!("Device status {status}"), "changes-status")}
                        {seg(3, "What is opened".to_owned(), "changes-usage")}
                    </div>
                    {only.clone().map(|name| view! {
                        <span class="chip info" data-testid="changes-only">{format!("only {name}")}</span>
                        <a class="act" href="#changes" data-testid="changes-every">"every device"</a>
                    })}
                </div>
                {(f == 3).then(|| view! { <UsageTable usage=usage/> })}
                <div class="table-wrap" style=if f == 3 { "display:none" } else { "" }>
                <table class="changes" data-testid="changes-table">
                    <thead><tr><th>"When"</th><th>"Who"</th><th>"What"</th><th>"Before"</th><th>"Asked"</th><th>"After"</th><th>"Result"</th></tr></thead>
                    <tbody>{rows}</tbody>
                </table>
                </div>
                {older}
            }.into_any()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::site;

    /// #406: the plan of events (#386) and the locks are logged in words,
    /// and the page said "nothing" before, asked and after.
    #[test]
    fn the_events_and_the_locks_show_their_words() {
        for kind in ["event", "lock", "computer"] {
            assert!(by_name(kind), "{kind}");
            assert_eq!(value_text(kind, &Some("free".into())), "free");
            assert_eq!(value_text(kind, &None), "\u{2014}");
        }
        assert!(!by_name("subscription"));
        let e = ChangeEntry {
            kind: "computer".into(),
            what: "take".into(),
            rx_label: "stream-snv".into(),
            ..ChangeEntry::default()
        };
        let ix = chan::Index::default();
        assert_eq!(change_target(&ix, &e), "stream-snv changes itself");
        assert_eq!(changes::device_of(&e), None);
    }

    #[test]
    fn a_map_setting_entry_names_its_device_and_both_words() {
        let e = ChangeEntry {
            kind: "place".into(),
            what: "show".into(),
            rx_device: "dsg".into(),
            name_before: Some("always".into()),
            name_after: Some("only when on".into()),
            ..ChangeEntry::default()
        };
        assert_eq!(
            change_target(&chan::Index::default(), &e),
            "show on the Map @ dsg"
        );
        assert_eq!(
            changes::around(&change_target(&chan::Index::default(), &e), "dsg"),
            Some(("show on the Map @ ", ""))
        );
        assert_eq!(value_text(&e.kind, &e.name_before), "always");
        assert_eq!(value_text(&e.kind, &e.name_after), "only when on");
    }

    #[test]
    fn a_port_mode_entry_names_its_device_and_both_modes() {
        // #268: the set, then the reboot and the return that run it.
        let e = ChangeEntry {
            kind: "addressing".into(),
            what: "ports".into(),
            rx_device: "stage-rack".into(),
            name_before: Some("primary DHCP 10.77.7.106/24; ports redundant".into()),
            name_asked: Some("ports switched".into()),
            ..ChangeEntry::default()
        };
        let ix = chan::Index::default();
        assert_eq!(change_target(&ix, &e), "set ports @ stage-rack");
        assert_eq!(
            changes::around(&change_target(&ix, &e), "stage-rack"),
            Some(("set ports @ ", ""))
        );
        assert_eq!(
            value_text(&e.kind, &e.name_before),
            "primary DHCP 10.77.7.106/24; ports redundant"
        );
        let reboot = ChangeEntry {
            what: "reboot".into(),
            ..e.clone()
        };
        assert_eq!(change_target(&ix, &reboot), "reboot @ stage-rack");
        let back = ChangeEntry {
            what: "back".into(),
            ..e
        };
        assert_eq!(
            change_target(&ix, &back),
            "back after the reboot @ stage-rack"
        );
    }

    #[test]
    fn a_machine_join_entry_names_its_part_and_both_machines() {
        // #260: one entry per part, the machine before and the one after.
        let e = ChangeEntry {
            kind: "place".into(),
            what: "machine".into(),
            rx_device: "strih-snv-obs".into(),
            name_before: None,
            name_after: Some("strih-snv".into()),
            ..ChangeEntry::default()
        };
        assert_eq!(
            change_target(&chan::Index::default(), &e),
            "machine on the Map @ strih-snv-obs"
        );
        assert_eq!(
            changes::around(&change_target(&chan::Index::default(), &e), "strih-snv-obs"),
            Some(("machine on the Map @ ", ""))
        );
        assert_eq!(value_text(&e.kind, &e.name_after), "strih-snv");
    }

    #[test]
    fn a_service_switch_entry_names_the_service_its_machine_and_the_states() {
        // #260 step 3: the service's app and machine, before / asked /
        // read back as on or off; a refusal has no read-back.
        let e = ChangeEntry {
            kind: "service".into(),
            what: "state".into(),
            rx_device: "10.77.9.67:8794".into(),
            rx_label: "capture · cam7".into(),
            name_before: Some("on".into()),
            name_asked: Some("off".into()),
            name_after: Some("off".into()),
            ..ChangeEntry::default()
        };
        assert_eq!(
            change_target(&chan::Index::default(), &e),
            "on/off of capture · cam7 @ 10.77.9.67:8794"
        );
        assert_eq!(value_text(&e.kind, &e.name_after), "off");
    }

    #[test]
    fn an_mdns_alarm_entry_names_the_sender_and_its_devices() {
        let e = ChangeEntry {
            kind: "status".into(),
            what: "mdns".into(),
            rx_device: "mixer, this server".into(),
            rx_label: "10.0.0.7".into(),
            ..ChangeEntry::default()
        };
        assert_eq!(
            change_target(&chan::Index::default(), &e),
            "mDNS sender 10.0.0.7 (mixer, this server)"
        );
    }

    #[test]
    fn the_browser_and_floor_alarm_entries_name_their_host() {
        let mut e = ChangeEntry {
            kind: "status".into(),
            what: "mdns-browser".into(),
            rx_device: "PC-Studio".into(),
            rx_label: "10.0.0.7".into(),
            ..ChangeEntry::default()
        };
        assert_eq!(
            change_target(&chan::Index::default(), &e),
            "96 s browser 10.0.0.7 (PC-Studio)"
        );
        e.what = "network-floor".into();
        assert_eq!(
            change_target(&chan::Index::default(), &e),
            "dstack PC-Studio at 10.0.0.7"
        );
    }

    #[test]
    fn a_carried_rename_and_its_restore_read_as_such() {
        let mut e = ChangeEntry {
            kind: "rename".into(),
            what: "carry".into(),
            rx_device: "mics".into(),
            ..ChangeEntry::default()
        };
        let ix = chan::Index::default();
        assert_eq!(change_target(&ix, &e), "rename device mics, carried along");
        e.what = "restore".into();
        assert_eq!(change_target(&ix, &e), "put back device mics");
        // A TX label carried along (#164).
        e.what = "carry tx".into();
        e.rx_channel = 2;
        assert_eq!(change_target(&ix, &e), "rename TX 2 @ mics, carried along");
        e.what = "restore tx".into();
        assert_eq!(change_target(&ix, &e), "put back TX 2 @ mics");
        // An RX label's scene rows (#164).
        e.what = "scene rx label".into();
        assert_eq!(
            change_target(&ix, &e),
            "scene rows of RX 2 @ mics take its label"
        );
        e.rx_channel = 0;
        e.what = "device".into();
        assert_eq!(change_target(&ix, &e), "rename device mics");
        // A rename seen (#217): the place and the history followed it.
        e.what = "follow".into();
        e.name_before = Some("mic-rack".into());
        assert_eq!(
            change_target(&ix, &e),
            "place and history of mic-rack follow its new name mics"
        );
        // A resend link switched (#219).
        let r = ChangeEntry {
            kind: "resend".into(),
            what: "link".into(),
            rx_device: "stream-obs".into(),
            rx_label: "mbc-snv".into(),
            ..ChangeEntry::default()
        };
        assert_eq!(
            change_target(&ix, &r),
            "resend @ stream-obs \u{2190} mbc-snv"
        );
        // A tally light's number (#246).
        let t = ChangeEntry {
            kind: "tally".into(),
            what: "B".into(),
            rx_device: "10.77.9.202:9240".into(),
            rx_label: "strih-tally".into(),
            ..ChangeEntry::default()
        };
        assert_eq!(
            change_target(&ix, &t),
            "tally light B @ strih-tally 10.77.9.202:9240"
        );
        // A tally value that is not there is a dash, never "default".
        assert_eq!(value_text("tally", &None), "\u{2014}");
        assert_eq!(value_text("tally", &Some("cam3".into())), "cam3");
        assert_eq!(value_text("rename", &None), "default");
        // The venue's rig test started (#259): the minutes asked, the run's
        // id after; a refusal has none.
        let rt = ChangeEntry {
            kind: "rig-test".into(),
            what: "start".into(),
            rx_device: "pp".into(),
            name_asked: Some("10 min".into()),
            ..ChangeEntry::default()
        };
        assert_eq!(change_target(&ix, &rt), "rig test @ pp");
        let check = ChangeEntry {
            what: "check".into(),
            ..rt.clone()
        };
        assert_eq!(change_target(&ix, &check), "rig check @ pp");
        let back = ChangeEntry {
            what: "cameras".into(),
            ..check.clone()
        };
        assert_eq!(change_target(&ix, &back), "cameras put back @ pp");
        assert_eq!(value_text("rig-test", &rt.name_after), "\u{2014}");
        assert_eq!(value_text("rig-test", &rt.name_asked), "10 min");
        assert_eq!(changes::device_of(&rt), None);
        assert_eq!(value_text("setting", &None), "default");
    }

    #[test]
    fn a_status_entry_reads_as_receiver_and_source() {
        let e = ChangeEntry {
            kind: "status".into(),
            rx_device: "band".into(),
            rx_channel: 4,
            rx_label: "Hand1 Mic".into(),
            after: Some(Source {
                channel: "HAND 1 01".into(),
                device: "wireless-mics-01".into(),
            }),
            ..ChangeEntry::default()
        };
        // Both channels carry their numbers (#176); the source's comes from
        // the device list, `?` while it is not there.
        assert_eq!(
            change_target(&chan::Index::default(), &e),
            "band 4 · Hand1 Mic \u{2190} wireless-mics-01 ? · HAND 1 01"
        );
        let ix = chan::Index::of(&site());
        assert_eq!(
            change_target(&ix, &e),
            "band 4 · Hand1 Mic \u{2190} wireless-mics-01 7 · HAND 1 01"
        );
        // A subscription change reads as its receiver's channel.
        let sub = ChangeEntry {
            kind: "subscription".into(),
            ..e.clone()
        };
        assert_eq!(change_target(&ix, &sub), "band 4 · Hand1 Mic");
    }
}
