//! A device renamed outside dcontroller (#217): Dante Controller, or a
//! far sender's dtray with "Rename only". Dante routes by name, so the
//! receivers still on the old name have no source. The page shows it as a
//! device's trouble is shown (an alarm on every page, a line on its card)
//! with one confirmed, logged action: re-route them to the new name.
//! Nothing moves by itself (owner ruling 8.12.2026).

use super::*;
use dcontroller_api::{Carried, RenameReply, Renamed, Reroute};

/// The re-route's state, kept past the card (the card is built again on
/// every device poll, and goes once the receivers are re-routed): the
/// last run's new name and note, and whether one runs (one at a time).
#[derive(Clone, Copy)]
pub struct Last {
    pub note: RwSignal<Option<(String, String)>>,
    pub busy: RwSignal<bool>,
}

impl Last {
    pub fn new() -> Last {
        Last {
            note: RwSignal::new(None),
            busy: RwSignal::new(false),
        }
    }
}

/// A receiver as the server names it (`stage-rx 1 · In 1`).
pub fn receiver(c: &Carried) -> String {
    chan::on(&c.rx_device, c.rx_channel, &c.rx_label)
}

/// `<old> renamed to <new>: N receivers lost their source`.
pub fn line(r: &Renamed) -> String {
    match r.receivers.len() {
        1 => format!("{} renamed to {}: 1 receiver lost its source", r.old, r.new),
        n => format!(
            "{} renamed to {}: {n} receivers lost their source",
            r.old, r.new
        ),
    }
}

/// The alarm on every page: the first rename and how many more, and where
/// its card is.
pub fn alarm(d: &Devices) -> Option<(String, String)> {
    let first = d.renamed.first()?;
    let more = match d.renamed.len() {
        1 => String::new(),
        n => format!(" (and {} more)", n - 1),
    };
    let href = map::Sel::Device {
        name: first.new.clone(),
    }
    .hash();
    Some((format!("{}{more}", line(first)), href))
}

/// The rename the card of device `name` shows: under its new name or its
/// old one (the box its receivers still point at).
pub fn of<'a>(d: &'a Devices, name: &str) -> Option<&'a Renamed> {
    d.renamed
        .iter()
        .find(|r| hist::same_name(&r.new, name) || hist::same_name(&r.old, name))
}

/// Each receiver and the source it gets, numbered as every page numbers
/// a source (`nb-studio 1 · L`, #176): the confirm's list and the
/// line's hover.
pub fn moves(r: &Renamed, ix: &chan::Index) -> Vec<String> {
    r.receivers
        .iter()
        .map(|c| {
            let to = Source {
                channel: c.channel.clone(),
                device: r.new.clone(),
            };
            format!("{} \u{2190} {}", receiver(c), ix.source(&to))
        })
        .collect()
}

/// The confirmation question: every receiver and its new source.
pub fn question(r: &Renamed, ix: &chan::Index) -> String {
    format!(
        "Re-route {} from {} to {}?\n{}",
        count(r.receivers.len()),
        r.old,
        r.new,
        moves(r, ix).join("\n")
    )
}

fn count(n: usize) -> String {
    match n {
        1 => "1 receiver".to_owned(),
        n => format!("{n} receivers"),
    }
}

/// The note after a run: how many of the confirmed were re-routed, or why
/// none.
pub fn result_text(r: &Renamed, res: &Result<Vec<String>, String>) -> String {
    match res {
        Ok(done) if done.len() == r.receivers.len() => {
            format!("Re-routed {} to {}", count(done.len()), r.new)
        }
        Ok(done) => format!(
            "Re-routed {} of {} to {}: see Changes",
            done.len(),
            r.receivers.len(),
            r.new
        ),
        Err(why) => format!("Not re-routed: {why}"),
    }
}

/// The note with what the re-route did to the receivers' resend links
/// (#217), when it did anything.
pub fn with_links(text: String, links: &str) -> String {
    if links.is_empty() {
        text
    } else {
        format!("{text} · {links}")
    }
}

/// The receivers re-routed and the answer's words (their resend links).
async fn send(req: &Reroute) -> Result<(Vec<String>, String), String> {
    let res = gloo_net::http::Request::post("/api/reroute")
        .json(req)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        return Err(format!("server answered {}", res.status()));
    }
    let reply: RenameReply<Vec<String>> = res.json().await.map_err(|e| e.to_string())?;
    let words = reply.message.clone();
    reply.into_result().map(|v| (v, words))
}

/// The rename on a device's card: the line (its receivers in the hover)
/// and the confirmed re-route.
#[component]
pub fn Card(r: Renamed) -> impl IntoView {
    let ctl = expect_context::<Ctl>();
    let Last { note, busy } = expect_context::<Last>();
    let ix = ctl.devices.with_untracked(|d| match d {
        Some(Ok(d)) => chan::Index::of(d),
        _ => chan::Index::default(),
    });
    let hover = moves(&r, &ix).join("\n");
    let label = format!("Re-route to {}", r.new);
    let shown = line(&r);
    let ask = StoredValue::new((r, ix));
    let go = move |_| {
        let (r, ix) = ask.get_value();
        if busy.get_untracked() {
            return;
        }
        if !window()
            .confirm_with_message(&question(&r, &ix))
            .unwrap_or(false)
        {
            return;
        }
        busy.set(true);
        spawn_local(async move {
            let req = Reroute {
                old: r.old.clone(),
                new: r.new.clone(),
                receivers: r.receivers.iter().map(receiver).collect(),
            };
            let res = send(&req).await;
            let links = res
                .as_ref()
                .map_or_else(|_| String::new(), |(_, w)| w.clone());
            let res = res.map(|(v, _)| v);
            note.set(Some((
                r.new.clone(),
                with_links(result_text(&r, &res), &links),
            )));
            busy.set(false);
        });
    };
    view! {
        <div class="renamed" data-testid="map-dev-renamed">
            <p class="alarm" title=hover>{shown}</p>
            <button class="act" data-testid="renamed-reroute" prop:disabled=move || busy.get() on:click=go>{label}</button>
        </div>
    }
}

/// The last re-route's note on the card of `name` (its new name).
pub fn note(name: &str) -> impl IntoView + use<> {
    let Last { note, .. } = expect_context::<Last>();
    let name = name.to_owned();
    move || {
        note.get()
            .filter(|(of, _)| hist::same_name(of, &name))
            .map(|(_, text)| view! { <p class="muted small" data-testid="renamed-note">{text}</p> })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn renamed(n: usize) -> Renamed {
        Renamed {
            old: "nb-bridge".into(),
            new: "nb-studio".into(),
            receivers: (1..=n)
                .map(|i| Carried {
                    rx_device: "stage-rx".into(),
                    rx_channel: u16::try_from(i).unwrap(),
                    rx_label: format!("RX {i}"),
                    channel: if i == 1 { "L" } else { "R" }.into(),
                    state: None,
                })
                .collect(),
        }
    }

    #[test]
    fn the_line_says_who_lost_their_source() {
        assert_eq!(
            line(&renamed(2)),
            "nb-bridge renamed to nb-studio: 2 receivers lost their source"
        );
        assert_eq!(
            line(&renamed(1)),
            "nb-bridge renamed to nb-studio: 1 receiver lost its source"
        );
    }

    #[test]
    fn the_alarm_names_the_first_and_leads_to_its_card() {
        let mut d = Devices::default();
        assert_eq!(alarm(&d), None);
        d.renamed = vec![renamed(2)];
        let (text, href) = alarm(&d).unwrap();
        assert!(text.ends_with("lost their source"), "{text}");
        assert_eq!(href, "#map/device/nb-studio");
        let mut other = renamed(1);
        other.old = "desk-old".into();
        other.new = "desk".into();
        d.renamed.push(other);
        assert!(alarm(&d).unwrap().0.ends_with(" (and 1 more)"));
        // The card of either name shows it.
        assert_eq!(of(&d, "NB-studio").unwrap().old, "nb-bridge");
        assert_eq!(of(&d, "nb-bridge").unwrap().new, "nb-studio");
        assert!(of(&d, "mixer").is_none());
    }

    #[test]
    fn the_confirm_lists_each_receiver_and_its_numbered_new_source() {
        let studio = Device {
            name: "nb-studio".into(),
            channels: Some(dcontroller_api::Channels {
                tx: vec![
                    dcontroller_api::TxChannel {
                        channel: 1,
                        label: "L".into(),
                    },
                    dcontroller_api::TxChannel {
                        channel: 2,
                        label: "R".into(),
                    },
                ],
                rx: Vec::new(),
            }),
            ..Device::default()
        };
        let ix = chan::Index::of(&Devices {
            devices: vec![studio],
            ..Devices::default()
        });
        assert_eq!(
            question(&renamed(2), &ix),
            "Re-route 2 receivers from nb-bridge to nb-studio?\n\
             stage-rx 1 · RX 1 \u{2190} nb-studio 1 · L\n\
             stage-rx 2 · RX 2 \u{2190} nb-studio 2 · R"
        );
        // The server names the receivers the same way.
        assert_eq!(receiver(&renamed(1).receivers[0]), "stage-rx 1 · RX 1");
    }

    #[test]
    fn the_note_says_how_many_were_re_routed_or_why_none() {
        let r = renamed(2);
        assert_eq!(
            result_text(&r, &Ok(vec!["a".into(), "b".into()])),
            "Re-routed 2 receivers to nb-studio"
        );
        assert_eq!(
            result_text(&r, &Ok(vec!["a".into()])),
            "Re-routed 1 of 2 to nb-studio: see Changes"
        );
        assert_eq!(
            result_text(&r, &Err("the receivers changed".into())),
            "Not re-routed: the receivers changed"
        );
    }

    #[test]
    fn the_note_says_what_the_re_route_did_to_the_resend_links() {
        let text = "Re-routed 1 receiver to nb-studio".to_owned();
        assert_eq!(with_links(text.clone(), ""), text);
        assert_eq!(
            with_links(text, "resend links moved to nb-studio: obs"),
            "Re-routed 1 receiver to nb-studio · resend links moved to nb-studio: obs"
        );
    }
}
