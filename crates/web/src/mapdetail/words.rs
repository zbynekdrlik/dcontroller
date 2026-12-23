//! The words of the panel under the Map (#213): its title and its "what"
//! line, for every kind of choice.

use super::super::*;
use super::Detail;
use super::rows::{leg_of, video_of};

/// The panel's title: the line's two ends, the box's name.
pub(super) fn title(d: Detail) -> Option<String> {
    d.shown.get().map(|s| match s {
        map::Sel::Link { from, to } => format!("{from} → {to}"),
        map::Sel::Device { name } | map::Sel::Machine { name } => name,
        map::Sel::Asio { device } => d.all.with(|g| {
            map::asio_node_of(g, &device).map_or_else(
                || format!("ASIO · {device}"),
                |i| format!("{} · {device}", g.nodes[i].name),
            )
        }),
        map::Sel::Video { id } => {
            video_of(d.m, &id).map_or(id, |c| format!("{} → {}", map::video_from(&c), c.sink))
        }
        map::Sel::Service { id } => {
            let name = d.m.services.with(|s| match s {
                Some(Ok(all)) => all.iter().find(|x| x.id == id).map(|x| x.name()),
                _ => None,
            });
            match name {
                Some(n) if n != id => format!("{n} · {id}"),
                _ => id,
            }
        }
        map::Sel::Leg { service, id } => match leg_of(d.m, &service, &id) {
            Some((s, l)) => format!("{} → {} · {}", s.name(), l.to, l.kind),
            None => format!("{service} → {id}"),
        },
        map::Sel::Bridge { device, to_dante } => {
            let name = d.all.with(|g| {
                map::edge_of(
                    g,
                    &map::Sel::Bridge {
                        device: device.clone(),
                        to_dante,
                    },
                )
                .map(|e| g.nodes[if to_dante { e.from } else { e.to }].name.clone())
                .unwrap_or_else(|| "ASIO".to_owned())
            });
            if to_dante {
                format!("{name} → Dante")
            } else {
                format!("Dante → {name}")
            }
        }
    })
}

/// The panel's "what" line: what the line carries, what the box is.
pub(super) fn what(d: Detail) -> Option<String> {
    d.shown.get().map(|s| match s {
        map::Sel::Link { from, to } => {
            // Both sides numbered (#176): `1 · Mix L → 3 · Stage R`.
            let pairs: Vec<String> = d.ctl.devices.with(|d| match d {
                Some(Ok(d)) => {
                    let ix = chan::Index::of(d);
                    d.devices
                        .iter()
                        .find(|x| hist::same_name(&x.name, &to))
                        .and_then(|x| x.channels.as_ref())
                        .map(|c| {
                            c.rx.iter()
                                .filter_map(|r| {
                                    let s = r.source.as_ref()?;
                                    hist::same_name(&s.device, &from).then(|| {
                                        format!(
                                            "{} → {}",
                                            ix.source_channel(s),
                                            chan::channel(r.channel, &r.label)
                                        )
                                    })
                                })
                                .collect()
                        })
                        .unwrap_or_default()
                }
                _ => Vec::new(),
            });
            let n = pairs.len();
            let list = if n > 6 {
                format!("{} … {}", pairs[..3].join(", "), pairs[n - 1])
            } else {
                pairs.join(", ")
            };
            format!("{n} channel{}: {list}", if n == 1 { "" } else { "s" })
        }
        map::Sel::Bridge { device, .. } => {
            format!("how long the bridge {device} holds a sample between its ASIO side and Dante")
        }
        map::Sel::Asio { device } => {
            format!("the ASIO side inside the bridge {device}: not a Dante device")
        }
        map::Sel::Video { id } => video_of(d.m, &id).map_or_else(
            || "a video connection its node no longer reports".to_owned(),
            |c| {
                format!(
                    "video ({}) into {} · reported by {} ({})",
                    c.kind,
                    if c.sink_input.is_empty() {
                        &c.sink
                    } else {
                        &c.sink_input
                    },
                    c.node,
                    if c.direction == "out" {
                        "its output"
                    } else {
                        "its input"
                    }
                )
            },
        ),
        map::Sel::Service { id } => d.m.services.with(|s| match s {
            Some(Ok(all)) => all
                .iter()
                .find(|x| x.id.eq_ignore_ascii_case(&id))
                .map(|x| {
                    let app = [x.app.clone(), x.version.clone()]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" ");
                    format!("rig service {app} at {}", x.id)
                })
                .unwrap_or_default(),
            _ => String::new(),
        }),
        map::Sel::Leg { service, id } => {
            leg_of(d.m, &service, &id).map_or_else(String::new, |(_, l)| {
                [l.kind.as_str(), l.way(), l.detail.as_str()]
                    .into_iter()
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
            })
        }
        // A machine (#260): where it stands and its addresses (its
        // control side, then its Dante side).
        map::Sel::Machine { name } => d.all.with(|g| {
            map::machine_node_of(g, &name).map_or_else(String::new, |i| {
                let n = &g.nodes[i];
                [
                    map::place_of(g, i).unwrap_or_default(),
                    n.lines[0].as_str(),
                    n.lines[1].as_str(),
                ]
                .into_iter()
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join(" · ")
            })
        }),
        map::Sel::Device { name } => {
            // Its addressing per interface (#224) and port mode (#268).
            let addressing = d.ctl.devices.with(|x| match x {
                Some(Ok(x)) => x
                    .devices
                    .iter()
                    .find(|v| hist::same_name(&v.name, &name))
                    .and_then(|v| crate::netcfg::what(v.network.as_deref()?, v.port_mode.as_ref())),
                _ => None,
            });
            // Set as preferred leader (#334).
            let preferred = d.ctl.devices.with(|x| match x {
                Some(Ok(x)) => x
                    .devices
                    .iter()
                    .find(|v| hist::same_name(&v.name, &name))
                    .and_then(|v| v.clock.as_ref()?.preferred)
                    .filter(|on| *on)
                    .map(|_| "preferred leader"),
                _ => None,
            });
            // Its PC's Dante-leg filter, open or not known (#272).
            let leg = d.ctl.devices.with(|x| match x {
                Some(Ok(x)) => x
                    .devices
                    .iter()
                    .find(|v| hist::same_name(&v.name, &name))
                    .and_then(|v| crate::leg::panel_words(v.leg_filter.as_deref())),
                _ => None,
            });
            d.all.with(|g| {
                map::node_of(g, &name)
                    .or_else(|| map::video_node_of(g, &name))
                    .map_or_else(String::new, |n| {
                        let node = &g.nodes[n];
                        // Its dstack (#277): off its pin in words.
                        let dstack = node
                            .dstack_off
                            .clone()
                            .or_else(|| node.dstack.as_ref().map(|v| format!("dstack {v}")));
                        let words: Vec<&str> = [
                            Some(node.lines[0].as_str()),
                            Some(node.lines[1].as_str()),
                            dstack.as_deref(),
                            node.badge.as_ref().map(|b| b.0.as_str()),
                            preferred,
                            node.dsync.as_ref().map(|b| b.0.as_str()),
                            node.capture.as_ref().map(|b| b.0.as_str()),
                            node.out.as_ref().map(|b| b.0.as_str()),
                            addressing.as_deref(),
                            leg,
                        ]
                        .into_iter()
                        .flatten()
                        .filter(|t| !t.is_empty())
                        .collect();
                        words.join(" · ")
                    })
            })
        }
    })
}
