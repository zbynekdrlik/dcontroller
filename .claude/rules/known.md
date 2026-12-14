---
paths:
  - "crates/server/src/known.rs"
  - "crates/server/src/known/**"
  - "crates/server/src/far/host.rs"
---

# Known devices: the rename follow, and the far host

- The known thread runs `Follower::pass` and then `Store::remember` every 30 s (`known::EVERY`). A test of the follow must do the same (`follow::tests::step`): `remember` overwrites the new name's row each pass, so from the next pass `record(new)` is this run's own write. A check of "the new name's own records" that reads the store alone passes in a test that never calls `remember` and fails on the box (#217, round 9).
- The new name's record from before it came up lives in its sighting (`Sightings::see_with`, taken before `remember`). Two checks read it: `follows()` (another box or another port: always its own) and `Follower::pass` (this box, this port: only the reverse of a rename this run followed). Both are needed; removing either one merged another box's history in a review probe (#217, rounds 10-11).
- A row with no clock id and no MAC is a name listed before its first read: it is no evidence of another box (#217, round 10).
- `same_app` compares maker and model field by field from like sources: the view takes each from product info when present, else from the mDNS record; a partial product info mixes the two.
- Every follow is a Changes entry (`rename`/`follow`, user `device status`); the scenes never move with it, only with the confirmed re-route (`reroute::scenes_after`) or a scene's confirmed "Use new names" (#251, `POST /api/scenes/rename`, `scenes/renames.rs`).
- The scenes' rename resolver (#251) uses `known::renamed_as` (one device: `renamed_to`'s predicate) and `same_box`; a change to either moves which scene rows are held. Its rule (`by_record`): the box's device on the old ARC port with the scene's channels, unless another port has them too (unsure); else the one device of the box with them on another port; a device of the box on the old port (or listed later there) without them is unsure, never off (it may be the old one renamed with a label changed). Only with no device of the box under another name is the old name off.
- `far/host.rs` (ureq 2.12): an EOF after the request reads as `ConnectionAborted`, a server that holds the request as `TimedOut`/`WouldBlock`; both are `Refused` ("gave no answer"), since the request may have run. Only no connection, no name, or nothing sent is `Down`. The agent keeps no idle connection (`max_idle_connections(0)`): a pooled socket the server reset would fail before anything is sent and read as `Refused`.
