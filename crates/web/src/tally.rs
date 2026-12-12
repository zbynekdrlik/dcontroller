//! A tally service's lights on the Map (#246, owner 11.12.2026: in its
//! box's panel, no table page of its own): one line per letter (camera
//! now, wanted, driven by, board · fw). A light dcontroller may set (none
//! a cambox drives) has a change button; its dialog (mounted once in
//! `App`, its state the [`TallyCtl`] context) takes a number 1-99 and sets
//! it only on its confirm. The server sends it, reads it back and logs
//! it; its words show under the lights.

use dcontroller_api::service::{self as svc, TallyLight, TallySet, TallySetReply};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::mappage::MapCtl;

/// The dialog's light, the number typed and the last answer, kept across
/// the panel's redraws (the services poll draws the lights again).
#[derive(Clone, Copy)]
pub struct TallyCtl {
    /// The light the dialog is open for, and its service.
    pub open: RwSignal<Option<(String, TallyLight)>>,
    /// The number as typed.
    pub number: RwSignal<String>,
    pub busy: RwSignal<bool>,
    /// The last answer.
    pub note: RwSignal<Option<Note>>,
}

/// A light's line as far as an answer speaks of it: letter, camera now,
/// wanted.
pub type Line = (String, String, String);

/// The last answer, for one service, with its lights' lines as read right
/// after it: once they change (a light joins, goes, or takes a number),
/// the answer speaks of a past and goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub service: String,
    pub good: bool,
    pub text: String,
    pub lines: Vec<Line>,
}

/// The lines an answer is kept against.
pub fn lines_of(lights: &[TallyLight]) -> Vec<Line> {
    lights
        .iter()
        .map(|l| (l.letter.clone(), camera_now(l), wanted(l)))
        .collect()
}

/// Whether `note` is service `id`'s and its lights' lines have changed
/// since: then it goes.
pub fn stale(note: Option<&Note>, id: &str, now: &[Line]) -> bool {
    note.is_some_and(|n| n.service.eq_ignore_ascii_case(id) && n.lines != now)
}

impl TallyCtl {
    pub fn new() -> Self {
        TallyCtl {
            open: RwSignal::new(None),
            number: RwSignal::new(String::new()),
            busy: RwSignal::new(false),
            note: RwSignal::new(None),
        }
    }
}

/// A typed number a light takes: 1-99; `None` for anything else.
pub fn number(text: &str) -> Option<u32> {
    text.trim()
        .parse::<u32>()
        .ok()
        .filter(|n| (1..=99).contains(n))
}

/// The camera a light shows now: its `to`, or that none is connected.
pub fn camera_now(l: &TallyLight) -> String {
    match (&l.camera, l.connected) {
        (Some(c), true) => c.clone(),
        (None, true) => "none".to_owned(),
        (_, false) => "not connected".to_owned(),
    }
}

/// The camera its letter is wanted on, or `none`.
pub fn wanted(l: &TallyLight) -> String {
    l.wanted
        .map_or_else(|| "none".to_owned(), svc::tally_camera)
}

/// Who drives it: `wifi`, `cambox`, or `unknown`; one the server last saw
/// (the light is off, or names none now) says so.
pub fn driven(l: &TallyLight) -> String {
    match (&l.driven_by, l.remembered) {
        (Some(d), true) => format!("{d} (last seen)"),
        (Some(d), false) => d.clone(),
        (None, _) => "unknown".to_owned(),
    }
}

/// Service `id`'s light `letter` in the services read; `None` when it is
/// not there.
fn live(services: &[svc::Service], id: &str, letter: &str) -> Option<TallyLight> {
    services
        .iter()
        .find(|s| s.id.eq_ignore_ascii_case(id))?
        .tally_lights()
        .into_iter()
        .find(|l| l.letter == letter)
}

/// Its board and firmware: `esp32s3 · fw 10`; empty when neither is known.
pub fn board(l: &TallyLight) -> String {
    [l.board.clone(), l.fw.as_ref().map(|f| format!("fw {f}"))]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The number the dialog opens on: the wanted one, else the camera's.
pub fn start(l: &TallyLight) -> String {
    l.wanted
        .or_else(|| {
            l.camera
                .as_deref()
                .and_then(|c| c.strip_prefix("cam"))
                .and_then(number)
        })
        .map(|n| n.to_string())
        .unwrap_or_default()
}

fn url(id: &str) -> String {
    format!(
        "/api/services/{}/tally",
        String::from(js_sys::encode_uri_component(id))
    )
}

/// One light's line; a light dcontroller may set has its change button.
fn row(t: TallyCtl, id: String, l: TallyLight) -> impl IntoView {
    let change = l.settable().then(|| {
        let light = l.clone();
        view! {
            <button class="act" data-testid="tally-change" data-letter=l.letter.clone()
                on:click=move |_| {
                    // A new ask: the last answer goes.
                    t.note.set(None);
                    t.number.set(start(&light));
                    t.open.set(Some((id.clone(), light.clone())));
                }>"Change"</button>
        }
    });
    view! {
        <tr data-testid="tally-light" data-letter=l.letter.clone() data-driven=driven(&l)>
            <th scope="row">{l.letter.clone()}</th>
            <td data-testid="tally-camera">{camera_now(&l)}</td>
            <td data-testid="tally-wanted">{wanted(&l)}</td>
            <td data-testid="tally-driven">{driven(&l)}</td>
            <td data-testid="tally-board">{board(&l)}</td>
            <td>{change}</td>
        </tr>
    }
}

/// The lights of service `id`, with the last answer for it; nothing for a
/// service with no lights.
#[component]
pub fn Lights(id: String) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let t = expect_context::<TallyCtl>();
    let id = StoredValue::new(id);
    let lights = Memo::new(move |_| {
        m.services.with(|s| match s {
            Some(Ok(all)) => id.with_value(|id| {
                all.iter()
                    .find(|x| x.id.eq_ignore_ascii_case(id))
                    .map(svc::Service::tally_lights)
                    .unwrap_or_default()
            }),
            _ => Vec::new(),
        })
    });
    // The answer goes once this service's lines change after it.
    Effect::new(move |_| {
        let now = lights.with(|l| lines_of(l));
        let gone = t
            .note
            .with_untracked(|n| id.with_value(|id| stale(n.as_ref(), id, &now)));
        if gone {
            t.note.set(None);
        }
    });
    let note = move || {
        t.note
            .get()
            .filter(|n| id.with_value(|id| n.service.eq_ignore_ascii_case(id)))
            .map(|n| {
                view! {
                    <p class=if n.good { "status ok" } else { "status error" } data-testid="tally-note">{n.text}</p>
                }
            })
    };
    move || {
        let all = lights.get();
        (!all.is_empty()).then(|| {
            let rows = all
                .into_iter()
                .map(|l| row(t, id.get_value(), l))
                .collect_view();
            view! {
                <h3 class="sub">"Tally lights"</h3>
                <div class="table-wrap">
                <table class="grid tally-lights" data-testid="tally-lights">
                    <thead><tr><th>"light"</th><th>"camera"</th><th>"wanted"</th>
                        <th>"driven by"</th><th>"board"</th><th></th></tr></thead>
                    <tbody>{rows}</tbody>
                </table>
                </div>
                {note}
            }
        })
    }
}

/// The change dialog: a number 1-99, set only on "Set camN". Built again
/// only when it opens or closes (a `Memo` of its service and letter), so
/// typing keeps the focus; the field is a text the operator types (never
/// written back, so a half-typed entry stays), its light's line read live.
#[component]
pub fn Dialog() -> impl IntoView {
    let t = expect_context::<TallyCtl>();
    let m = expect_context::<MapCtl>();
    let picked = Memo::new(move |_| t.number.with(|x| number(x)));
    let set = move |_| {
        if t.busy.get_untracked() {
            return;
        }
        let (Some((id, l)), Some(n)) = (t.open.get_untracked(), picked.get_untracked()) else {
            return;
        };
        t.busy.set(true);
        spawn_local(async move {
            let ask = TallySet {
                letter: l.letter.clone(),
                number: i64::from(n),
            };
            let r = crate::scenes::post_json::<TallySet, TallySetReply>(&url(&id), &ask).await;
            let (good, text) = match r {
                Ok(r) => (r.ok, r.message),
                Err(e) => (false, format!("not set: {e}")),
            };
            crate::mappage::fetch_links(m).await;
            // The lines as read right after the answer: it stays while
            // they do.
            let lines = m.services.with_untracked(|s| match s {
                Some(Ok(all)) => all
                    .iter()
                    .find(|x| x.id.eq_ignore_ascii_case(&id))
                    .map(|s| lines_of(&s.tally_lights()))
                    .unwrap_or_default(),
                _ => Vec::new(),
            });
            t.note.set(Some(Note {
                service: id,
                good,
                text,
                lines,
            }));
            t.busy.set(false);
            t.open.set(None);
        });
    };
    let shown = Memo::new(move |_| {
        t.open
            .with(|o| o.as_ref().map(|(id, l)| (id.clone(), l.letter.clone())))
    });
    // The light as the services read says now, else as it was opened.
    let now = move || {
        let Some((id, letter)) = shown.get() else {
            return String::new();
        };
        let l = m
            .services
            .with(|s| match s {
                Some(Ok(all)) => live(all, &id, &letter),
                _ => None,
            })
            .or_else(|| {
                t.open
                    .with_untracked(|o| o.as_ref().map(|(_, l)| l.clone()))
            });
        l.map_or_else(String::new, |l| {
            format!("camera {} · wanted {}", camera_now(&l), wanted(&l))
        })
    };
    move || {
        shown.get().map(|(_, letter)| {
            view! {
                <div class="modal-back">
                    <div class="modal" role="dialog" data-testid="tally-dialog">
                        <p data-testid="tally-title">{format!("Light {letter}")}</p>
                        <p class="muted small" data-testid="tally-now">{now}</p>
                        <label for="tally-number">"Camera number (1-99)"</label>
                        <input id="tally-number" type="text" inputmode="numeric" data-testid="tally-number"
                            prop:value=t.number.get_untracked()
                            on:input=move |ev| t.number.set(event_target_value(&ev))/>
                        <div class="buttons">
                            <button data-testid="tally-cancel" prop:disabled=move || t.busy.get()
                                on:click=move |_| t.open.set(None)>"Cancel"</button>
                            <button class="primary" data-testid="tally-set"
                                prop:disabled=move || t.busy.get() || picked.get().is_none()
                                on:click=set>
                                {move || if t.busy.get() {
                                    "Setting…".to_owned()
                                } else {
                                    picked.get().map_or_else(|| "Set".to_owned(), |n| format!("Set {}", svc::tally_camera(n)))
                                }}
                            </button>
                        </div>
                    </div>
                </div>
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn light() -> TallyLight {
        TallyLight {
            letter: "B".into(),
            connected: true,
            camera: Some("cam5".into()),
            wanted: Some(3),
            driven_by: Some("wifi".into()),
            remembered: false,
            board: Some("esp32s3".into()),
            fw: Some("10".into()),
            health: Some("ok".into()),
        }
    }

    #[test]
    fn a_cambox_light_last_seen_says_so_and_offers_no_change() {
        // C switched off: the server remembers its cambox.
        let st = serde_json::json!({"set_number": "x", "wanted": {"C": 2}, "links": []});
        let s = svc::Service {
            id: "tally:9240".into(),
            status: st,
            tally_drivers: [("C".to_owned(), "cambox".to_owned())].into(),
            ..svc::Service::default()
        };
        let c = live(std::slice::from_ref(&s), "TALLY:9240", "C").unwrap();
        assert_eq!(
            (camera_now(&c), driven(&c)),
            ("not connected".to_owned(), "cambox (last seen)".to_owned())
        );
        assert!(!c.settable(), "no Change for it");
        assert_eq!(live(std::slice::from_ref(&s), "other:1", "C"), None);
        assert_eq!(live(std::slice::from_ref(&s), "tally:9240", "Q"), None);
    }

    #[test]
    fn a_light_line_shows_its_values_in_a_few_words() {
        let l = light();
        assert_eq!(
            (camera_now(&l), wanted(&l), driven(&l), board(&l)),
            (
                "cam5".to_owned(),
                "cam3".to_owned(),
                "wifi".to_owned(),
                "esp32s3 · fw 10".to_owned()
            )
        );
        // A wanted letter with no light: not connected, nothing known.
        let off = TallyLight {
            letter: "A".into(),
            wanted: Some(7),
            ..TallyLight::default()
        };
        assert_eq!(
            (camera_now(&off), wanted(&off), driven(&off), board(&off)),
            (
                "not connected".to_owned(),
                "cam7".to_owned(),
                "unknown".to_owned(),
                String::new()
            )
        );
        let no_number = TallyLight {
            camera: None,
            wanted: None,
            board: None,
            ..light()
        };
        assert_eq!(
            (
                camera_now(&no_number),
                wanted(&no_number),
                board(&no_number)
            ),
            ("none".to_owned(), "none".to_owned(), "fw 10".to_owned())
        );
    }

    #[test]
    fn an_answer_goes_once_its_services_lines_change() {
        let b = light();
        let lines = lines_of(std::slice::from_ref(&b));
        assert_eq!(
            lines,
            [("B".to_owned(), "cam5".to_owned(), "cam3".to_owned())]
        );
        let note = Note {
            service: "tally:9240".into(),
            good: true,
            text: "set and read back: light B shows cam3".into(),
            lines: lines.clone(),
        };
        // The same lines (a poll, a driver that changed): it stays.
        let driver = TallyLight {
            driven_by: Some("cambox".into()),
            ..light()
        };
        assert!(!stale(
            Some(&note),
            "TALLY:9240",
            &lines_of(std::slice::from_ref(&driver))
        ));
        // A camera or a wanted number moved: it goes.
        let moved = TallyLight {
            camera: Some("cam3".into()),
            ..light()
        };
        assert!(stale(
            Some(&note),
            "tally:9240",
            &lines_of(std::slice::from_ref(&moved))
        ));
        let off = TallyLight {
            connected: false,
            ..light()
        };
        assert!(stale(
            Some(&note),
            "tally:9240",
            &lines_of(std::slice::from_ref(&off))
        ));
        // Another service's lines say nothing of it; no answer, nothing.
        assert!(!stale(Some(&note), "other:80", &[]));
        assert!(!stale(None, "tally:9240", &[]));
    }

    #[test]
    fn the_dialog_takes_a_number_from_1_to_99_and_opens_on_the_wanted_one() {
        assert_eq!(number(" 3 "), Some(3));
        assert_eq!(number("99"), Some(99));
        for bad in ["", "0", "100", "-1", "3.5", "cam3", "x"] {
            assert_eq!(number(bad), None, "{bad:?}");
        }
        assert_eq!(start(&light()), "3");
        let unwanted = TallyLight {
            wanted: None,
            ..light()
        };
        assert_eq!(start(&unwanted), "5", "the camera it shows");
        let nothing = TallyLight {
            letter: "Q".into(),
            ..TallyLight::default()
        };
        assert_eq!(start(&nothing), "");
    }
}
