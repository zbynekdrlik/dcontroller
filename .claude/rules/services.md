---
paths:
  - "crates/server/src/services.rs"
  - "crates/server/src/services/**"
  - "crates/server/tests/http_machine.rs"
  - "crates/api/src/service.rs"
  - "crates/api/src/service/**"
  - "crates/api/src/machines.rs"
  - "crates/api/src/machines/**"
---

# Rig services (server) and the machines' grouping

- Contract v2 (#260, `docs/rig-service-contract.md`) is read in `services::parse` into `api::service::Service` (`machine`, `state`, `switchable`, `contract`); the v2 types and `off()` / `switchable()` / `unreachable()` live in `crates/api/src/service/v2.rs`, so `service.rs` (over 1000 lines before #260) does not grow.
- A service id is `host:port` from `services::address`, which takes a host only as letters, digits, `.`, `-`, `_`: a machine service's listed `status_url` becomes such an id (`found::listed_id`), and a `?`, `#` or `@` would make the reader's URL (and a switch's token) go elsewhere. Keep that check if `address` is ever widened (IPv6).
- A tally service's lamps (#265) are `Service::lamps()` in `crates/api/src/service/lamp.rs` (beside `v2.rs`, so `service.rs` does not grow): a lamp is a leg by `links()`'s exact id rules (a test ties them), `None` while the service takes no tally numbers, does not answer (`error`) or is off, so a reader never warns on unknown.
- Slots: configured ones (`found: None`) and the ones a machine service's lists found (`services/found.rs`, bounded, logged once per change of a list, every list taken in again after any drop). A found slot that stopped answering is asked every `DOWN_EVERY`, never every round (a powered-off mediabox would hold every round up by its 2 s waits).
- A test that needs a service's status read: inside the crate `services.keep(id, Instant::now(), parse(id, body)?)` or `take_list`; from `tests/` (only the pub API) a loopback stand-in plus `services::start(services, stop)` and a bounded poll of `snapshot()` until the read is there, then `stop`. `Services::new(ids)` alone holds never-asked slots: no `machine`, no `state`.
- What a join may do is asked of `dcontroller_api::machines` (`held`, `refused`, `renamed_by`) over `parts_of(devices, video, services)`: the server (`machine.rs` `refusal`, from `devices_now`, the video report, the services snapshot) and the page (`machine::join_asked`) ask the same rule on the same parts. A new rule goes there with a test on the SNV shape in `machines/tests.rs`; a "what moves with a part" question includes what hangs from it (`under`): `group`'s hang rule takes it along once the part is in a machine, one of one part too.
- A part alone is a machine when it has a word or is joined to a name not its own, case aside (#260 "every PC reads as a PC": the one Dante device known of a PC, joined to the PC's name, is that machine of one row; joined to its own name, or not at all, it stays a box). `held` gives such a machine nothing: its `NOBODY` probe calls any single part whole, so without that rule the page and the server would refuse moving it into another machine.
- `went_by(parts, joins, machines)` (a machine its services name: `stored`, else the name of the machine its first row that stands in one stands in, by `group` again on the parts with `said`/`addresses` cleared and without the joins to a service's word) is read by the page only, for the place under it (`map/places.rs`); the server never calls it, so `group` keeps its cost for `held` / `refused`. `goes_by` (a machine called so; a part named so outside the machine asked from, alone or in a machine that reads its place under that name: own name, the name it went by, its first placed row) is the one rule for a box that keeps a name's place: the page's `stands_by` and `place_given_up_by` both ask it; a new "who owns this name" question asks it too.
- A request with `was` (a machine named anew, its name taken off, a row giving up the name its place is read under) moves the parts still joined to the old name only when they are off the Map (`machine.rs` `others`, `Store::set_machine_on` with `parts_now`'s names): a part on the Map is moved only by naming it in the request, so the confirm the page showed is all that changes. `set_machine` alone (tests) treats every part as off the Map.
- `held` joins the part to `NOBODY` (a control character no box or join name can hold): never let that name reach a caller or a stored join.
- Token files: `token_file` per `[[services]]` entry, read at each switch (`state::load_token`), refused when others may read the file; a test writes it with an explicit mode (`set_permissions`), and the E2E config `chmodSync`s it (node's `writeFileSync` mode applies only to a new file).
