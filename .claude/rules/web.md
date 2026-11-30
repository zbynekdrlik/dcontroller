---
paths:
  - "crates/web/**"
---

# Web app

- Styling lives in `crates/web/public/style.css`: tokens on `:root` (`--surface`, `--accent`, `--ok/--warn/--bad` …), components use only tokens. A new page reuses `.panel`, `.tile`, `.chip`, `table.grid`, `.seg-group`.
- Pages that hold a chart (the Map) stay mounted across the 3 s device poll: the App renders them by a `Memo` of (view, loaded), and they read `ctl.devices` inside closures. A page rendered inside `move || devices.get()` is rebuilt every poll, so a uPlot chart there would lose its zoom.
- Charts: `crates/web/public/charts.js` (uPlot, vendored in `public/vendor/uplot`) is called through `wasm_bindgen` (`pages.rs` `chart_latency`) with JSON from `hist::chart_json`. Zoom comes back as `dc-zoom`/`dc-unzoom` DOM events.
- The hash is the address: a `hashchange` listener moves the view; links may use plain `href="#…"`.
- `python3` string replace on Rust after `cargo fmt` silently misses reformatted text: assert every replacement.
- The device poll sets `devices` only when the answer differs; any view inside `move || devices.get()` still rebuilds on a real change, so state held in its DOM (a scroll box's position) must live in a signal and be put back (`Expanded.scroll` in Routing).
- The Map (#122) is pure in `map.rs` (graph from subscriptions + `/api/links`, layout, SVG string, hash of a choice) and mounted in `mappage.rs`: the SVG goes in by `inner_html` (names escaped with `map::esc`), clicks and hover are delegated on its wrapper, and the panel under it reuses `Hist` (`device` = the receiver or the bridge), so its chart keeps its zoom. A raw string holding `"#` needs `r##"…"##`.
- A new kind of connection (video, #124) is a `Sel` variant, an edge kind in `map::build` and a chart builder in `hist.rs`; the page code stays the same.
- Clock and Network are pages of parts (#123): `parts_view` in `main.rs` takes a `Part` per part (id, title, state, body) and puts a chip per part on top and the parts in trouble first (`parts.rs`, pure). The states come from a `Memo`, so the page is laid out again only when a state changes; each body is its own reactive view. A new part on either page is one more `Part`; rows in trouble go first with `parts::trouble_first`.
- The Map's layout has two modes in one engine (`map.rs::layout`, #122): with a place set for a device that is there, the columns are the places (`by_place`, areas drawn, width by the count of places); else the four columns of who sends and receives. Places live on the box (`/api/places`, `POST /api/place`, SQLite `place` + `place_name`), never in the repo. A view that is drawn again on every poll (the device detail) keeps a typed draft in `MapCtl`, not in the component.
- The shell has no fixed side menu (#122): the page head holds the burger, the title and the version; the Map's status strip is positioned into that row by CSS (`.tiles`), static and wrapped below 1100 px.
- Dragging on the Map (#122) is `crates/web/src/drag.rs` (no hand-written JS: the house stack forbids it): document-level pointer listeners installed once from `mappage.rs`; it reads `data-place` off `rect.area`, `g.node` and a place's `text.col-title`, and hands a `Dropped` to the page, which posts it. The SVG is replaced on every change, so each move asks the DOM again; the drag's marks (ghost, line, "new place") live on `body`. The where-it-lands rules are pure (`before_at`, `place_before_at`) and unit-tested.
- The Scenes page (#168) is `crates/web/src/scenes.rs`, mounted outside the device poll (`(View::Scenes, _)` in `App`), so a draft, a preview or a result stays put. Its parts are small components sharing one `Page` of signals. A scene action answers `SceneReply` (`ok: false` + message for a refusal, never a 4xx the browser would log): read it with `reply`. Levels come from `/api/levels` for 60 s after a result, the last switch's difference only on open, after an action or on "Check again".
