//! When each box is drawn on the Map (#255, owner 14.12.2026, proposal v2;
//! every box in every view: #385): its panel's setting (always, only when
//! on, only on a problem) and the drawing's button ("N hidden") that draws
//! the boxes left out too. The setting is changed only on a
//! confirm, stored on the box (`POST /api/map-show`) and logged in Changes;
//! what the drawing leaves out is pure in `map/show.rs`.

use dcontroller_api::{DeviceShow, MapShow, Places, machine_of_key};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::map::show::Drawn;
use crate::mappage::MapCtl;

const ALWAYS_HOVER: &str = "Drawn on and off the network.";
const WHEN_ON_HOVER: &str = "Not drawn while it is off; \"N hidden\" draws it again.";
const ON_PROBLEM_HOVER: &str =
    "Drawn only while it or one of its lines is amber or red; \"N hidden\" draws it again.";
const HIDDEN_HOVER: &str =
    "Boxes that are off or have no problem, hidden by their own setting: drawn too.";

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

/// The confirm's question for setting `device` (a setting's name) to `s`.
pub fn question(device: &str, s: MapShow) -> String {
    format!("Show {} on the Map: {}?", name(device), s.words())
}

/// The box a setting's name is of, as the page calls it: a machine by its
/// own name (#385).
fn name(device: &str) -> &str {
    machine_of_key(device).unwrap_or(device)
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

/// A box's setting in its panel (#255), `device` the name it is kept by
/// ([`DeviceShow::device`]): one button per value, the one in force
/// pressed; another asks, then sets it.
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
                    let done = format!("{}: {}", name(&device), want.words());
                    m.show_note.set(Some((device, done)));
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

/// The drawing's one button (#255, #345): how many boxes their
/// setting hides now; pressed, they are drawn too and stand out. It shows
/// while there are any (or while it is on), and is built again only when its
/// count or its state changes, never on every poll that draws the Map again
/// (a click on a button being replaced is lost).
#[component]
pub fn HiddenButton(drawn: Memo<Drawn>) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let state = Memo::new(move |_| (drawn.with(|d| d.hidden.len()), m.all.get()));
    move || {
        let (n, pressed) = state.get();
        (n > 0 || pressed).then(|| {
            view! {
                <button data-testid="map-hidden" title=HIDDEN_HOVER aria-pressed=pressed.to_string()
                    class=if pressed { "seg solo on" } else { "seg solo" }
                    on:click=move |_| m.all.update(|a| *a = !*a)>{format!("{n} hidden")}</button>
            }
        })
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
        // A PC, a rig service (#385).
        assert_eq!(
            question(&dcontroller_api::machine_key("dev2"), MapShow::OnProblem),
            "Show dev2 on the Map: only on a problem?"
        );
        assert_eq!(
            question("10.77.9.12:9898", MapShow::OnProblem),
            "Show 10.77.9.12:9898 on the Map: only on a problem?"
        );
    }
}
