# mcontrol

Web Dante controller, so Dante control does not depend on a Windows PC with Dante Controller on the Dante network.

- All Dante protocol code lives in dstack. A protocol need or bug is a ticket in `zbynekdrlik/dstack`; this project only moves the stack version.
- Every change in the UI is an explicit, confirmed, logged action.
- A temporary test change of another Dante device's subscription or setting is the work: do it, log it on the ticket (device, what changed, times), and restore the original right after. Ask no approval question; the owner guards live events and stops the work himself.
- Never write "needs the owner's approval/decision" into a ticket without asking it in the same turn (❓) or labelling the ticket `needs-answer` / `needs-owner-action`.
- PP follows SNV (owner 27.12.2026, #347): a release or a setting that works at SNV goes to PP in the same go, outside PP's events, with no question. A change is finished when it is at both venues.
- `camera-box` is called `mediabox` since 29.12.2026: repository, account and peer name (#427). Older texts here say camera-box; a message to that name reaches nobody.
- mcontrol allots the rig (owner 30.12.2026, #445): it books every project's hours, keeps the order of the day and offers free hours to whoever waits; mediabox sets up the PCs and their services. Nobody gets a computer for days. How: `rig/README.md` "Who has the rig, and when".
- Site specifics (which boxes, nodes and services, their addresses) live in each box's config, never hard-coded in the code.
- Which number a release raises (owner 24.12.2026, #342): a fix the last, a new function the middle one (the last goes to 0), a big rebuild the first.
- Bump the version with `tools/bump-version.sh <x.y.z>`: it also removes the older versions' build outputs, which filled dev1's disk (#327). A new integration test is a module of `crates/server/tests/it/main.rs`, never a file directly in `tests/`.

<!-- airuleset:tray=n/a server on the event box behind Cloudflare Access; users open it in a browser, no desktop user runs it -->

## Playbook router
- Start here: `docs/HANDOVER.md`
- E2E → `.claude/rules/e2e.md` (auto-loads on `e2e/**`)
- Web app → `.claude/rules/web.md` (auto-loads on `crates/web/**`)
- Deploy → `.claude/rules/deploy.md` (auto-loads on `deploy/**`)
- dstack pin → `.claude/rules/dstack-pin.md` (auto-loads on `crates/server/Cargo.toml`)
- Known devices / rename follow / far host / carried rename → `.claude/rules/known.md` (auto-loads on `crates/server/src/known/**`, `far/host.rs`, `carry/**`)
- Scenes: read-back, arrival, switch lock → `.claude/rules/scenes.md` (auto-loads on `crates/server/src/scenes.rs`, `scenes/**`)
- Event readiness (`[[event]]`, `/api/readiness`, the event tile) → `.claude/rules/readiness.md` (auto-loads on the `readiness` files, `video/received.rs`)
- The venue's alarms (`[alarms]`, `/api/alarms`, the judge, the line on every page) → `.claude/rules/alarms.md` (auto-loads on the `alarms` files, `api/src/rules.rs`)
- The broadcast's sound beside its picture (`[lipsync]`, `/api/lipsync`, the Lip sync tile and its button) → `.claude/rules/lipsync.md` (auto-loads on the `lipsync` files)
- The plan of events (`/api/events`, the Events page, who is told) → `docs/HANDOVER.md` "The plan of the venue's events", `rig/README.md` "The event watch"
- Who works in the band's Ableton / the hall's mix (`[[lock]]`, `/api/locks`) → `docs/work-locks.md`
- May a computer change a program now (`/api/may-change`, `[rig_test.computers]`) → `docs/may-change.md`
- The rig test from the page (`[rig_test]`, `/api/rigtest`, the Rig test page) → `.claude/rules/rigtest.md` (auto-loads on the `rigtest` files)
- Rig services, contract v2, what a machine join may do → `.claude/rules/services.md` (auto-loads on `crates/server/src/services*`, `crates/api/src/service*`, `crates/api/src/machines*`)
- Switch ports (MNDP, SNMP, MAC table) → `.claude/rules/switches.md` (auto-loads on `crates/server/src/switches*`, the web's switch files, `e2e/fake-switch.ts`)
- Whole-rig tooling from camera-box (install from a tag, lease, CI lane) → `.claude/rules/rig.md` (auto-loads on `rig/**`)
