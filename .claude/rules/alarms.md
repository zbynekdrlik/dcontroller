---
paths:
  - "crates/server/src/alarms.rs"
  - "crates/server/src/alarms/**"
  - "crates/server/tests/http_alarms.rs"
  - "crates/api/src/alarms.rs"
  - "crates/api/src/rules.rs"
  - "crates/web/src/alarms.rs"
  - "e2e/tests/alarms.spec.ts"
---

# The venue's alarms (#259 step 5)

Design: #259 comment 7892129919. The venue's box judges by itself every 5 s, with no page open and no request of its own to any machine; nothing here tells anybody (the delivery is `rig/watch`'s, a later part).

- Parts: `alarms.rs` (the loop `Judge::look`, `GET /api/alarms`), `production.rs` (does a production run), `judge.rs` (pure: the readers' state to one `Verdict` per key), `track.rs` (pure: verdicts and times to starts and ends), `store.rs` (the `alarm` table, schema step 24; the one losses query). Page: `web/src/alarms.rs`, one line on every page.
- A `Verdict` is `Wrong`, `Over` or `Part(cause's key)`; no verdict means nobody can tell now. Silence is the alarm of what is silent, never the end of another alarm: never judge a value without its age (`STUCK` 180 s with no error from its reader: the reader itself stands still, `reader:<name>`), and never say `Over` for something not read.
- Keys are what the DB and the delivery know an alarm by: `event:<name>`, `silent:<OBS node>`, `list` (the node list never read), `still:<line id>`, `lost:<line id>`, `capture:<camera>`, `clock:<device>`, `clock-service:<node>`, `clocks`, `reader:<name>`. At most one open per key. A key renamed orphans the open rows of a running venue.
- Holds for / over for, seconds: OBS box silent 15/30 (its reader already waited three asks), reader 10/30, event entry 60/60, frames that stand still 30/30 (an event's `video_line` too), pictures lost 10/60 (over the Map's 5 minutes, so a single loss lasts about 6), camera capture 30/60, clock 20/60. The held time adds up over gaps shorter than the clear time, so a fault that flaps is one alarm; time nobody could judge counts for neither.
- The rules the page colours by are `api/src/rules.rs` (`video_state`, `capture_state`, `lost_clocks`): an alarm takes the Map's red, never a threshold of its own. A line's loss is the Map's 5 minutes from the DB (`Store::losses`, one query for all by the index on the time; a test checks the plan). OBS's Dante audio counts like a line's pictures (samples lost), never as frames that stand still.
- One cause, one alarm (`judge.rs` `Gone`): a silent OBS box takes its lines in and out, the event entries of services on its host, of its Dante devices (`<box>-…`, the rig's naming) and of its own lines; a camera that does not answer is its event entry, which takes its line, its capture, its screen and every entry whose pointer names it (`/cameras/cam2/control`); entries of one service that is off are the first one's; three or more clocks at once, at least half of those heard, are `clocks`. A part still waiting is forgotten, an open one ends as `part of: …` once its cause is an alarm.
- What a line or a camera lost before the production began, or while (and 20 s after) it was part of another open alarm, never counts as its own loss (`Judge::after`, `store::After`): the Map stays red for its 5 minutes, the alarm does not start a second time for one fault. A loss in a freeze too short to be an alarm counts.
- Who can act is the service's app (`project`: a table only for apps whose repo is called otherwise), or the fixed project of our own kinds. Never a site fact.
- Production: `[alarms] production = { service, pointer, equals }`, checked as an `[[event]]` entry. On at once, off after 60 s of "no". An answer counts for 10 minutes, then nobody knows, which is judged as a production. **One exception beyond the design:** a service that last said "no" (or never spoke) while no OBS box answers is a rig switched off after its production, so no production. Without it every weekday with the rig off would be one long production of false alarms (at PP the stream PC that says it is off with the rest). A last "yes", or alarms open from before a restart, keep it judged however silent the rig is.
- Right after a start nothing is said of what no reader has answered yet; what never answers counts after `START` (120 s). An alarm open from before the start goes on as the same row, or ends at the first look that can tell ("over while dcontroller was not running", its end that look's time).
- The DB gets one write at a start and one at an end. What it does not take waits in order and is tried at every look; the open alarms are served from memory, so a failing DB hides none.
- Waits go by the monotonic clock, the rows by the wall clock; an end is never before its start.
- `judged_s` in the answer is the age of the judge's last look: a thread that died shows on the page after 60 s ("Alarms not judged for …").
- Locks: copy one reader's state, let go, take the next; ask the DB with no reader's lock held (the video reader writes the DB under its own write lock).
- Tests: `judge/tests.rs` has the SNV shape (`well()`); a new kind of condition gets its case there, its gone-for-good case in `no_longer` and its line in the table above. A field the judge reads of a line must be in `readiness::video_now` (the E2E found the missing source that every fixture had). `alarms/tests.rs` runs the real loop with given times, never a sleep.
- E2E: the intercom hub's double says the suite's production (`event_live`, `POST /_test/live?on=1`), false in every other spec. The stand-ins always lose pictures, so a production left on puts the alarm line on every page of the specs after it: turn it off in `finally`. `GET http://${VIDEO.nodes}/_test/still?on=1` freezes the OBS input's frames.
