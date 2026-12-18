//! The venue's event set on the Map's strip (#294, owner 18.12.2026: the
//! stage display, the shading notebook and resolume-pp were off during a
//! rig test and nothing said so): `tile-event` shows while anything the
//! event needs is off or not doing its job (`mapstrip::shows`), red, its
//! headline the counts, its sub each one by name with why, its link the
//! first one's box on the Map. Pure: the words come from `/api/readiness`,
//! which the server judges.

use dcontroller_api::{ReadKind, Readiness, ReadyItem, ReadyState};

use crate::map::Sel;
use crate::pages::Tile;

/// The tile's words for a state that is not ok.
fn word(state: ReadyState) -> &'static str {
    match state {
        ReadyState::Off => "off",
        ReadyState::Idle => "not working",
        ReadyState::Ok => "ok",
    }
}

/// Where a click on the tile goes: the first entry not ok, as its box on
/// the Map (a service, a Dante device or video node, a video line).
fn href(item: Option<&ReadyItem>) -> String {
    let Some(i) = item else {
        return "#map".to_owned();
    };
    let target = i.read.target.clone();
    match i.read.kind {
        ReadKind::Service => Sel::Service { id: target },
        ReadKind::Device | ReadKind::Video => Sel::Device { name: target },
        ReadKind::VideoLine => Sel::Video { id: target },
    }
    .hash()
}

/// The strip's event tile: `None` while the box names no event set; `ok`
/// (hidden by `mapstrip::shows`) while every entry is; else `bad` with
/// the counts (`2 off · 1 not working`) and each entry not ok by name and
/// why, in the config's order.
pub fn tile(r: &Readiness) -> Option<Tile> {
    if r.items.is_empty() {
        return None;
    }
    let not_ok: Vec<&ReadyItem> = r.not_ok().collect();
    let count = |s: ReadyState| not_ok.iter().filter(|i| i.state == s).count();
    let value = match (count(ReadyState::Off), count(ReadyState::Idle)) {
        (0, 0) => format!("{} ready", r.items.len()),
        (off, 0) => format!("{off} off"),
        (0, idle) => format!("{idle} not working"),
        (off, idle) => format!("{off} off · {idle} not working"),
    };
    let sub = if not_ok.is_empty() {
        "every machine and screen on".to_owned()
    } else {
        not_ok
            .iter()
            .map(|i| format!("{} {}: {}", i.name, word(i.state), i.why))
            .collect::<Vec<_>>()
            .join(" · ")
    };
    Some(Tile {
        id: "tile-event",
        title: "Event".to_owned(),
        value,
        sub,
        class: if not_ok.is_empty() { "ok" } else { "bad" },
        href: href(not_ok.first().copied()),
    })
}

/// The event tile while `/api/readiness` does not read: amber, the error
/// in its sub, so a read that fails never looks like a ready event.
pub fn unread(error: &str) -> Tile {
    Tile {
        id: "tile-event",
        title: "Event".to_owned(),
        value: "not read".to_owned(),
        sub: error.to_owned(),
        class: "warn",
        href: "#map".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcontroller_api::ReadyRead;

    fn item(name: &str, state: ReadyState, why: &str, kind: ReadKind, target: &str) -> ReadyItem {
        ReadyItem {
            name: name.into(),
            state,
            why: why.into(),
            read: ReadyRead {
                kind,
                target: target.into(),
                pointer: None,
            },
        }
    }

    fn set(items: Vec<ReadyItem>) -> Readiness {
        Readiness { items }
    }

    #[test]
    fn no_event_set_no_tile_and_all_ready_is_ok_so_the_strip_hides_it() {
        assert!(tile(&Readiness::default()).is_none());
        let t = tile(&set(vec![
            item("cam4", ReadyState::Ok, "answers", ReadKind::Video, "cam4"),
            item(
                "desk",
                ReadyState::Ok,
                "on the Dante network",
                ReadKind::Device,
                "desk",
            ),
        ]))
        .unwrap();
        assert_eq!((t.id, t.class), ("tile-event", "ok"));
        assert_eq!(t.value, "2 ready");
        assert!(!crate::mapstrip::shows(t.id, t.class));
    }

    #[test]
    fn the_tile_counts_what_is_off_and_names_each_with_why_red_linking_the_first() {
        let r = set(vec![
            item(
                "resolume-pp",
                ReadyState::Ok,
                "on the Dante network",
                ReadKind::Device,
                "songplayer-pp",
            ),
            item(
                "stage display",
                ReadyState::Off,
                "no answer: connection refused",
                ReadKind::Service,
                "10.77.8.50:8792",
            ),
            item(
                "shading notebook",
                ReadyState::Idle,
                "/panels/grading-pp/live is false, wanted true",
                ReadKind::Service,
                "strih-pp:8770",
            ),
            item(
                "resolume-pp graphics",
                ReadyState::Idle,
                "no frames received in the newest read",
                ReadKind::VideoLine,
                "ndi:strih-pp:CG-obs",
            ),
        ]);
        let t = tile(&r).unwrap();
        assert_eq!(
            (t.id, t.class, t.title.as_str()),
            ("tile-event", "bad", "Event")
        );
        assert!(crate::mapstrip::shows(t.id, t.class));
        assert_eq!(t.value, "1 off · 2 not working");
        assert_eq!(
            t.sub,
            "stage display off: no answer: connection refused · \
             shading notebook not working: /panels/grading-pp/live is false, wanted true · \
             resolume-pp graphics not working: no frames received in the newest read"
        );
        assert_eq!(t.href, "#map/service/10.77.8.50%3A8792");
        // One kind of trouble alone: its count alone.
        let off = set(vec![item(
            "stage display",
            ReadyState::Off,
            "not on the Dante network",
            ReadKind::Device,
            "stage-pp",
        )]);
        assert_eq!(tile(&off).unwrap().value, "1 off");
        let idle = set(r.items[2..].to_vec());
        let t = tile(&idle).unwrap();
        assert_eq!(t.value, "2 not working");
        assert_eq!(t.href, "#map/service/strih-pp%3A8770");
    }

    #[test]
    fn a_read_that_fails_is_an_amber_tile_never_a_ready_event() {
        let t = unread("server answered 500");
        assert_eq!(
            (t.id, t.class, t.value.as_str()),
            ("tile-event", "warn", "not read")
        );
        assert_eq!(t.sub, "server answered 500");
        assert!(crate::mapstrip::shows(t.id, t.class));
    }

    #[test]
    fn the_tile_links_the_first_one_as_its_box_on_the_map() {
        let first = |kind: ReadKind, target: &str| {
            tile(&set(vec![item("x", ReadyState::Off, "off", kind, target)]))
                .unwrap()
                .href
        };
        assert_eq!(first(ReadKind::Device, "stage-pp"), "#map/device/stage-pp");
        assert_eq!(first(ReadKind::Video, "cam4"), "#map/device/cam4");
        assert_eq!(
            first(ReadKind::VideoLine, "ndi:strih-pp:CG-obs"),
            "#map/video/ndi%3Astrih-pp%3ACG-obs"
        );
        // Each hash is one the Map reads back as that box or line.
        assert_eq!(
            Sel::from_hash(&first(ReadKind::VideoLine, "ndi:strih-pp:CG-obs")),
            Some(Sel::Video {
                id: "ndi:strih-pp:CG-obs".into()
            })
        );
        assert_eq!(
            Sel::from_hash(&first(ReadKind::Service, "10.77.8.50:8792")),
            Some(Sel::Service {
                id: "10.77.8.50:8792".into()
            })
        );
    }
}
