---
paths:
  - "crates/server/src/rigtest.rs"
  - "crates/server/src/rigtest/**"
  - "crates/server/tests/http_rigtest.rs"
  - "crates/api/src/rigtest.rs"
  - "crates/web/src/rigtest.rs"
  - "e2e/tests/rigtest.spec.ts"
---

# The on-demand rig test: the box's side (#259 step 3)

- The test runs on dev1's rig server (`rig/bin/rig-test`, its `POST /rig-test/start`), never on a venue box: the box only forwards (design comment 7850349801 on #259; the load generators, the lease's lockdir and the grading are dev1's). The contract it speaks: `POST /rig-test/start {venue, minutes}` + `Authorization: Bearer <token>` → 202 `{id}` | 409 / 400 `{error}` | 401; `GET /rig-test.json` → `{running: [{id, venue, minutes, started}], runs: [report, newest first]}`, a report `{id, venue, minutes, started, ended, verdict: pass|fail|error, steps: [{step, ok, lines}]}`, times RFC 3339. A change of it is a change on both sides in one step (the rig lane's server and `rigtest.rs` here).
- Config `[rig_test] url, venue, token_file` (site facts, `deny_unknown_fields`, `rigtest::check` at load): the url is `http://` and a host only (a path, query or user would send the token elsewhere; ureq has no TLS here), the venue 1-16 of `[a-z0-9-]` (the page's confirm stays under 60 characters), the token file absolute. The token goes over plain HTTP: the url is dev1's tailnet address (WireGuard carries it; from PP the hop to the subnet router `companion-pp` is the venue LAN). Without it both routes say `rigtest::NOT_HERE` ("no rig test on this box") and the page shows only that line.
- The token is read at EACH start through the one token rule, `services::state::load_token` (refused when others may read the file, `root:dcontroller 0640` on a box; `Token::expose` only into the header). It is never logged or answered: the HTTP test and the spec check Changes for it. The request goes through `services::send` (any status is an `Answer`; `services::refusal` words a refusal), crate-visible for this.
- `POST /api/rigtest/start {minutes}` (1-120, `MAX_MINUTES`, refused unsent otherwise) is an operator action: every try is a Changes entry (kind `rig-test`, what `start`, `rx_device` the venue, `name_asked` "N min", `name_after` the run's id, the answer's words), a refusal too, as `far_action` does. One start at a time from a box (`starting`); the rig server refuses a second of the venue (409), which the page shows in its words. A refusal's words are cut to `ANSWER_TEXT` (300) by `services::refusal`, for services too. On a box without `[rig_test]` a start (only an API call can send one) is logged under `NO_VENUE` ("this box").
- `GET /api/rigtest` reads `/rig-test.json` with `READ_WAIT` (3 s, the page asks every 10 s) and gives this venue's runs only (`of_venue`: exact venue, reports sorted newest first by start, at most `RUNS_SHOWN`), times as unix seconds (`unix_of`, `None` when one does not read). An unread rig server is `error` in a 200 (logged once per change of the error, `note_read`). Every answer is a 200: Chromium logs any other.
- The rig server's shapes are read tolerantly (`#[serde(default)]`, times `Option<String>`): a field it adds or leaves out never blanks the page; only a body that is no JSON at all is "did not read".
- E2E: the stand-in `startRig` (`RIG` in `env.ts`) runs a start for `RIG.runMs` (12 s) whatever its minutes, then lists its report (fail, readiness first); a report of `RIG.other` is always listed and must never show. `/_test/starts` is what each start sent (token right or not, venue, minutes), `/_test/reset` forgets the suite's runs (the spec resets before and in `finally`). The spec writes a wrong token into `RIG.tokenFile` to see the 401 and puts it back in `finally` (`writeFileSync` keeps the file's 0640).
