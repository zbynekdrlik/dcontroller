//! Every control used in the app (#200, airuleset web-frontend "UI usage
//! data drives UI layout"): one listener on the document, installed once,
//! records each click on a control, each change of a field and each chart
//! zoom by the control's `data-testid` and, where it is a choice, the value
//! chosen (`map-range` + `1 h`). Nothing per control: a new control is
//! counted the day it ships (`testids.rs` fails on an interactive element
//! with no `data-testid`). The uses are queued and sent together every
//! [`FLUSH`] to `POST /api/usage/controls`, so typing or dragging never
//! floods the server; a field's text is never sent, only that it changed.
//! An automated browser marks what it sends `automated`, and the server
//! keeps none of it (#223, songplayer's two rules): one with
//! `navigator.webdriver` (every Playwright run), or one whose localStorage
//! holds [`NO_USAGE_KEY`] (a browser that hides webdriver, as the
//! post-deploy read-back's Playwright MCP does: it sets the key first).

use std::cell::RefCell;
use std::time::Duration;

use dcontroller_api::ControlEvent;
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{Element, Event};

/// How often the queued uses are sent.
pub const FLUSH: Duration = Duration::from_secs(2);
/// The most uses held while the server does not take them; older ones go.
pub const QUEUE_MAX: usize = 200;
/// The longest value kept (a choice's label).
pub const VALUE_MAX: usize = 40;

/// The elements a click on is a use: the standard controls, and an element
/// whose own click handler makes it one (it carries `data-use`).
pub const INTERACTIVE: &str =
    "button, a[href], input, select, textarea, summary, [role=button], [role=tab], [data-use]";

/// What the page knows of the element used, read from the DOM.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Used {
    /// Lower-case tag name.
    pub tag: String,
    /// `type` of an input.
    pub input_type: String,
    /// Its class list as written.
    pub class: String,
    pub role: String,
    /// `data-value`, `data-range` if set.
    pub data_value: Option<String>,
    pub data_range: Option<String>,
    /// `aria-pressed` of a toggle, before the click moves it.
    pub pressed: Option<String>,
    /// Its visible text, trimmed.
    pub text: String,
    /// A select's value, a checkbox's checked state.
    pub value: String,
    pub checked: bool,
}

/// Whether the element is a choice among several: its value is recorded.
fn is_choice(u: &Used) -> bool {
    u.data_value.is_some()
        || u.data_range.is_some()
        || u.pressed.is_some()
        || u.role == "tab"
        || u.class.split_whitespace().any(|c| c == "seg")
        || u.tag == "select"
        || (u.tag == "input" && matches!(u.input_type.as_str(), "checkbox" | "radio"))
}

/// The value a use records: the choice's label (`1 h`), a select's value,
/// a checkbox's `on`/`off`; empty for a plain action and for typed text.
pub fn value_of(u: &Used) -> String {
    if !is_choice(u) {
        return String::new();
    }
    let v = if let Some(v) = &u.data_value {
        v.clone()
    } else if let Some(p) = &u.pressed {
        // A toggle: the state the click turns it to.
        if p == "true" { "off" } else { "on" }.to_owned()
    } else if u.tag == "select" {
        u.value.clone()
    } else if u.tag == "input" && u.input_type == "checkbox" {
        if u.checked { "on" } else { "off" }.to_owned()
    } else if u.tag == "input" && u.input_type == "radio" {
        u.value.clone()
    } else {
        u.text.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    v.chars().take(VALUE_MAX).collect()
}

/// Whether a click on this element is its use. A field's use is its
/// change (a click into a text box, or a checkbox's click before its
/// change, would count it twice).
pub fn click_counts(u: &Used) -> bool {
    match u.tag.as_str() {
        "select" | "textarea" => false,
        "input" => matches!(u.input_type.as_str(), "button" | "submit" | "reset"),
        _ => true,
    }
}

/// The queue of uses not sent yet; a full queue drops its oldest.
pub fn push(queue: &mut Vec<ControlEvent>, e: ControlEvent) {
    if queue.len() >= QUEUE_MAX {
        queue.remove(0);
    }
    queue.push(e);
}

thread_local! {
    static QUEUE: RefCell<Vec<ControlEvent>> = const { RefCell::new(Vec::new()) };
    /// Automated, read once ([`excluded`]).
    static AUTOMATED: bool = excluded(webdriver(), no_usage_key().as_deref());
}

/// The localStorage key that marks a browser's uses as automated (any
/// value): a check run in a browser that does not say `navigator.webdriver`.
pub const NO_USAGE_KEY: &str = "dc_no_usage";

/// Whether a page's uses are automated: `navigator.webdriver`, or
/// [`NO_USAGE_KEY`] set.
pub fn excluded(webdriver: bool, no_usage: Option<&str>) -> bool {
    webdriver || no_usage.is_some()
}

/// [`NO_USAGE_KEY`]'s value, if it is set (a browser without storage, or
/// one that refuses it, has none).
fn no_usage_key() -> Option<String> {
    window()
        .local_storage()
        .ok()
        .flatten()?
        .get_item(NO_USAGE_KEY)
        .ok()
        .flatten()
}

/// `navigator.webdriver === true`: an automated browser (#223).
fn webdriver() -> bool {
    let get = |o: &wasm_bindgen::JsValue, k: &str| js_sys::Reflect::get(o, &k.into()).ok();
    get(&js_sys::global(), "navigator")
        .and_then(|n| get(&n, "webdriver"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

/// This page runs in an automated browser: what it sends is marked so.
pub fn automated() -> bool {
    AUTOMATED.with(|a| *a)
}

fn read(el: &Element) -> Used {
    let attr = |k: &str| el.get_attribute(k);
    let input = el.dyn_ref::<web_sys::HtmlInputElement>();
    let select = el.dyn_ref::<web_sys::HtmlSelectElement>();
    Used {
        tag: el.tag_name().to_ascii_lowercase(),
        input_type: input.map(|i| i.type_()).unwrap_or_default(),
        class: attr("class").unwrap_or_default(),
        role: attr("role").unwrap_or_default(),
        data_value: attr("data-value"),
        data_range: attr("data-range"),
        pressed: attr("aria-pressed"),
        text: el.text_content().unwrap_or_default().trim().to_owned(),
        value: input
            .map(|i| i.value())
            .or_else(|| select.map(|s| s.value()))
            .unwrap_or_default(),
        checked: input.is_some_and(|i| i.checked()),
    }
}

/// The control a use is counted under: a `data-use` element (a schema, a
/// row) counts the nearest `data-testid` inside it on the way to what was
/// hit (a box, a line); any other control its own or its nearest
/// container's.
fn control_of(hit: &Element, el: &Element) -> Option<String> {
    let id = |e: &Element| e.closest("[data-testid]").ok().flatten();
    let found = if el.has_attribute("data-use") {
        id(hit).filter(|t| el.contains(Some(t))).or_else(|| id(el))
    } else {
        id(el)
    }?;
    let testid = found.get_attribute("data-testid")?;
    control_name(&testid, found.get_attribute("data-path").as_deref())
}

/// A control's name: its `data-testid`, and a form field's `data-path`
/// after it (`svc-input/ndi.source`), so one testid shared by the fields
/// of a form still counts each field on its own.
pub fn control_name(testid: &str, path: Option<&str>) -> Option<String> {
    if testid.is_empty() {
        return None;
    }
    Some(match path.filter(|p| !p.is_empty()) {
        Some(p) => format!("{testid}/{p}"),
        None => testid.to_owned(),
    })
}

fn view_now() -> String {
    let hash = window().location().hash().unwrap_or_default();
    crate::changes::use_parts(&hash).0
}

fn record(control: String, value: String, kind: &str) {
    let e = ControlEvent {
        view: view_now(),
        control,
        value,
        kind: kind.to_owned(),
    };
    QUEUE.with(|q| push(&mut q.borrow_mut(), e));
}

fn on_click(ev: &Event) {
    let Some(hit) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
        return;
    };
    let Ok(Some(el)) = hit.closest(INTERACTIVE) else {
        return;
    };
    let u = read(&el);
    if !click_counts(&u) {
        return;
    }
    if let Some(control) = control_of(&hit, &el) {
        record(control, value_of(&u), "click");
    }
}

fn on_change(ev: &Event) {
    let Some(el) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
        return;
    };
    if let Some(control) = control_of(&el, &el) {
        record(control, value_of(&read(&el)), "change");
    }
}

/// A chart's zoom or unzoom (`charts.js` sends them on the chart).
fn on_zoom(ev: &Event, kind: &'static str) {
    let Some(el) = ev.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
        return;
    };
    if let Some(control) = control_of(&el, &el) {
        record(control, String::new(), kind);
    }
}

/// Sends what is queued; a failure costs the batch, only logged.
fn flush() {
    let events = QUEUE.with(|q| std::mem::take(&mut *q.borrow_mut()));
    if events.is_empty() {
        return;
    }
    let n = events.len();
    let body = match serde_json::to_string(&dcontroller_api::ControlEvents {
        events,
        automated: automated(),
    }) {
        Ok(b) => b,
        Err(e) => {
            leptos::logging::log!("usage: {n} controls not encoded: {e}");
            return;
        }
    };
    // keepalive: a batch sent as the page goes away still arrives.
    let init = web_sys::RequestInit::new();
    init.set_method("POST");
    let _ = js_sys::Reflect::set(&init, &"keepalive".into(), &true.into());
    init.set_body(&body.into());
    let headers = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&headers, &"Content-Type".into(), &"application/json".into());
    init.set_headers(&headers);
    let req = match web_sys::Request::new_with_str_and_init("/api/usage/controls", &init) {
        Ok(r) => gloo_net::http::Request::from(r),
        Err(e) => {
            leptos::logging::log!("usage: {n} controls not sent: {e:?}");
            return;
        }
    };
    spawn_local(async move {
        match req.send().await {
            Ok(r) if r.ok() => {}
            Ok(r) => leptos::logging::log!("usage: {n} controls, server answered {}", r.status()),
            Err(err) => leptos::logging::log!("usage: {n} controls not sent: {err}"),
        }
    });
}

/// Installs the listeners and the sender, once, at the app's start.
pub fn install() {
    let doc = document();
    let listen = |name: &str, f: Closure<dyn Fn(Event)>| {
        // Capture: every use is seen, also where a handler stops it, and
        // the chart's zoom events, which do not bubble.
        let _ =
            doc.add_event_listener_with_callback_and_bool(name, f.as_ref().unchecked_ref(), true);
        f.forget();
    };
    listen("click", Closure::new(|ev: Event| on_click(&ev)));
    listen("change", Closure::new(|ev: Event| on_change(&ev)));
    listen("dc-zoom", Closure::new(|ev: Event| on_zoom(&ev, "zoom")));
    listen(
        "dc-unzoom",
        Closure::new(|ev: Event| on_zoom(&ev, "unzoom")),
    );
    // Leaving the page (or hiding it) sends what is queued at once.
    listen(
        "visibilitychange",
        Closure::new(|_: Event| {
            if document().hidden() {
                flush();
            }
        }),
    );
    let _ = set_interval_with_handle(flush, FLUSH);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(tag: &str) -> Used {
        Used {
            tag: tag.into(),
            ..Used::default()
        }
    }

    #[test]
    fn a_choice_records_its_label_and_an_action_only_that_it_was_used() {
        // The Map's time choice: its label, spaces as one.
        let range = Used {
            class: "seg on".into(),
            data_range: Some("3600".into()),
            text: " 1\u{a0}h ".replace('\u{a0}', " "),
            ..el("button")
        };
        assert_eq!(value_of(&range), "1 h");
        // A tab by its role, a value set on purpose over the text.
        let tab = Used {
            role: "tab".into(),
            text: "Schema".into(),
            ..el("button")
        };
        assert_eq!(value_of(&tab), "Schema");
        let set = Used {
            data_value: Some("audio".into()),
            text: "Audio (3)".into(),
            ..el("button")
        };
        assert_eq!(value_of(&set), "audio");
        // A plain action: no value, whatever its text (a name, "Sending…").
        let save = Used {
            text: "Set place".into(),
            ..el("button")
        };
        assert_eq!(value_of(&save), "");
        // A toggle: the state the click turns it to, not its label.
        let toggle = |p: &str| Used {
            class: "seg solo".into(),
            pressed: Some(p.into()),
            text: "Problems only".into(),
            ..el("button")
        };
        assert_eq!(
            (value_of(&toggle("false")), value_of(&toggle("true"))),
            ("on".into(), "off".into())
        );
        // A select's value, a checkbox's state, never a text box's text.
        let select = Used {
            value: "48000".into(),
            ..el("select")
        };
        assert_eq!(value_of(&select), "48000");
        let check = |checked| Used {
            input_type: "checkbox".into(),
            checked,
            ..el("input")
        };
        assert_eq!(
            (value_of(&check(true)), value_of(&check(false))),
            ("on".into(), "off".into())
        );
        let text = Used {
            input_type: "search".into(),
            value: "secret name".into(),
            ..el("input")
        };
        assert_eq!(value_of(&text), "");
        // A long label is cut.
        let long = Used {
            class: "seg".into(),
            text: "x".repeat(100),
            ..el("button")
        };
        assert_eq!(value_of(&long).len(), VALUE_MAX);
    }

    #[test]
    fn a_field_counts_on_its_change_a_button_on_its_click() {
        assert!(click_counts(&el("button")));
        assert!(click_counts(&el("a")));
        assert!(click_counts(&el("summary")));
        assert!(click_counts(&el("tr")));
        for t in ["checkbox", "text", "search", "number", "radio"] {
            let i = Used {
                input_type: t.into(),
                ..el("input")
            };
            assert!(!click_counts(&i), "{t}");
        }
        let submit = Used {
            input_type: "submit".into(),
            ..el("input")
        };
        assert!(click_counts(&submit));
        assert!(!click_counts(&el("select")));
        assert!(!click_counts(&el("textarea")));
    }

    #[test]
    fn a_form_field_counts_under_its_testid_and_its_path() {
        assert_eq!(
            control_name("map-range", None).as_deref(),
            Some("map-range")
        );
        assert_eq!(
            control_name("map-range", Some("")).as_deref(),
            Some("map-range")
        );
        assert_eq!(
            control_name("svc-input", Some("ndi.source")).as_deref(),
            Some("svc-input/ndi.source")
        );
        assert_eq!(control_name("", Some("x")), None);
    }

    #[test]
    fn an_automated_browser_is_one_with_webdriver_or_the_no_usage_key() {
        assert!(!excluded(false, None));
        assert!(excluded(true, None));
        // Any value of the key, also an empty one.
        assert!(excluded(false, Some("1")));
        assert!(excluded(false, Some("")));
        assert_eq!(NO_USAGE_KEY, "dc_no_usage");
    }

    #[test]
    fn a_full_queue_drops_its_oldest_use() {
        let e = |n: usize| ControlEvent {
            control: format!("c{n}"),
            ..ControlEvent::default()
        };
        let mut q = Vec::new();
        for n in 0..QUEUE_MAX + 3 {
            push(&mut q, e(n));
        }
        assert_eq!(q.len(), QUEUE_MAX);
        assert_eq!(q[0].control, "c3");
        assert_eq!(q.last().unwrap().control, format!("c{}", QUEUE_MAX + 2));
    }
}
