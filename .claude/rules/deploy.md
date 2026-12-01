---
paths:
  - "deploy/**"
---

# Deploy gotchas

- Build the bundle (`deploy/package.sh`) only after main's CI has tagged the merge (`version-check` job pushes `v<version>`), then `git fetch --tags`: a bundle built before the tag reads `v0.1.N-dev.K` on the dashboard (#178, 1.12.2026). `git describe --tags` must print the bare `v0.1.N` first.
- A page check after a deploy needs the full app: the box's standing read-only proxy answers only some API paths (403 for the page). Start a temporary TCP forwarder from the box's tailscale address to its loopback port, open a fresh page, close it, then stop the forwarder (the private site notes name the boxes and ports).
