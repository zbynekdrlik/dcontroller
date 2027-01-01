---
paths:
  - "crates/server/src/lipsync.rs"
  - "crates/server/src/lipsync/**"
  - "crates/server/tests/it/http_lipsync.rs"
  - "crates/api/src/lipsync.rs"
  - "crates/web/src/lipsync.rs"
  - "e2e/tests/lipsync.spec.ts"
---

# The broadcast's sound beside its picture (#457)

- `[lipsync] service, venue` in the box's config names who measures (mediabox's `lipsync` on dev2, one status for both halls: `/venues/<venue>`). It needs `[alarms] production` with `on_air`: without a broadcast nothing is said.
- Signs: the service's `offset_ms` is picture minus sound (`-80`: the sound comes 80 ms late); everything of ours is `late` (`+80`). The new setting is the old one minus `late`.
- A reading comes every 3 minutes and only from a clip with a speaking face: a whole service had one (27.12.2026), another 20 (30.12.2026). So one reading is said (amber), two offer the change. SyncNet reads in steps of 40 ms and the band is 30 (the owner, 17.9.2026): `api::verdict` asks for two in a row, and for one single step (40 ms) also that the mean of the last five is beyond the band. The newest one within the band ends an offer at once.
- A reading made up to 240 s after the setting moved may still be of the old one (`SETTLE_S`, mediabox's `KNOB_SETTLE_S`): not counted. Whoever moves the sound or a picture's delay (OBS's `inputs`), by hand in OBS too, starts the readings anew, and so does a start of mcontrol: a test's clip has to say a time four minutes ahead.
- Who takes a press: only a field whose schema says `x-live: true` (the contract's §1), for its limits, or a program the config names in `[lipsync] live = ["streamer"]` (streamer says it itself from 1.0.2 on; only Poprad still has the key, until its streamer is that new). OBS's service refused every save while it streams up to 1.2.3 (obs issue 226); streamer takes it only from the name `dcontroller-page` (streamer issue 30), under which it takes everything else too, so `Services::save_live` is that button's and nobody else's.
- What was changed here is remembered (`fixed`) only until the sound fits: a later lateness has another cause, and the way back would move it the wrong way.
- A look and a fix hold `turn`: a look between the save and its note would take our own change for somebody else's.
- The setting is moved, never the picture's delay: a later picture makes the whole broadcast later. OBS: `program_audio_offset_ms`; streamer: `soundMs` (65 ms at least).
- OBS and streamer keep a value each: after a change between the two the tile measures anew and offers it there too. mediabox's setup leaves a saved value alone; its `STRIH_PROGRAM_AUDIO_SYNC_MS` is only a new computer's first one (30.12.2026).
- The event entry `lip-sync` still judges the measuring service itself. Its red word about the lateness is left out of the Map's head while the tile says it, and after a change until the next reading (`Watch::covers`), its others (no sound, the measurement stuck) are not.
