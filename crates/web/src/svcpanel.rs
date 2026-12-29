//! A rig service's panel on the Map (#197): its health, problems and status
//! fields, and its settings form drawn from its schema (`svcform.rs`). A
//! save is explicit: a dialog lists the changed fields, then the server
//! sends it with the ETag it was read with, reads it back and logs it. A
//! refusal (412 stale, 400 a field) shows in the service's own words.
//!
//! The form's state lives in [`SvcCtl`] (a context), not in the component,
//! so an answer that comes back after the detail was drawn again still
//! lands; the settings are read again each time the service is chosen.

use std::collections::{BTreeMap, BTreeSet};

use leptos::prelude::*;
use leptos::task::spawn_local;
use mcontrol_api::service::{self as svc, Changed, ServiceForm, ServiceSave, ServiceSaved};
use serde_json::Value;

use crate::mappage::MapCtl;
use crate::pages;
use crate::svcform::{self, Field, Kind};

/// The settings form of the service shown, and its save.
#[derive(Clone, Copy)]
pub struct SvcCtl {
    /// The service whose form was read, and what it answered.
    pub form: RwSignal<Option<(String, Result<ServiceForm, String>)>>,
    /// The config as edited.
    pub draft: RwSignal<Value>,
    /// Inputs that do not read as their field's value: the field's key and
    /// why.
    pub bad: RwSignal<BTreeMap<String, String>>,
    /// The changes the confirm dialog asks about.
    pub ask: RwSignal<Option<Vec<Changed>>>,
    pub busy: RwSignal<bool>,
    /// The last save's or check's words, and whether they are good news.
    pub note: RwSignal<Option<(bool, String)>>,
    /// The services (ids, lower case) last read to serve no settings
    /// (#202): their Settings part stays away while they are read again.
    pub none: RwSignal<BTreeSet<String>>,
}

impl SvcCtl {
    pub fn new() -> Self {
        SvcCtl {
            form: RwSignal::new(None),
            draft: RwSignal::new(Value::Null),
            bad: RwSignal::new(BTreeMap::new()),
            ask: RwSignal::new(None),
            busy: RwSignal::new(false),
            note: RwSignal::new(None),
            none: RwSignal::new(BTreeSet::new()),
        }
    }
}

fn url(id: &str) -> String {
    format!(
        "/api/services/{}/config",
        String::from(js_sys::encode_uri_component(id))
    )
}

/// Reads the service's config, schema and picker lists; the draft starts
/// from the config read.
pub fn load(c: SvcCtl, id: String) {
    c.form.set(Some((id.clone(), Err("reading".to_owned()))));
    spawn_local(async move {
        let r = pages::get_json::<ServiceForm>(&url(&id)).await;
        if c.form
            .with_untracked(|f| f.as_ref().map(|f| f.0 != id).unwrap_or(true))
        {
            return;
        }
        c.draft
            .set(r.as_ref().ok().map_or(Value::Null, |f| f.config.clone()));
        c.bad.set(BTreeMap::new());
        let none = r.as_ref().is_ok_and(|f| f.none);
        let key = id.to_ascii_lowercase();
        if c.none.with_untracked(|n| n.contains(&key) != none) {
            c.none.update(|n| {
                if none {
                    n.insert(key);
                } else {
                    n.remove(&key);
                }
            });
        }
        c.form.set(Some((id, r)));
    });
}

async fn send(id: &str, body: &ServiceSave) -> Result<ServiceSaved, String> {
    let res = gloo_net::http::Request::put(&url(id))
        .json(body)
        .map_err(|e| e.to_string())?
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.ok() {
        return Err(format!("server answered {}", res.status()));
    }
    res.json().await.map_err(|e| e.to_string())
}

/// A change's name: its field's label when the schema names it.
fn label_of(fields: &[Field], c: &Changed) -> String {
    fields
        .iter()
        .find(|f| f.path == c.keys)
        .map_or_else(|| c.path.clone(), |f| f.label.clone())
}

/// One field's input, bound to the draft. A change re-checks the nested
/// pickers that pick by it (`svcform::settle`, among `all`). In a section
/// it is named by its own title; in a table's cell (`cell`) its column and
/// row name it, so only its unit stands beside it (#213).
fn input(
    c: SvcCtl,
    f: Field,
    all: StoredValue<Vec<Field>>,
    sources: StoredValue<Value>,
    cell: bool,
) -> impl IntoView {
    let key = f.key();
    let path = f.path.clone();
    let field = StoredValue::new(f.clone());
    let now = move || {
        c.draft
            .with(|d| field.with_value(|f| svcform::shown_as(f, svc::get(d, &path))))
    };
    let set = move |text: String| {
        let f = field.get_value();
        match svcform::parse(&f, &text) {
            Ok(v) => {
                c.draft.update(|d| {
                    // A port with no screen yet gets its whole screen (#227).
                    svcform::put(&f, d, v);
                    all.with_value(|all| {
                        sources.with_value(|src| svcform::settle(all, src, d, &f.key()))
                    });
                });
                c.bad.update(|b| {
                    b.remove(&f.key());
                });
            }
            Err(e) => c.bad.update(|b| {
                b.insert(f.key(), e);
            }),
        }
    };
    let k = key.clone();
    // Its name for a screen reader in a table's cell, which has no label of
    // its own (its row and column name it on screen): its change-list name
    // and its unit. In a section its visible label names it.
    let name = cell.then(|| match &f.unit {
        Some(u) => format!("{} ({u})", f.label),
        None => f.label.clone(),
    });
    let body = match &f.kind {
        Kind::Bool => view! {
            <input type="checkbox" data-testid="svc-input" data-path=key.clone() aria-label=name.clone()
                prop:checked=move || now() == "true"
                // A row the config lacks says neither on nor off (#227).
                prop:indeterminate=move || c.draft.with(|d| field.with_value(|f| svcform::absent(f, d)))
                on:change=move |ev| set(event_target_checked(&ev).to_string())/>
        }
        .into_any(),
        Kind::Choice(_) | Kind::Picker(_) | Kind::Nested(_) => {
            // Drawn again on every draft change: a nested picker's list
            // follows its parents' values.
            let opts = move || {
                let cur = now();
                let f = field.get_value();
                let listed = c.draft.with(|d| {
                    all.with_value(|all| {
                        sources
                            .with_value(|src| svcform::listed(&f, all, src, d).unwrap_or_default())
                    })
                });
                let empty = svcform::empty_name(&f);
                svcform::choices(&f, listed, &cur)
                    .into_iter()
                    .map(|o| {
                        let on = o == cur;
                        let text = if o.is_empty() {
                            empty.to_owned()
                        } else {
                            o.clone()
                        };
                        // The property, not only the attribute: an option the
                        // operator picked once ignores its attribute, and
                        // `settle` can move the value under it.
                        view! { <option value=o selected=on prop:selected=on>{text}</option> }
                    })
                    .collect_view()
            };
            view! {
                <select data-testid="svc-input" data-path=key.clone() aria-label=name.clone()
                    on:change=move |ev| set(event_target_value(&ev))>{opts}</select>
            }
            .into_any()
        }
        Kind::Number { integer } => {
            let step = if *integer { "1" } else { "any" };
            view! {
                <input type="number" step=step data-testid="svc-input" data-path=key.clone() aria-label=name.clone()
                    min=f.min.map(|x| x.to_string()) max=f.max.map(|x| x.to_string())
                    prop:value=now on:change=move |ev| set(event_target_value(&ev))/>
            }
            .into_any()
        }
        Kind::Text | Kind::Numbers { .. } | Kind::Json => view! {
            <input type="text" data-testid="svc-input" data-path=key.clone() aria-label=name.clone()
                prop:value=now on:change=move |ev| set(event_target_value(&ev))/>
        }
        .into_any(),
    };
    let hint = if f.hint.is_empty() {
        f.label.clone()
    } else {
        f.hint.clone()
    };
    let error = move || {
        c.bad.with(|b| b.get(&k).cloned()).map(|e| {
            view! { <span class="err small" data-testid="svc-field-error">{e}</span> }
        })
    };
    if cell {
        return view! {
            <span class="svc-cell" title=hint>
                {body}
                {f.unit.clone().map(|u| view! { <span class="unit">{u}</span> })}
                {error}
            </span>
        }
        .into_any();
    }
    let unit = f
        .unit
        .clone()
        .map(|u| format!(" ({u})"))
        .unwrap_or_default();
    view! {
        <label class="svc-field" title=hint>
            <span>{f.title.clone()}{unit}</span>
            {body}
            {error}
        </label>
    }
    .into_any()
}

/// A map item's row that the config lacks (#227: a port with no screen).
const ABSENT_HOVER: &str = "Not in the config: a change adds it with the service's defaults";

/// The form in sections (#213): an object's title once as its head, its
/// fields by their own titles; a group of items with the same fields as a
/// table, a row per item and a column per field, each object inside an
/// item named once above its columns (#227).
fn sections(
    c: SvcCtl,
    schema: &Value,
    config: &Value,
    all: StoredValue<Vec<Field>>,
    sources: StoredValue<Value>,
) -> impl IntoView + use<> {
    svcform::groups::sections(schema, config)
        .into_iter()
        .map(|sec| {
            let head = (!sec.head.is_empty()).then(|| {
                view! { <h4 class="svc-section-head" data-testid="svc-section-head">{sec.head.clone()}</h4> }
            });
            let body = match sec.body {
                svcform::groups::Body::Fields(fs) => view! {
                    <div class="svc-fields">
                        {fs.into_iter().map(|f| input(c, f, all, sources, false)).collect_view()}
                    </div>
                }
                .into_any(),
                svcform::groups::Body::Table(t) => {
                    let grouped = !t.heads.is_empty();
                    let heads = grouped.then(|| {
                        view! {
                            <tr class="svc-table-groups"><th></th>{t.heads.into_iter().map(|(h, n)| {
                                let id = (!h.is_empty()).then_some("svc-table-group");
                                view! { <th colspan=n data-testid=id>{h}</th> }
                            }).collect_view()}</tr>
                        }
                    });
                    view! {
                        <div class="table-wrap">
                        <table class="grid svc-table" class:grouped=grouped data-testid="svc-table">
                            <thead>{heads}<tr><th></th>{t.columns.into_iter().map(|h| view! { <th>{h}</th> }).collect_view()}</tr></thead>
                            <tbody>{t.rows.into_iter().map(|r| {
                                // The row's map item missing from the draft
                                // reads empty, said by its head's hover.
                                let item = r.item.clone();
                                let absent = move || {
                                    item.as_ref().is_some_and(|p| c.draft.with(|d| svcform::missing(d, p)))
                                };
                                view! {
                                    <tr>
                                        <th scope="row" class:absent=absent.clone()
                                            title=move || absent().then_some(ABSENT_HOVER)>{r.title}</th>
                                        {r.cells.into_iter().map(|f| view! { <td>{input(c, f, all, sources, true)}</td> }).collect_view()}
                                    </tr>
                                }
                            }).collect_view()}</tbody>
                        </table>
                        </div>
                    }
                    .into_any()
                }
            };
            view! { <section class="svc-section">{head}{body}</section> }
        })
        .collect_view()
}

/// The legs part (#198): a row per leg the service reports, the chosen one
/// marked; each row chooses its leg on the Map. With `only`, that leg's
/// row alone (a leg's own panel, #213).
fn legs(
    s: &svc::Service,
    chosen: Option<&str>,
    only: bool,
    video: Option<&mcontrol_api::VideoReport>,
    services: &[svc::Service],
) -> Option<impl IntoView + use<>> {
    let all: Vec<svc::Link> = s
        .links()
        .into_iter()
        .filter(|l| !only || chosen == Some(l.id.as_str()))
        .collect();
    if all.is_empty() {
        return None;
    }
    // A weak tally lamp is warn here as on its line (#265).
    let lamps = s.lamps().unwrap_or_default();
    let rows = all
        .into_iter()
        .map(|l| {
            let on = chosen == Some(l.id.as_str());
            // A camera's JPEG XS leg opens the video line it is (#289).
            let hash = crate::services::leg_hash(video, services, s, &l);
            let (st, weak) = crate::services::leg_now(video, services, s, &lamps, &l);
            let state = if l.off { "off" } else { st.class() };
            let chip = match state {
                "unknown" | "off" => "chip none".to_owned(),
                st => format!("chip {st}"),
            };
            let problems = weak
                .into_iter()
                .chain(l.problems.iter().cloned())
                .collect::<Vec<_>>()
                .join("; ");
            let way = l.way();
            view! {
                <tr class=if on { "sel" } else { "" } data-testid="svc-leg" data-leg=l.id.clone()
                    data-state=state>
                    <th><a href=hash data-testid="svc-leg-open">{l.id.clone()}</a></th>
                    <td>{l.to.clone()}</td>
                    <td>{l.kind.clone()}</td>
                    <td>{way}</td>
                    <td><span class=chip>{state}</span></td>
                    <td>{l.detail.clone()}</td>
                    <td>{problems}</td>
                </tr>
            }
        })
        .collect_view();
    Some(view! {
        <div class="table-wrap">
        <table class="grid svc-legs" data-testid="svc-legs">
            <thead><tr><th>"leg"</th><th>"to"</th><th>"kind"</th><th>"way"</th>
                <th>"health"</th><th>"values"</th><th>"problems"</th></tr></thead>
            <tbody>{rows}</tbody>
        </table>
        </div>
    })
}

/// A status field's value: its text, or an object's fields as a small list
/// of labels and values (#213).
fn shown(v: svc::Shown) -> AnyView {
    match v {
        svc::Shown::Value(t) => t.into_any(),
        svc::Shown::List(items) => view! {
            <dl class="svc-kv" data-testid="svc-status-list">
                {items.into_iter().map(|(k, v)| view! { <dt>{k}</dt><dd>{v}</dd> }).collect_view()}
            </dl>
        }
        .into_any(),
    }
}

/// The status part: health, problems, the service's own fields, its legs
/// (the tables of a service's panel on the Map, #213).
#[component]
pub fn Status(id: String, leg: Option<String>) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let id = StoredValue::new(id);
    let leg = StoredValue::new(leg);
    let now = move || {
        m.services.with(|s| match s {
            Some(Ok(all)) => all
                .iter()
                .find(|x| x.id.eq_ignore_ascii_case(&id.get_value()))
                .cloned(),
            _ => None,
        })
    };
    move || {
        let Some(s) = now() else {
            return view! { <p class="status" data-testid="svc-gone">"not configured on this box"</p> }
                .into_any();
        };
        // Its health, app and why are the panel's state, words and Health
        // tile (#213: one layout), not said again here.
        let problems = (!s.problems.is_empty()).then(|| {
            view! {
                <ul class="svc-problems" data-testid="svc-problems">
                    {s.problems.iter().map(|p| view! { <li>{p.clone()}</li> }).collect_view()}
                </ul>
            }
        });
        let rows = s.own_fields();
        let table = (!rows.is_empty()).then(|| {
            view! {
                <div class="table-wrap">
                <table class="grid svc-status" data-testid="svc-status">
                    <tbody>{rows.into_iter().map(|(k, v)| view! {
                        <tr><th scope="row">{k}</th><td>{shown(v)}</td></tr>
                    }).collect_view()}</tbody>
                </table>
                </div>
            }
        });
        // A camera's JPEG XS leg opens the video line it is (#289), as the
        // report read now says.
        let legs = m.video.with(|v| {
            let v = v.as_ref().and_then(|v| v.as_ref().ok());
            m.services.with(|all| {
                let all = all
                    .as_ref()
                    .and_then(|a| a.as_ref().ok())
                    .map_or(&[][..], |a| a.as_slice());
                leg.with_value(|l| legs(&s, l.as_deref(), false, v, all))
            })
        });
        view! {
            <div class="svc-panel" data-testid="svc-panel" data-service=s.id.clone()>
                {problems}
                {legs}
                {table}
            </div>
        }
        .into_any()
    }
}

/// The confirm dialog: every changed field, before and after.
#[component]
fn Confirm(id: String, fields: Vec<Field>) -> impl IntoView {
    let c = expect_context::<SvcCtl>();
    let id = StoredValue::new(id);
    let fields = StoredValue::new(fields);
    let save = move |_| {
        let id = id.get_value();
        let etag = c.form.with_untracked(|f| {
            f.as_ref()
                .and_then(|(_, r)| r.as_ref().ok())
                .and_then(|f| f.etag.clone())
                .unwrap_or_default()
        });
        let body = ServiceSave {
            config: c.draft.get_untracked(),
            etag,
        };
        c.busy.set(true);
        spawn_local(async move {
            match send(&id, &body).await {
                // The service took it: the form shows what was read back,
                // with its new ETag, even when that differs from the ask.
                Ok(r) if r.sent && !r.config.is_null() => {
                    c.draft.set(r.config.clone());
                    c.form.update(|f| {
                        if let Some((_, Ok(form))) = f {
                            form.config = r.config.clone();
                            form.etag = r.etag.clone();
                        }
                    });
                    c.note.set(Some((r.ok, r.message)));
                }
                // A refusal keeps the draft and the ETag it was read with:
                // "Read again" takes what the service holds now.
                Ok(r) => c.note.set(Some((false, r.message))),
                Err(e) => c.note.set(Some((false, format!("not saved: {e}")))),
            }
            c.ask.set(None);
            c.busy.set(false);
        });
    };
    move || {
        c.ask.get().map(|list| {
            let busy = c.busy.get();
            let none = list.is_empty().then(|| {
                view! { <li data-testid="svc-change">"no field changed, all are sent again"</li> }
            });
            let rows = fields.with_value(|f| {
                list.iter()
                    .map(|ch| {
                        let name = label_of(f, ch);
                        view! {
                            <li data-testid="svc-change">
                                {format!("{name}: {} → {}", ch.before, ch.after)}
                            </li>
                        }
                    })
                    .collect_view()
            });
            view! {
                <div class="modal-back">
                    <div class="modal" role="dialog" data-testid="svc-confirm">
                        <p>{format!("Save to {}:", id.get_value())}</p>
                        <ul class="svc-changes">{none}{rows}</ul>
                        <div class="buttons">
                            <button data-testid="svc-confirm-cancel" disabled=busy
                                on:click=move |_| c.ask.set(None)>"Cancel"</button>
                            <button class="primary" data-testid="svc-confirm-save" disabled=busy
                                on:click=save>{if busy { "Saving…" } else { "Save" }}</button>
                        </div>
                    </div>
                </div>
            }
        })
    }
}

/// Whether service `id`'s Settings part shows (#202): not for a service
/// that serves no settings, as its last read said (`known_none`) or the
/// form read for it says.
pub fn settings_shown(
    form: Option<&(String, Result<ServiceForm, String>)>,
    id: &str,
    known_none: bool,
) -> bool {
    let read_none =
        form.is_some_and(|(of, r)| of.eq_ignore_ascii_case(id) && r.as_ref().is_ok_and(|f| f.none));
    !(known_none || read_none)
}

/// Whether settings nobody changed are sent too (#434): while the service
/// says a trouble, since one of a damaged file goes only with a save.
pub fn resent(s: Option<&svc::Service>) -> bool {
    s.is_some_and(|s| {
        s.error.is_none() && (!s.problems.is_empty() || s.health.as_deref() != Some("ok"))
    })
}

/// The settings part: the form, Save and Read again (the actions of a
/// service's panel on the Map, #213); nothing for a service that serves no
/// settings (#202).
#[component]
pub fn Settings(id: String) -> impl IntoView {
    let c = expect_context::<SvcCtl>();
    let m = expect_context::<MapCtl>();
    let shown = {
        let id = id.clone();
        let key = id.to_ascii_lowercase();
        Memo::new(move |_| {
            let known = c.none.with(|n| n.contains(&key));
            c.form.with(|f| settings_shown(f.as_ref(), &id, known))
        })
    };
    let id = StoredValue::new(id);
    // Read whenever the service is chosen: the detail draws this part
    // again only when the choice changes, never on a poll.
    c.note.set(None);
    c.ask.set(None);
    load(c, id.get_value());
    let reload = move |_| {
        c.note.set(None);
        load(c, id.get_value());
    };
    let save = move |_| {
        let bad = c
            .bad
            .with_untracked(|b| b.values().cloned().collect::<Vec<_>>());
        if !bad.is_empty() {
            c.note.set(Some((false, bad.join("; "))));
            return;
        }
        let before = c.form.with_untracked(|f| {
            f.as_ref()
                .and_then(|(_, r)| r.as_ref().ok())
                .map(|f| f.config.clone())
        });
        let Some(before) = before else { return };
        let list = c.draft.with_untracked(|d| svc::diff(&before, d));
        let again = m.services.with_untracked(|s| {
            let all = s.as_ref().and_then(|r| r.as_ref().ok());
            id.with_value(|id| {
                resent(all.and_then(|a| a.iter().find(|x| x.id.eq_ignore_ascii_case(id))))
            })
        });
        if list.is_empty() && !again {
            c.note.set(Some((true, "nothing changed".to_owned())));
        } else {
            c.note.set(None);
            c.ask.set(Some(list));
        }
    };
    let body = move || {
        c.form.with(|f| match f {
            None => ().into_any(),
            Some((_, Err(e))) if e == "reading" => {
                view! { <p class="status" data-testid="svc-reading">"Reading the settings…"</p> }.into_any()
            }
            Some((_, Err(e))) => view! {
                <p class="status error" data-testid="svc-form-error">{format!("not read: {e}")}</p>
            }
            .into_any(),
            Some((_, Ok(form))) if !form.ok => view! {
                <p class="status error" data-testid="svc-form-error">{form.message.clone()}</p>
            }
            .into_any(),
            Some((_, Ok(form))) => {
                let fields = svcform::fields(&form.schema, &form.config);
                let errors = (!form.sources_errors.is_empty()).then(|| {
                    view! {
                        <p class="status warn small" data-testid="svc-sources-errors"
                            title="What the service could not list">{form.sources_errors.join("; ")}</p>
                    }
                });
                let all = StoredValue::new(fields.clone());
                let sources = StoredValue::new(form.sources.clone());
                let inputs = sections(c, &form.schema, &form.config, all, sources);
                view! {
                    {errors}
                    <div class="svc-form" data-testid="svc-form">{inputs}</div>
                    <Confirm id=id.get_value() fields=fields/>
                }
                .into_any()
            }
        })
    };
    move || {
        shown.get().then(|| view! {
            <h3 class="sub">"Settings"</h3>
            {body}
            <p class="actions">
                <button class="primary" data-testid="svc-save" on:click=save
                    title="Lists the changed fields to confirm, then sends them">"Save"</button>
                <button data-testid="svc-reload" on:click=reload
                    title="Drops the edits and reads what the service holds now">"Read again"</button>
            </p>
            {move || c.note.get().map(|(good, text)| view! {
                <p class=if good { "status ok" } else { "status error" } data-testid="svc-note">{text}</p>
            })}
        })
    }
}

/// A leg's own table (#198, #213): its row only — what it reaches, how,
/// which way, its health, values and problems — never its service's
/// settings, which are its service's panel's.
#[component]
pub fn LegRow(service: String, id: String) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let service = StoredValue::new(service);
    let id = StoredValue::new(id);
    move || {
        let s = m.services.with(|s| match s {
            Some(Ok(all)) => all
                .iter()
                .find(|x| x.id.eq_ignore_ascii_case(&service.get_value()))
                .cloned(),
            _ => None,
        });
        match s {
            None => {
                view! { <p class="status" data-testid="svc-gone">"not configured on this box"</p> }
                    .into_any()
            }
            Some(s) => {
                let row = m.video.with(|v| {
                    let v = v.as_ref().and_then(|v| v.as_ref().ok());
                    m.services.with(|all| {
                        let all = all
                            .as_ref()
                            .and_then(|a| a.as_ref().ok())
                            .map_or(&[][..], |a| a.as_slice());
                        id.with_value(|id| legs(&s, Some(id), true, v, all))
                    })
                });
                view! { <div data-testid="svc-leg-part" data-service=s.id.clone()>{row}</div> }
                    .into_any()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_service_that_serves_no_settings_has_no_settings_part() {
        let form = |none: bool| ServiceForm {
            ok: !none,
            none,
            ..ServiceForm::default()
        };
        let read = |id: &str, f: Result<ServiceForm, String>| Some((id.to_owned(), f));
        // A form read with settings, or an error, or nothing read yet: shown.
        assert!(settings_shown(
            read("tally:9240", Ok(form(false))).as_ref(),
            "tally:9240",
            false
        ));
        assert!(settings_shown(
            read("tally:9240", Err("reading".into())).as_ref(),
            "tally:9240",
            false
        ));
        assert!(settings_shown(None, "tally:9240", false));
        // Its read says none (the id's case aside): not shown.
        assert!(!settings_shown(
            read("TALLY:9240", Ok(form(true))).as_ref(),
            "tally:9240",
            false
        ));
        // Known to serve none while it is read again: not shown.
        assert!(!settings_shown(
            read("tally:9240", Err("reading".into())).as_ref(),
            "tally:9240",
            true
        ));
        // Another service's "none" says nothing about this one.
        assert!(settings_shown(
            read("other:80", Ok(form(true))).as_ref(),
            "tally:9240",
            false
        ));
    }
}
