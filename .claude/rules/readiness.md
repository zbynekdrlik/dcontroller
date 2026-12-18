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

- The box's config names every machine and screen an event needs, `[[event]] name` (the owner's word, shown as is, ≤ 64 characters, none twice) with exactly ONE read: `service` (an id `[[services]]` names, checked at load by `readiness::check` against `services::check`'s ids; a service a machine service only found cannot be named), optionally `pointer` (a JSON pointer into its status) + `equals` (default `true`, numbers by value); `device` (a Dante device listed now); `video` (a video node answering); `video_line` (a video connection id, exact). A site fact: never in code.
- `readiness::judge` (pure, config order) says each ok / off / idle with a plain `why`: a service is off on no answer, "not asked yet" or `state: off`, idle on health bad (its first problem), no health, or the pointer missing / not equal; ok at health ok or warn. A device off when not listed (or no discovery on the box). A video node off on any node error. A video line off when no node reports it or not for more than `LINE_FRESH_S` (30 s, the reader's three reads), idle on 0 frames in the newest read, ok on frames.
- "Receiving" is `VideoConn.received`: what camera-box's `frames_received` grew by in the newest read (`video/received.rs` `delta_received`, the reader's `Counters.received`; a new run, reconnect or fallen count from zero; `None` on the first read or a node that counts none). A frozen NDI input (resolume-pp off behind `ndi:strih-pp:CG-obs`) keeps being reported with the same count, latency and an answering node: never judge a line by its latency or age alone. With no count, a JPEG XS window's fps decides, else being reported.
- A thing's verdict is its project's (ROZHODNUTÉ on #294): a new "is it doing its job" read is a field of that project's contract v2 status named by `pointer`, or a health it judges itself, never dcontroller reading the project's private endpoints.
- `GET /api/readiness` (`readiness::route`, blocking: `video::report` reads the history DB; an empty set reads nothing) logs each entry's change of state once (`Event::changes`: warn when not ok, info when back). The Map's strip tile is `web/src/readiness.rs` (`web.md`).
