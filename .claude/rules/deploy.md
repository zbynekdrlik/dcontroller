---
paths:
  - "deploy/**"
---

# Deploy gotchas

- Build the bundle (`deploy/package.sh`) only after main's CI has tagged the merge (`version-check` job pushes `v<version>`), then `git fetch --tags`: a bundle built before the tag reads `v0.1.N-dev.K` on the dashboard (#178, 1.12.2026). `git describe --tags` must print the bare `v0.1.N` first.
- A page check after a deploy needs the full app: the box's standing read-only proxy answers only some API paths (403 for the page). Start a temporary TCP forwarder from the box's tailscale address to its loopback port, open a fresh page, close it, then stop the forwarder (the private site notes name the boxes and ports).
- Stopping that forwarder over the fleet `Shell`: `pkill -f dcfwd.py` (or `pgrep -f 'python3 /tmp/dcfwd.py'`) also matches the Shell's own `bash -c` line and kills it (exit -15). Anchor the pattern: `for p in $(pgrep -f '^python3 /tmp/dcfwd'); do kill $p; done`. Start it with `setsid nohup … < /dev/null &`; the Shell call that starts it can still time out (8.12.2026, both boxes) while the forwarder runs: check with a second call (`pgrep -af '^python3 /tmp/dcfwd'`, `ss -ltn`) before treating it as a failure. `/tmp` is cleared on both boxes now and then: expect no `/tmp/dcfwd.py` and write it again — a stdlib `asyncio.start_server` on the box's own tailscale address (`tailscale ip -4`) and a free port, each connection piped both ways to `127.0.0.1:<the service's port>` (one file, ~20 lines, no package).
- A live check of a rename made outside dcontroller (#217): `cargo build --release --example arc_rename`, `airuleset.py share --private` it, fetch it on the box from dev1's tailscale address, then `arc_rename <the box's Dante leg ip> <device ARC ip:port> device 0 <test name>` (a far bridge's ARC port is its `ports[0]`). Use a free RX channel of a device (`/api/devices`, no source) as the test receiver, restore it after, rename the device back, and `POST /api/forget` the test name so the Map keeps no box of it. A far bridge takes a dtray PLAN/RENAME only from its configured sender's address: that path cannot be sent from the box.
