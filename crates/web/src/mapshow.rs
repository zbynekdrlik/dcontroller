//! When each device is drawn on the Map (#255, owner 14.12.2026, proposal
//! v2): the device panel's setting (always, only when on, only on a
//! problem) and the Audio drawing's two chips ("N offline", "N quiet")
//! that draw the devices left out again. The setting is changed only on a
//! confirm, stored on the box (`POST /api/map-show`) and logged in Changes;
//! what the drawing leaves out is pure in `map/show.rs`.

use dcontroller_api::{DeviceShow, MapShow, Places};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::map::show::{Drawn, Reveal};
use crate::mappage::MapCtl;

const ALWAYS_HOVER: &str = "Drawn on and off the network.";
const WHEN_ON_HOVER: &str = "Not drawn while it is off the network: its receivers say so on their boxes, and the chip \"N offline\" draws it again.";
const ON_PROBLEM_HOVER: &str =
    "Drawn only while it or one of its lines is amber or red; the chip \"N quiet\" draws it again.";
const OFFLINE_HOVER: &str =
    "Devices set to show only when on, now off the network: draw them with their lines.";
const QUIET_HOVER: &str =
    "Devices set to show only on a problem, with none now: draw them with their lines.";

/// A setting's label on its button.
fn label(s: MapShow) -> &'static str {
    match s {
        MapShow::Always => "Always",
        MapShow::WhenOn => "Only when on",
        MapShow::OnProblem => "Only on a problem",
    }
}

fn hover(s: MapShow) -> &'static str {
    match s {
        MapShow::Always => ALWAYS_HOVER,
        MapShow::WhenOn => WHEN_ON_HOVER,
        MapShow::OnProblem => ON_PROBLEM_HOVER,
    }
}

/// The confirm's question for setting `device` to `s`.
pub fn question(device: &str, s: MapShow) -> String {
    format!("Show {device} on the Map: {}?", s.words())
}

async fn send_show(req: &DeviceShow) -> Result<Places, String> {
    let res = gloo_net::http::Request::post("/api/map-show")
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

/// A Dante device's setting in its panel (#255): one button per value,
/// the one in force pressed; another asks, then sets it.
#[component]
pub fn ShowEdit(device: String) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let dev = StoredValue::new(device);
    let now = Memo::new(move |_| {
        m.places.with(|p| {
            p.as_ref()
                .map_or(MapShow::Always, |p| p.show_of(&dev.get_value()))
        })
    });
    let pick = move |want: MapShow| {
        if now.get_untracked() == want {
            return;
        }
        let device = dev.get_value();
        if !window()
            .confirm_with_message(&question(&device, want))
            .unwrap_or(false)
        {
            return;
        }
        spawn_local(async move {
            let req = DeviceShow {
                device: device.clone(),
                show: want,
            };
            match send_show(&req).await {
                Ok(p) => {
                    m.places.set(Some(p));
                    m.show_note.set(Some((
                        device.clone(),
                        format!("{device}: {}", want.words()),
                    )));
                }
                Err(e) => m.show_note.set(Some((device, e))),
            }
        });
    };
    let note = move || {
        m.show_note.with(|n| match n {
            Some((d, text)) if *d == dev.get_value() => text.clone(),
            _ => String::new(),
        })
    };
    view! {
        <div class="map-show" data-testid="map-show" data-device=dev.get_value() data-show=move || now.get().key()>
            <span class="muted small">"Show on the Map"</span>
            <div class="seg-group">
                {MapShow::ALL.map(|s| view! {
                    <button data-testid="map-show-value" data-value=s.key() title=hover(s)
                        aria-pressed=move || (now.get() == s).to_string()
                        class=move || if now.get() == s { "seg on" } else { "seg" }
                        on:click=move |_| pick(s)>{label(s)}</button>
                }).collect_view()}
            </div>
            <span class="muted small" data-testid="map-show-note">{note}</span>
        </div>
    }
}

/// The Audio drawing's chips (#255): each shows while it has devices to
/// draw again (or while it is on), its count in its label. A chip is built
/// again only when its count or its state changes, never on every poll
/// that draws the Map again (a click on a button being replaced is lost).
#[component]
pub fn RevealChips(drawn: Memo<Drawn>) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let chip = move |id: &'static str,
                     title: &'static str,
                     words: &'static str,
                     on: fn(&Reveal) -> bool,
                     flip: fn(&mut Reveal),
                     count: fn(&Drawn) -> usize| {
        let state = Memo::new(move |_| (drawn.with(count), m.reveal.with(on)));
        move || {
            let (n, pressed) = state.get();
            (n > 0 || pressed).then(|| {
                view! {
                    <button data-testid=id title=title aria-pressed=pressed.to_string()
                        class=if pressed { "seg solo on" } else { "seg solo" }
                        on:click=move |_| m.reveal.update(flip)>{format!("{n} {words}")}</button>
                }
            })
        }
    };
    view! {
        {chip("map-reveal-offline", OFFLINE_HOVER, "offline", |r| r.offline, |r| r.offline = !r.offline, |d| d.offline.len())}
        {chip("map-reveal-quiet", QUIET_HOVER, "quiet", |r| r.quiet, |r| r.quiet = !r.quiet, |d| d.quiet.len())}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_setting_has_its_label_its_hover_and_a_short_question() {
        let labels: Vec<&str> = MapShow::ALL.into_iter().map(label).collect();
        assert_eq!(labels, ["Always", "Only when on", "Only on a problem"]);
        assert!(MapShow::ALL.into_iter().all(|s| !hover(s).is_empty()));
        assert_eq!(
            question("dsg", MapShow::WhenOn),
            "Show dsg on the Map: only when on?"
        );
        assert_eq!(
            question("stage-rack-tascam", MapShow::Always),
            "Show stage-rack-tascam on the Map: always?"
        );
    }
}
