---
paths:
  - "e2e/**"
---

# E2E gotchas

- Playwright `hasText` matches a substring, case aside: `th` "Software" also hits "Dante software". Match a table row by its exact header: `getByRole("rowheader", { name, exact: true })`.
- After a commit, rebuild both the web (`trunk build`) and the server before a local run: the dashboard test compares their versions, and a stale build of either fails it.
- dstack's own device (`e2e/fixtures/device.toml`) answers settings, product and board info like hardware. Assert what it is configured with; take versions from `/api/devices` and check that the page shows the same.
- The start page is the Map (#122): a spec opens its page by hash (`/#routing`, `/#map/devices`, `/#map/device/<name>`), never relying on `/`. Overview and Devices are gone (#130): a device's card is `map-device-body` on `#map/device/<name>`, always open.
- uPlot draws axis labels on the canvas: assert chart text through `.u-legend`, not `.u-axis`.
- The recorder needs a few seconds of heartbeats before the latency page or the overview has rows: wait on the row (timeout 30–40 s), not on a sleep.
- Run the suite only through `e2e/isolated.sh npx playwright test …` (#95): a network namespace with a dummy `e2e0`. `playwright.config.ts` refuses any other run, because the suite's packets (a test device, fake dstack peers, mDNS floods, 96 s browsers) would reach the real Dante network the host sits on. It needs unprivileged user namespaces; CI turns off AppArmor's restriction with sudo.
- A size check (a phone layout's height) waits for every part it measures, e.g. the mDNS tile that comes on its own poll; CI's font is wider than a dev box's, so text wraps more there.
- A Map line or Links row comes from the subscriptions at once; its figures (`/api/links`) come once the recorder has seconds of the hour, and the page reads them on its own 10 s poll: poll the API for the figure, then give the page's cell a 30 s timeout.
- The suite's server can start before global-setup's stand-ins (dsync nodes, the video node list): a reader's first read fails and is stored as such. Poll the API until the stand-in's answer is there; never assert on the first stored point.
- The menu is behind a burger (#122): a spec changes page with `nav(page, "clock")` from `e2e/env.ts`, never a bare click on `tab-…` (it is off the screen until the burger opens it).
- On the Map `.hit` is also every line's wide click path (`path.hit`): a device looked for is `.node.hit`.
- The Map's SVG is replaced whenever its data changes: a `boundingBox()` of a box can come back `null` for a moment; retry it. Video nodes appear only after the server's first good read of the stand-in list (up to a minute after start), and only on the Map's Video view (#124, the default is Audio): a spec that needs one more audio box (a second place, "no place set") subscribes the test device to a source that is not on the network and unsubscribes in `finally`.
- A device a spec switches on and off (#122, `map.spec.ts` "switched off") is `dstack-dev` on the namespace's third address 10.199.0.3 (`isolated.sh`) with its own `--control` socket (without it dstack-dev exits, looking for /run/dstack). The spec forgets it at the end (`POST /api/forget`), so later specs see no extra box.
- The stand-in cambox reports its own `out` connections (camera-box 1.8.19 shape), the same flows as the OBS stand-in's `in`: a spec picks a video connection by `id` or `direction === "in"`, never by `source` alone or by `connections[0]`. Only `in` connections are Map lines.
- Chromium logs every non-2xx answer as a console error ("Failed to load resource"), so a refusal the page expects must be a `200` answer with `ok: false` (the Scenes API's `SceneReply`, #168), or the zero-console assertion fails.
- dstack's own device can take ~8 s to resolve a subscription set right after the same one was removed (#168, 30.11.2026): a spec that unsubscribes and subscribes again waits on the read-back (the scene switch re-reads up to 15 s), never on a short timeout.
- Since the flow check (#163) a device is read every 3 s for 2 min after a subscription of it changes state or source, or its transmitter re-announces: transient states (Stage L unresolved for a few seconds after status.spec's `tx-end`) now reach the page. A spec's "nothing wrong yet" precondition waits (30 s), never the default 5 s.
- The flow check's carried path is E2E-tested with the test device's live self-flow (`carriage.spec.ts`); dstack-dev cannot hold an empty slot (`tx-end` ends the whole flow), so the flagged path lives in the unit tests (`crates/server/src/carriage/tests.rs`, `crates/web/src/carriage.rs`).
- When a video node list is unread or a node does not answer, the connections tile (warn) and the Video view (`map-video-trouble`) name it; a node "not asked yet" is none, so with every stand-in answering the note is absent.
- The stand-in cambox loses one frame per read at its own capture from its fourth read on (#124): its node in `/api/video` carries `capture`, its Map box a `map-node-capture` badge; the OBS stand-in counts none (`capture: null`).
- The dsync stand-in `DSYNC.up` can be told to lose its lock and get it back (`GET http://${DSYNC.up}/lock?locked=0` / `=1`, `dsync-alarm.spec.ts`): a spec that uses it restores it in `finally`, since later specs expect it locked. Its alarm (`dsync-alarm`) is on every page; `DSYNC.down` (no answer) and `DSYNC.newer` raise none.
- A local run while you commit: the page reloads itself when the server's version differs (dashboard, upgrade-alarms fail on it). Commit first, then build both and run.
- Two devices with one name (#169, `samename.spec.ts`): two `dstack-dev` with `e2e/fixtures/twin-device.toml` on 10.199.0.3 and 10.199.0.4 (`isolated.sh`'s fourth address; dstack's device id comes from the address, so they differ). dstack names them only after 30 s side by side: poll `/api/devices` `same_names` (up to 4 min), never a sleep. The spec stops both, waits until the name is off the list and forgets it. A `status` testid is not the page's loading line only (Routing uses it too): wait for an `/api/devices` response instead.
- The whole suite takes ~15 min, longer than one tool call: run the specs you touched locally and let CI's `e2e` job run the rest.
