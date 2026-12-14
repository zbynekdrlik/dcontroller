---
paths:
  - "crates/server/src/scenes.rs"
  - "crates/server/src/scenes/**"
---

# Scenes: the read-back and the arrival

- The switch and the arrival (`scenes/follow.rs`) share `Scenes::read_back`. Its loop (`settle`) and its rows' results (`read_rows`) are pure over injected reads, device list and wait: test them through `read_rows` with a counting reader (`scenes/tests.rs` `settled`, `read_back_of`), never with a sleep or the network.
- A row waits (`settling`) only when all of these hold: its action is `changed` or `kept`, its source is listed now, its channel reads `pending`, and from the source the scene asks. On an arrival the rows are usually `kept`: a receiver that just booted holds the subscription in its own memory and resolves it a second later (#258: a kept row that did not wait logged every such arrival as failed). A `failed` or `held` row and a source that is not listed never wait.
- An arrival holds the switch lock (`Scenes.lock`, taken per due receiver in `follow`) through its read-back, as a switch does: a switch, save, delete or rename asked meanwhile starts after it (up to `SETTLE_READS` × `SETTLE_EVERY` per arrival). Letting the lock go before the read-back is not a mechanical change: a switch could land during it, the arrival would read the new scene's rows and log a failed `arrival` entry (its `is_target` branch logs with the result as read).
- A failed re-read of a receiver replaces its earlier good read, so a lost ARC reply during the wait ends as "not read back". Keeping the earlier read would make a receiver that dies mid-wait cost the whole bound of failed reads under the switch lock: change both together or neither.
- `scenes.rs` is near 1000 lines (935 after #258): a new part goes into its own file under `scenes/`, like `compare.rs`, `follow.rs`, `renames.rs`.
