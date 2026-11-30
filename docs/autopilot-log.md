# autopilot log

- #168 (Dante patch scenes, code part): commits 2c94498, fae7783, 6ff3ea2, 6a467db on PR #170. Tests: scenes::tests (store, draft, preview, plan, run_steps, drift, row keys), the http scenes route test, E2E scenes.spec.ts. Addendum 2 (managed elsewhere) was built, then removed per addendum 3 (last switch + switch again). Every scene step reads the receivers live over ARC first; refusals are 200 SceneReply.
