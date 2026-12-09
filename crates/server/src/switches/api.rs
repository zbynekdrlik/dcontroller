//! The switch ports' API (#215): the switches now with each port's
//! figures over a range, one port's history for its chart, and the
//! devices with where each was plugged.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use dcontroller_api::switch::{NetDevice, NetDevices, Port, PortHistory, Switch, Switches};
use serde::Deserialize;
use tracing::error;

use super::Latest;
use crate::Shared;
use crate::history::{KEEP_HOURS, Store, unix_now};

/// The range of the figures, seconds back from now: an hour when not
/// given, a minute to a year.
#[derive(Debug, Deserialize)]
pub struct Secs {
    pub secs: Option<i64>,
}

fn secs(q: &Secs) -> i64 {
    q.secs.unwrap_or(3600).clamp(60, KEEP_HOURS)
}

/// The switches now, each port's figures over the last `secs`.
pub fn report(latest: &Latest, history: &Store, secs: i64, now: i64) -> Result<Switches, String> {
    let at = std::time::Instant::now();
    let (enabled, err, seen) = {
        let st = latest.read().unwrap_or_else(|e| e.into_inner());
        (
            st.enabled,
            st.error.clone(),
            st.switches.values().cloned().collect::<Vec<_>>(),
        )
    };
    let keys: Vec<(String, String)> = seen
        .iter()
        .flat_map(|s| {
            s.ports
                .iter()
                .map(|p| (s.heard.identity.clone(), p.name.clone()))
        })
        .collect();
    let figures = history.port_figures(&keys, now.saturating_sub(secs), now)?;
    let switches = seen
        .into_iter()
        .map(|s| {
            let identity = s.heard.identity.clone();
            let ports = s
                .ports
                .iter()
                .map(|p| {
                    let f = figures
                        .get(&(identity.clone(), p.name.clone()))
                        .copied()
                        .unwrap_or_default();
                    Port {
                        name: p.name.clone(),
                        alias: p.alias.clone(),
                        up: p.up,
                        speed_mbit: p.speed_mbit,
                        in_bps: p.in_bps,
                        out_bps: p.out_bps,
                        typical_bps: f.typical_bps,
                        peak_bps: f.peak_bps,
                        fcs: f.fcs,
                        drops: f.drops,
                        errors: f.errors,
                        uplink: p.uplink,
                        uplink_to: p.uplink_to.clone(),
                        mac_count: p.mac_count,
                        macs: p.macs.clone(),
                    }
                })
                .collect();
            Switch {
                state: s.state().to_owned(),
                identity,
                board: s.heard.board.clone(),
                version: s.heard.version.clone(),
                address: s.address.to_string(),
                mac: s.heard.mac.clone(),
                error: s.error.clone(),
                answered: s.answered.is_some(),
                age_s: s.answered.map(|t| {
                    i64::try_from(at.saturating_duration_since(t).as_secs()).unwrap_or(i64::MAX)
                }),
                ports,
            }
        })
        .collect();
    Ok(Switches {
        enabled,
        secs,
        error: err,
        switches,
    })
}

/// The devices plugged in within the last `secs`: the ones with FCS
/// errors or drops first, then the ones plugged in now, the busiest first.
pub fn devices(
    latest: &Latest,
    history: &Store,
    secs: i64,
    now: i64,
) -> Result<NetDevices, String> {
    let cache = std::sync::Arc::clone(&latest.read().unwrap_or_else(|e| e.into_inner()).stints);
    let mut devices = history.net_devices(now.saturating_sub(secs), now, super::NOW_S, &cache)?;
    // A device plugged in now takes its port's speed as read now.
    {
        let st = latest.read().unwrap_or_else(|e| e.into_inner());
        for d in &mut devices {
            if let Some(p) = &mut d.now
                && let Some(speed) = st
                    .switches
                    .values()
                    .filter(|s| s.heard.identity.eq_ignore_ascii_case(&p.switch))
                    .flat_map(|s| s.ports.iter())
                    .find(|x| x.name == p.port)
                    .map(|x| x.speed_mbit)
            {
                p.speed_mbit = speed;
            }
        }
    }
    sort_devices(&mut devices);
    Ok(NetDevices { secs, devices })
}

/// The devices in the page's order.
pub fn sort_devices(devices: &mut [NetDevice]) {
    devices.sort_by(|a, b| {
        let trouble = |d: &NetDevice| d.fcs + d.drops == 0;
        trouble(a)
            .cmp(&trouble(b))
            .then(a.now.is_none().cmp(&b.now.is_none()))
            .then(b.peak_bps.cmp(&a.peak_bps))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// `GET /api/switches?secs=`.
pub async fn report_route(
    State(s): State<Shared>,
    Query(q): Query<Secs>,
) -> Result<axum::Json<Switches>, StatusCode> {
    let secs = secs(&q);
    tokio::task::spawn_blocking(move || report(&s.switches, &s.history, secs, unix_now()))
        .await
        .map_err(|e| {
            error!(error = %e, "switches: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map(axum::Json)
        .map_err(|e| {
            error!(error = %e, "switches: figures not read");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// `?switch=&port=&from=&to=` of the port history, unix seconds; `to`
/// defaults to now and `from` to an hour before it.
#[derive(Debug, Deserialize)]
pub struct PortQuery {
    pub switch: String,
    pub port: String,
    pub from: Option<i64>,
    pub to: Option<i64>,
}

/// `GET /api/switches/port`.
pub async fn port_route(
    State(s): State<Shared>,
    Query(q): Query<PortQuery>,
) -> Result<axum::Json<PortHistory>, StatusCode> {
    let now = unix_now();
    let to = q.to.unwrap_or(now);
    let from = q.from.unwrap_or(to.saturating_sub(3600));
    tokio::task::spawn_blocking(move || s.history.port_history(&q.switch, &q.port, from, to, now))
        .await
        .map_err(|e| {
            error!(error = %e, "switch port history: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map(axum::Json)
        .map_err(|e| {
            error!(error = %e, "switch port history: not read");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

/// `GET /api/switches/devices?secs=`.
pub async fn devices_route(
    State(s): State<Shared>,
    Query(q): Query<Secs>,
) -> Result<axum::Json<NetDevices>, StatusCode> {
    let secs = secs(&q);
    tokio::task::spawn_blocking(move || devices(&s.switches, &s.history, secs, unix_now()))
        .await
        .map_err(|e| {
            error!(error = %e, "switch devices: task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map(axum::Json)
        .map_err(|e| {
            error!(error = %e, "switch devices: not read");
            StatusCode::INTERNAL_SERVER_ERROR
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::switch::Plug;

    fn d(name: &str, fcs: u64, now: bool, peak: u64) -> NetDevice {
        NetDevice {
            name: name.into(),
            fcs,
            now: now.then(Plug::default),
            peak_bps: Some(peak),
            ..NetDevice::default()
        }
    }

    #[test]
    fn devices_in_trouble_come_first_then_the_ones_plugged_in_now_the_busiest_first() {
        let mut v = vec![
            d("gone", 0, false, 900),
            d("quiet", 0, true, 10),
            d("cam2", 35, true, 0),
            d("busy", 0, true, 500),
        ];
        sort_devices(&mut v);
        let names: Vec<&str> = v.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["cam2", "busy", "quiet", "gone"]);
    }

    #[test]
    fn the_range_is_an_hour_by_default_and_kept_to_a_minute_and_a_year() {
        assert_eq!(secs(&Secs { secs: None }), 3600);
        assert_eq!(secs(&Secs { secs: Some(5) }), 60);
        assert_eq!(
            secs(&Secs {
                secs: Some(i64::MAX)
            }),
            KEEP_HOURS
        );
    }
}
