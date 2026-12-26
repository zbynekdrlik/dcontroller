//! The menu behind the burger (#221, mockup v2 approved 9.12.2026): the
//! every-day pages on top (Map, Routing, Meters, Switches, Scenes, Events), the rest
//! in an "Advanced" group that stays closed on an every-day page and opens
//! while one of its own pages shows: the Map as tables (its Links and
//! Devices modes), Clock, Network, Changes, Rig test (#259). Nothing is deleted: every page
//! keeps its hash and its control's `data-testid` (#200's use counts).

use super::*;
use crate::mappage::{MapCtl, MapView};

/// One line of the menu: a page, or the Map shown as its tables.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Entry {
    Page(View),
    /// The Map's Links and Devices tables (`#map/links`): no page of its
    /// own, the Map in another mode.
    MapTables,
}

/// The every-day pages, in the menu's order.
pub const EVERY_DAY: [Entry; 6] = [
    Entry::Page(View::Map),
    Entry::Page(View::Routing),
    Entry::Page(View::Meters),
    Entry::Page(View::Switches),
    Entry::Page(View::Scenes),
    Entry::Page(View::Events),
];

/// The "Advanced" group, in the menu's order.
pub const ADVANCED: [Entry; 5] = [
    Entry::MapTables,
    Entry::Page(View::Clock),
    Entry::Page(View::Network),
    Entry::Page(View::Changes),
    Entry::Page(View::RigTest),
];

impl Entry {
    /// Its control's name: `tab-<slug>`.
    pub fn slug(self) -> &'static str {
        match self {
            Entry::Page(v) => v.slug(),
            Entry::MapTables => "map-tables",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Entry::Page(v) => v.title(),
            Entry::MapTables => "Map as tables",
        }
    }

    pub fn hash(self) -> String {
        match self {
            Entry::Page(v) => v.hash(),
            Entry::MapTables => "#map/links".to_owned(),
        }
    }

    /// The line a page shows under: the Map in a table mode is the
    /// "Map as tables" line.
    pub fn of(view: View, tables: bool) -> Entry {
        if view == View::Map && tables {
            Entry::MapTables
        } else {
            Entry::Page(view)
        }
    }

    /// It stands in the "Advanced" group.
    pub fn advanced(self) -> bool {
        ADVANCED.contains(&self)
    }
}

/// The menu's icon of a line (inline SVG, stroke icons).
fn icon(e: Entry) -> impl IntoView {
    let d = match e {
        Entry::Page(View::Map) => {
            "M3 4h6v5H3zM15 4h6v5h-6zM9 15h6v5H9zM9 6.5h6M6 9v3.5a2 2 0 0 0 2 2h1M18 9v3.5a2 2 0 0 1-2 2h-1"
        }
        Entry::Page(View::Routing) => {
            "M4 4h4v4H4zM16 4h4v4h-4zM4 16h4v4H4zM16 16h4v4h-4zM8 6h8M6 8v8M18 8v8M8 18h8"
        }
        Entry::Page(View::Meters) => "M5 20V10M10 20V4M15 20v-7M20 20V8",
        Entry::Page(View::Switches) => "M3 8h18v8H3zM7 12h.01M10 12h.01M13 12h.01M16 12h.01M12 8V5",
        Entry::Page(View::Clock) => "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3 3",
        Entry::Page(View::Network) => "M12 3v6M5 21v-4h14v4M12 9v8M5 13h14M5 13v4M19 13v4",
        Entry::Page(View::Scenes) => "M4 5h16v4H4zM4 15h16v4H4zM8 9v6M16 9v6",
        Entry::Page(View::Changes) => "M4 6h16M4 12h10M4 18h7M17 15l3 3-3 3",
        Entry::Page(View::RigTest) => "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM10 8.5v7l5.5-3.5z",
        Entry::Page(View::Events) => "M4 6h16v14H4zM4 10h16M8 3v4M16 3v4M8 14h3",
        Entry::MapTables => "M4 5h16v14H4zM4 10h16M4 15h16M10 5v14",
    };
    view! {
        <svg class="icon" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8"
            stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d=d /></svg>
    }
}

/// The side menu: the every-day lines, then the "Advanced" group. A click
/// shows its page and closes the menu; the Map's line shows the drawing,
/// "Map as tables" the Links table (the Map's bar keeps no Schema / Links /
/// Devices switch, #221).
#[component]
pub fn Menu(view_now: RwSignal<View>, open: RwSignal<bool>) -> impl IntoView {
    let m = expect_context::<MapCtl>();
    let here = move || Entry::of(view_now.get(), m.view.get() != MapView::Schema);
    // Open while one of its pages shows, closed on an every-day page; the
    // user's own click on it holds until the page changes.
    let advanced = RwSignal::new(
        Entry::of(
            view_now.get_untracked(),
            m.view.get_untracked() != MapView::Schema,
        )
        .advanced(),
    );
    Effect::new(move |_| {
        let adv = here().advanced();
        if advanced.get_untracked() != adv {
            advanced.set(adv);
        }
    });
    let line = move |e: Entry| {
        let pick = move |_| {
            match e {
                Entry::Page(View::Map) => m.view.set(MapView::Schema),
                Entry::MapTables => m.view.set(MapView::Links),
                Entry::Page(_) => {}
            }
            view_now.set(match e {
                Entry::Page(v) => v,
                Entry::MapTables => View::Map,
            });
            open.set(false);
        };
        view! {
            <a href=e.hash() data-testid=format!("tab-{}", e.slug())
                class=move || if here() == e { "nav-item on" } else { "nav-item" }
                on:click=pick>
                {icon(e)}<span>{e.title()}</span>
            </a>
        }
    };
    view! {
        <nav class="nav">
            {EVERY_DAY.into_iter().map(line).collect_view()}
            <details class="nav-group" data-testid="menu-advanced"
                prop:open=move || advanced.get()
                on:toggle=move |ev| {
                    let el = event_target::<web_sys::HtmlDetailsElement>(&ev);
                    if advanced.get_untracked() != el.open() {
                        advanced.set(el.open());
                    }
                }>
                <summary class="nav-head" data-testid="menu-advanced-open">"Advanced"</summary>
                {ADVANCED.into_iter().map(line).collect_view()}
            </details>
        </nav>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_page_has_one_line_and_the_map_has_two() {
        let all: Vec<Entry> = EVERY_DAY.into_iter().chain(ADVANCED).collect();
        for v in View::ALL {
            let n = all.iter().filter(|e| **e == Entry::Page(v)).count();
            assert_eq!(n, 1, "{v:?}: nothing is deleted, each page once");
        }
        assert_eq!(all.len(), View::ALL.len() + 1);
        let slugs: Vec<&str> = all.iter().map(|e| e.slug()).collect();
        assert_eq!(
            slugs,
            [
                "map",
                "routing",
                "meters",
                "switches",
                "scenes",
                "events",
                "map-tables",
                "clock",
                "network",
                "changes",
                "rig-test"
            ]
        );
    }

    #[test]
    fn the_advanced_group_holds_the_tables_clock_network_changes_and_the_rig_test() {
        assert!(!Entry::Page(View::Map).advanced());
        assert!(!Entry::Page(View::Switches).advanced());
        assert!(Entry::MapTables.advanced());
        assert!(Entry::Page(View::Network).advanced());
        assert!(Entry::Page(View::RigTest).advanced());
        assert_eq!(Entry::Page(View::RigTest).hash(), "#rig-test");
        assert_eq!(Entry::Page(View::RigTest).title(), "Rig test");
        // The Map in a table mode is the "Map as tables" line, the drawing
        // the Map's; any other page its own whatever the Map's mode.
        assert_eq!(Entry::of(View::Map, true), Entry::MapTables);
        assert_eq!(Entry::of(View::Map, false), Entry::Page(View::Map));
        assert_eq!(Entry::of(View::Clock, true), Entry::Page(View::Clock));
        assert_eq!(Entry::MapTables.hash(), "#map/links");
        assert_eq!(Entry::Page(View::Network).hash(), "#network");
        assert_eq!(Entry::Page(View::Switches).hash(), "#switches");
    }
}
