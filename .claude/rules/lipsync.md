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
- A reading comes every 3 minutes and only from a clip with a speaking face: a whole service had one (27.12.2026), another 20 (30.12.2026). So one reading is said (amber), two offer the change. SyncNet reads in steps of 40 ms and the band is 30 (the owner, 17.9.2026): judged is the median of the last five.
- A reading made up to 240 s after the setting moved may still be of the old one (`SETTLE_S`, mediabox's `KNOB_SETTLE_S`): not counted. Whoever moves the setting, by hand in OBS too, starts the readings anew.
- The setting is moved, never the picture's delay, although the measuring service's own words advise that: a later picture makes the whole broadcast later. OBS: `program_audio_offset_ms`; streamer: `soundMs` (65 ms at least).
- mediabox's setup keeps OBS's value too (`STRIH_PROGRAM_AUDIO_SYNC_MS`): one changed here is put back by the next setup until that takes it over.
- The event entry `lip-sync` still judges the measuring service itself. Its red word about the lateness is left out of the Map's head while the tile says it (`Lipsync::says`), its others (no sound, the measurement stuck) are not.
