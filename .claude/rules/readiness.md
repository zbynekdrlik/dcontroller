---
paths:
  - "crates/server/src/readiness.rs"
  - "crates/server/src/readiness/**"
  - "crates/server/src/video/received.rs"
  - "crates/server/tests/http_readiness.rs"
  - "crates/api/src/readiness.rs"
  - "crates/web/src/readiness.rs"
  - "e2e/tests/readiness.spec.ts"
---

# The venue's event set (#294)

- The box's config names every machine and screen an event needs, `[[event]] name` (the owner's word, shown as is, ≤ 64 characters, none twice) with exactly ONE read: `service` (an id `[[services]]` names, checked at load by `readiness::check` against `services::check`'s ids; a service a machine service only found cannot be named), optionally `pointer` (a JSON pointer to a field of its status, `/…`; `""` and `/` are refused: they compare the whole status) + `equals` (default `true`, numbers by value); `device` (a Dante device listed now); `video` (a video node answering); `video_line` (a video connection id, exact). A site fact: never in code.
- `readiness::judge` (pure, config order) says each ok / off / idle with a plain `why`: a service is off on no answer, "not asked yet" or `state: off`; with a `pointer` the field alone decides (idle when missing / not equal; the service's own health may be about another part, a presenter's other TV), else idle on health bad (its first problem) or no health; ok at health ok or warn. A device off when not listed (or no discovery on the box). A video node off on any node error. A video line off when no node reports it or not for more than `LINE_FRESH_S` (30 s, the reader's three reads), idle on 0 frames in the newest read or on a counting node's first read (`counts_received` with no `received`; a frozen input reads the same, so never ok before the next read), ok on frames; a line its node counts no frames of is idle when its node's quality is bad (camera-box keeps the last fps of a dead output), then by its fps, else ok while reported.
- "Receiving" is `VideoConn.received`: what camera-box's `frames_received` grew by in the newest read (`video/received.rs` `delta_received`, the reader's `Counters.received`; a new run or a fallen count from zero; the same run's follower restarted (`counters_since` moved, the count cumulative) its growth; across a timed-out ask its growth since the last read that answered (a frozen input reads 0 one read later, never a red flash for one missed ask); `None` on the first read or a node that counts none; `VideoConn.counts_received` tells them apart). A frozen NDI input (resolume-pp off behind `ndi:strih-pp:CG-obs`) keeps being reported with the same count, latency and an answering node: never judge a line by its latency or age alone. With no count, a JPEG XS window's fps decides, else being reported.
- A thing's verdict is its project's (ROZHODNUTÉ on #294): a new "is it doing its job" read is a field of that project's contract v2 status named by `pointer`, or a health it judges itself, never dcontroller reading the project's private endpoints.
- The reads are the readers' live state, never the history DB: `readiness::video_now` builds what `judge` reads of the video network from `video::live` (the same extraction `video::report` starts with), so a DB that fails turns no entry off and the Map's 10 s read costs no queries. `ReadyState`'s serde default is `off`: an item that names no state is never ready.
- `GET /api/readiness` (`readiness::route`; an empty set reads nothing) logs an entry not ok at the first answer and every change of state after it, once, when the set is read (`Event::judged` holds its memory across the judge, the compare and the log lines, so two reads at once never log an older answer after a newer one). The Map's strip tile is `web/src/readiness.rs` (`web.md`).
