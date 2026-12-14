---
paths:
  - "crates/server/src/scenes.rs"
  - "crates/server/src/scenes/**"
---

# Scenes: the read-back and the arrival

- The switch and the arrival (`scenes/follow.rs`) share `Scenes::read_back`. Its loop (`settle`) and its rows' results (`read_rows`) are pure over injected reads, device list and wait: test them through `read_rows` with a counting reader (`scenes/tests/read_back.rs` `settled`, `read_back_of`, `read_back_two` for two receivers), never with a sleep or the network.
- A row waits (`settling`) only when all of these hold: its action is `changed` or `kept`, its source is listed now, its channel reads `pending`, and from the source the scene asks. On an arrival the rows are usually `kept`: a receiver that just booted holds the subscription in its own memory and resolves it a second later (#258: a kept row that did not wait logged every such arrival as failed). A `failed` or `held` row and a source that is not listed never wait.
- An arrival holds the switch lock (`Scenes.lock`, taken per due receiver in `follow`) through its read-back, as a switch does: a switch, save, delete or rename asked meanwhile starts after it (up to `SETTLE_READS` × `SETTLE_EVERY` per arrival). Letting the lock go before the read-back is not a mechanical change: a switch could land during it, the arrival would read the new scene's rows and log a failed `arrival` entry (its `is_target` branch logs with the result as read).
- A re-read that fails after a good read of the same receiver keeps the good read and ends that receiver's wait (`settle`'s `ended`, #258, main session's decision 14.12.2026): it is read no more, its rows no longer hold the loop and are judged on the good read, and the failure is a warning with device and attempt. So one lost ARC reply is no "not read back" (a row still `pending` in the kept read stays not as the scene, so that read-back still ends not ok; the settled line counts the ended receivers), and a receiver that dies mid-wait costs one failed read under the switch lock, not the whole bound. Both halves go together: keeping the read without ending the wait would wait on a stale `pending` read to the bound. A receiver whose FIRST read fails has nothing to keep: it is read again while another receiver waits and stays "not read back" when no read answers.
- `scenes.rs` is near 1000 lines (958 after #258's re-read rule; its tests are in `scenes/tests/`, `tests.rs` 658 lines): a new part goes into its own file under `scenes/`, like `compare.rs`, `follow.rs`, `renames.rs`.
