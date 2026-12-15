//! A tally service's lamps (#265, tally#1): each lamp link its status lists
//! (`kind: tally`, strih-tally's `/api/status` from tally v0.1.2), with who
//! drives it and the light's own WiFi signal. The Map warns from these: a
//! camera with a cambox whose light is not on that cambox's USB, and a
//! light on a weak WiFi. Parsed here, once, beside the legs they are
//! ([`Service::links`]); never derived.

use serde_json::Value;

use super::{DRIVEN_BY_CAMBOX, Service, takes_tally};

/// The `kind` of a tally service's lamp link (strih-tally).
pub const LAMP_KIND: &str = "tally";
/// Who drives a light that runs on its own WiFi (strih-tally's
/// `driven_by`): any light that is not on a cambox's USB.
pub const DRIVEN_BY_WIFI: &str = "wifi";
/// A light on WiFi below this signal is weak (#265, tally#1: at Poprad
/// 12.12.2026 the lights at -75..-77 dBm dropped every 1-3 min, the one at
/// -65 held; firmware v12 roams to a stronger AP below the same -70).
pub const WEAK_DBM: i64 = -70;

/// One lamp link of a tally service (#265): its leg's id (as
/// [`Service::links`] names it), the camera it lights (`to`, `cam<n>`), who
/// drives it (`cambox`, `wifi`, or `None` when the service does not say)
/// and its WiFi signal in dBm (`None` until a v12 light reports one).
/// A light on its cambox's USB also shows as the cambox's bridge link
/// (`cam<N>-usb`, `driven_by: cambox`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Lamp {
    pub id: String,
    pub to: String,
    pub driven_by: Option<String>,
    pub rssi_dbm: Option<i64>,
}

impl Lamp {
    /// A cambox drives it over USB.
    pub fn on_cambox(&self) -> bool {
        self.driven_by.as_deref() == Some(DRIVEN_BY_CAMBOX)
    }

    /// Its signal, when it runs on its WiFi and that is below
    /// [`WEAK_DBM`]; `None` otherwise (a cambox's light, no driver said, no
    /// signal reported).
    pub fn weak(&self) -> Option<i64> {
        if self.driven_by.as_deref() != Some(DRIVEN_BY_WIFI) {
            return None;
        }
        self.rssi_dbm.filter(|&dbm| dbm < WEAK_DBM)
    }
}

/// A light's reported signal: a finite number of dBm a radio can report
/// (-130..=0), rounded; anything else (missing, `null`, text, absurd) is
/// none.
fn rssi_dbm(v: &Value) -> Option<i64> {
    let dbm = v.get("rssi_dbm")?.as_f64()?;
    (dbm.is_finite() && (-130.0..=0.0).contains(&dbm)).then(|| dbm.round() as i64)
}

impl Service {
    /// Its lamps (#265), in its status's order: `None` while they are
    /// unknown — no tally service (its status names no `set_number`), not
    /// answering, or switched off — so unknown is never a fault. A lamp is
    /// a leg: the same rules as [`Service::links`] (no `to`, no leg; known
    /// by its `id`, else its `to`; a second entry with an id already seen
    /// is left out), of kind [`LAMP_KIND`]. Fields of the wrong type read
    /// as missing.
    pub fn lamps(&self) -> Option<Vec<Lamp>> {
        if !takes_tally(&self.status) || self.error.is_some() || self.off() {
            return None;
        }
        let word = |v: &Value, k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .filter(|t| !t.is_empty())
                .map(str::to_owned)
        };
        let mut seen: Vec<String> = Vec::new();
        let mut out = Vec::new();
        let all = self.status.get("links").and_then(Value::as_array);
        for v in all.into_iter().flatten() {
            let Some(to) = word(v, "to") else {
                continue;
            };
            let id = word(v, "id").unwrap_or_else(|| to.clone());
            if seen.contains(&id) {
                continue;
            }
            seen.push(id.clone());
            if v.get("kind").and_then(Value::as_str) != Some(LAMP_KIND) {
                continue;
            }
            out.push(Lamp {
                id,
                to,
                driven_by: word(v, "driven_by"),
                rssi_dbm: rssi_dbm(v),
            });
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::super::NOT_ASKED;
    use super::*;
    use serde_json::json;

    /// strih-tally's status as tally v0.1.2 writes it (#265, tally's
    /// `strih_tally_decision._lamp_link`): cam7's light on its cambox's
    /// USB (its bridge and the light itself), cam3's on WiFi at -75 dBm,
    /// cam5's on WiFi at -62, an old light naming no driver, and the
    /// intercom-like legs a status may carry beside them.
    fn status() -> Value {
        json!({"app": "strih-tally", "health": "ok", "problems": [],
        "set_number": "send the text `SET-ID-OF <A-Z> <1-99>` ...",
        "links": [
            {"id": "CAM7-usb", "to": "cam7", "kind": "tally", "direction": "down", "health": "ok",
                "letter": null, "board": null, "fw": null, "driven_by": "cambox",
                "rssi_dbm": null, "temp_c": null},
            {"id": "ESP-DE3852-7", "to": "cam7", "kind": "tally", "letter": "A", "driven_by": "cambox",
                "rssi_dbm": -81, "temp_c": 48},
            {"id": "ESP-412110-3", "to": "cam3", "kind": "tally", "letter": "B", "board": "esp32s3",
                "fw": 12, "driven_by": "wifi", "rssi_dbm": -75, "temp_c": 51},
            {"id": "ESP-4117D4-5", "to": "cam5", "kind": "tally", "letter": "D", "driven_by": "wifi",
                "rssi_dbm": -62.4},
            {"id": "ESP-OLD-8", "to": "cam8", "kind": "tally", "driven_by": null},
            {"id": "desk", "to": "stage-io", "kind": "dante"},
            {"id": "ESP-412110-3", "to": "cam9", "kind": "tally", "driven_by": "cambox"},
            {"id": "nameless", "kind": "tally", "driven_by": "wifi"},
            {"to": "cam4", "kind": "tally", "driven_by": 7, "rssi_dbm": "-80"}
        ]})
    }

    fn svc(status: Value) -> Service {
        Service {
            id: "10.77.9.22:9240".into(),
            app: Some("strih-tally".into()),
            health: Some("ok".into()),
            status,
            ..Service::default()
        }
    }

    #[test]
    fn a_tally_service_lists_its_lamps_with_driver_and_signal_as_its_legs() {
        let s = svc(status());
        let lamps = s.lamps().expect("a tally service that answers");
        let got: Vec<(&str, &str, Option<&str>, Option<i64>)> = lamps
            .iter()
            .map(|l| {
                (
                    l.id.as_str(),
                    l.to.as_str(),
                    l.driven_by.as_deref(),
                    l.rssi_dbm,
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("CAM7-usb", "cam7", Some("cambox"), None),
                ("ESP-DE3852-7", "cam7", Some("cambox"), Some(-81)),
                ("ESP-412110-3", "cam3", Some("wifi"), Some(-75)),
                ("ESP-4117D4-5", "cam5", Some("wifi"), Some(-62)),
                ("ESP-OLD-8", "cam8", None, None),
                // No id: known by its `to`; a driver or signal of the wrong
                // type reads as missing.
                ("cam4", "cam4", None, None),
            ]
        );
        // Every lamp is one of its legs, by the same id and `to`.
        let legs = s.links();
        for l in &lamps {
            assert!(legs.iter().any(|g| g.id == l.id && g.to == l.to), "{l:?}");
        }
    }

    #[test]
    fn a_lamp_is_weak_only_on_wifi_below_minus_70() {
        let lamp = |by: Option<&str>, rssi: Option<i64>| Lamp {
            id: "x".into(),
            to: "cam3".into(),
            driven_by: by.map(Into::into),
            rssi_dbm: rssi,
        };
        assert_eq!(lamp(Some("wifi"), Some(-75)).weak(), Some(-75));
        assert_eq!(lamp(Some("wifi"), Some(-71)).weak(), Some(-71));
        assert_eq!(lamp(Some("wifi"), Some(-70)).weak(), None, "-70 holds");
        assert_eq!(lamp(Some("wifi"), Some(-50)).weak(), None);
        assert_eq!(lamp(Some("wifi"), None).weak(), None, "not reported yet");
        assert_eq!(lamp(Some("cambox"), Some(-90)).weak(), None, "on USB");
        assert_eq!(lamp(None, Some(-90)).weak(), None, "no driver said");
        assert!(lamp(Some("cambox"), None).on_cambox());
        assert!(!lamp(Some("wifi"), None).on_cambox());
        assert!(!lamp(None, None).on_cambox());
    }

    #[test]
    fn the_lamps_are_unknown_unless_a_tally_service_answers_and_is_on() {
        // Answering, no lamp connected: known, none.
        let mut st = status();
        st["links"] = json!([]);
        assert_eq!(svc(st).lamps(), Some(Vec::new()));
        // No `set_number`: no tally service, whatever its links say.
        let mut st = status();
        st.as_object_mut().unwrap().remove("set_number");
        assert_eq!(svc(st).lamps(), None);
        // Not answering (its last answer kept under the error), never
        // asked yet, or switched off: unknown.
        let mut down = svc(status());
        down.error = Some("connection refused".into());
        assert_eq!(down.lamps(), None);
        let mut asked = svc(status());
        asked.error = Some(NOT_ASKED.into());
        assert_eq!(asked.lamps(), None);
        let mut off = svc(status());
        off.state = Some("off".into());
        assert_eq!(off.lamps(), None);
        let mut on = svc(status());
        on.state = Some("on".into());
        assert!(on.lamps().is_some_and(|l| l.len() == 6));
        // A status with no links, or links of the wrong type: none.
        let mut st = status();
        st["links"] = json!("x");
        assert_eq!(svc(st).lamps(), Some(Vec::new()));
        assert_eq!(Service::default().lamps(), None);
    }

    #[test]
    fn a_signal_is_a_finite_number_of_dbm_a_radio_reports() {
        let of = |v: Value| rssi_dbm(&json!({ "rssi_dbm": v }));
        assert_eq!(of(json!(-75)), Some(-75));
        assert_eq!(of(json!(-74.6)), Some(-75));
        assert_eq!(of(json!(0)), Some(0));
        assert_eq!(of(json!(-130)), Some(-130));
        assert_eq!(of(json!(-131)), None);
        assert_eq!(of(json!(5)), None);
        assert_eq!(of(json!(null)), None);
        assert_eq!(of(json!("-75")), None);
        assert_eq!(rssi_dbm(&json!({})), None);
    }
}
