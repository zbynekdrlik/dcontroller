# Provenance of the rig test's imported parts

Imported on 18.12.2026 for dcontroller#259 step 3 (the on-demand rig test, owner 18.12.2026 ~19:25; design: #259 comment "Design: the on-demand rig test"). camera-box keeps running its own copies until dcontroller's rig test replaces its manual run.

- Source: `zbynekdrlik/camera-box` (public), commit `ea4a9b528030cd2604b7d6265ff88751b0d2d715` (dev, 18.12.2026; it carries the load preflight of `af84b18d1b`, camera-box's comment of 18.12.2026 ~19:43 on #259: "Vendor this version").
- Read with `gh api repos/zbynekdrlik/camera-box/contents/<path>?ref=ea4a9b5280`; every file's git blob hash was checked against that commit's tree before the import.
- The test copy of `camera-set.sh` is mediabox's helper bundle v2.1.0's (`mediabox-helpers.tar.gz`, camera-box `c1b63a1599`, sha256 in the bundle's manifest `06f7c8a1…`; the same blob as that commit's `scripts/camera-set.sh`).
- The first commit of the import (`978b68f`) holds the files byte for byte; the commits after it change only what this file lists under "Changed".

## Files

| Here | camera-box path | Blob | Changed |
|---|---|---|---|
| `rig/bin/rig_links_check.py` | `scripts/rig_links_check.py` | `6725b10951c3` | `HERE`: `$RIG_MEDIABOX_SCRIPTS` when set, else its own directory (was: its own directory); `import os` for it. `venue()`: `STRIH_CAMERA_DEV1_NET=direct` (SNV) = the cameras' own `10.77.9` addresses (was dialled as `direct.62`). A service whose unit does not run reads "not running (inactive)", not "version not read" (unless the app itself says `state: on`) (`unknown`, `activating`, `reloading` are graded by the version). dcontroller#259 step 4: `pins()` reads camera-box main's pins live, the bundle's are the fallback, and the result's first note says which; `snapshot()` reads the boxes at the same time and keeps each camera's `capture_format`, `capture_fps` and `black` for the rig check; `--intercom-off CAMERA` (a rig in TEST): that camera's stopped intercom is a note, no fault; `CAMERA_HOST` names the cameras' first address. The pin files, the box facts (`strih-boxes/*.env`) and `obs_phase2.py` it reads from `HERE` are mediabox's: the rig test points `HERE` at the pinned helper bundle's `scripts/` (design point 5, `rig_artifacts.py`), never a copy here The strih's side from vswitcher when it cuts there (`vswitcher.py`, #329).. dcontroller#434: a stream PC that streamer has is read and driven there (`on_stream`, `stream`, `--of`); the grade ends what it started in the program it started it in; `repeated` and `dropped` of the program link, which only streamer says, are faults |
| `rig/lib/e2e-production-load.sh` | `scripts/lib/e2e-production-load.sh` | `23436636aa5f` (v1.8.41: the stop waits, then kills) | line 2: `# shellcheck disable=SC2016,SC1091` (camera-box checks its scripts at severity warning, `rig.yml` at style: the box-side text is single-quoted on purpose, `strih-box-facts.sh` is mediabox's); dcontroller#259: no camera is left out by name (camera-box's E2E leaves out cam2, which films its QR), only `PREFLIGHT_EXCLUDED_CAMS`; `E2E_LOAD_DISPLAY_CAMS=none` = no monitor; the phones of camera-box issue 1656 (`E2E_LOAD_PHONE_BIN`), taken over on 25.12.2026 from its `main` as they are, without its issue 1651 (a camera's own monitor: here `rig_test.py` decides that) |
| `rig/e2e-load/phones.sh` | `scripts/e2e-load/phones.sh` | `c88f34c50bf3` | no (its own directory beside `lib/`, so the lib finds it as `$_E2E_LOAD_LIB/../e2e-load/` unchanged) |
| `rig/e2e-load/shading.sh` | `scripts/e2e-load/shading.sh` | `a7f1d79a190b` | a camera's kelvin is read at `state.params.kelvin`, where bkshading publishes it (was `params.kelvin`, never there: 0 steps in every run); a line per camera that got no step, with its reason, and per camera whose writes failed; one report however often the stop signals |
| `rig/tests/test_rig_links_check_1563.py` | `tests/python/test_rig_links_check_1563.py` | `cfb9a883f8de` (v1.8.41) | the module path `rig/bin/rig_links_check.py`; 2 tests not imported (below) and the two imports only they used (`copy`, `json`); the test of a stopped service is dcontroller's own |
| `rig/tests/test_e2e_production_load_1569.py` | `tests/python/test_e2e_production_load_1569.py` | `8bbec59f3ed8` | the stand-in panel's cameras in bkshading's real shape and a test of the reasons (19.12.2026); path constants (`LIB`, `PHONES`, `SHADING`; `CAMSET` = `rig/tests/camera_box_copy/camera-set.sh`; `E2E` dropped with its tests); the start tests' environment names `E2E_LOAD_INTERKOM_SOURCE="STRIH-SNV (interkom)"` (the lib's fallback reads it from mediabox's `strih-box-facts.sh`, not here; the rig test always names the source); 4 tests not imported (below) |
| `rig/tests/test_e2e_load_preflight_1553.py` | `tests/python/test_e2e_load_preflight_1553.py` | `caae5d8e4a43` (v1.8.41) | no |
| `rig/tests/camera_box_copy/camera-set.sh` | `scripts/camera-set.sh` (bundle v2.1.0) | `634aa6b89fe9` | no; `rig/tests/camera_box_copy/.shellcheckrc` disables SC1091 there (it sources a bundle helper not copied here). A test fixture only (the load tests' camera resolver), never sourced by the rig tools, which take the bundle's; `test_rig_artifacts_259.py` pins it to the bundle `rig/pins.toml` names |

`rig/ruff.toml` ignores F811 (the fixture import a test's own `panel` shadows) and E741 (one-letter loop names) for the two imported load test files: camera-box's ruff does not select them, and the files stay as imported.

No file holds a literal password, token or key: the logins reach the load lib as `CAM_PW` / `STREAM_PW` (`SSHPASS`, never an argv); the tests use the words `campw` / `streampw`.

`rig/tests/camera_box_copy/rig-mode-state.sh` and `optical-chain-health.sh` are the same bundle's `scripts/lib/` files, for the tests of `rig-mode-read.sh`, which sources the bundle's own; the same test pins them.

## The release test (dcontroller#259, imported on 27.12.2026)

Source: `zbynekdrlik/camera-box`, commit `5f2ca3889c72992d8b496c6039d5415bf993cf13` (dev, 26.12.2026), its release test of a strih that vswitcher cuts (`scripts/vswitcher-e2e.sh`). Only what judges the sound came as code (`c898925`, byte for byte); camera-box removes its own when its release test ends (#259, step 5).

| Here | camera-box path | Blob | Changed |
|---|---|---|---|
| `rig/bin/release/program_audio_tones.py` | `scripts/program_audio_tones.py` | `ead031e7b022` | reads the raw float32 sound that `release/decode.py` writes (was: any recording through ffmpeg, by `read_channel` of `scripts/vban_sine_continuity.py`, which is not here); no `--stream`; since 1.16.4 a step is judged by the two tones against each other, not by both together alone (#259) |
| `rig/tests/test_program_audio_tones_1659.py` | `tests/python/test_program_audio_tones_1659.py` | `3998dee0f58e` | the module path; the track through the recording's codec (`test_the_recording_codec_keeps_the_fault_and_the_clean_track`) needs ffmpeg, which CI does not have: each channel is judged alone from a raw file in its place; the glide and the blocks of 912 and 1008 samples (#259) |

Written anew from the same commit, each a part of a module of `rig/bin/release/`: the painter's proof and its marker log and the arguments of `recording-verdict` (`lib/av-soak.sh`), the tones' request (`lib/program-audio-tones.sh`), the marker on the stream PC's OBS (`obs_burn_filter.py`), the paced copy (`lib/rec-pull-paced.sh`), vswitcher's counters (`vswitcher_e2e_judge.py`), the counters that are lost sound (`dante_loss_figures.py`), the windows (`switch_schedule.py`: here from the cuts that were made).

### The judge of the video on YouTube (imported on 27.12.2026)

Source: `zbynekdrlik/camera-box`, commit `d66b4f8789fdbc9dd79a11e44d14a490365ee124` (dev, 27.12.2026). `9bd25e5c` holds the files byte for byte, the commit after it changes what is listed. restreamer's release gate runs camera-box's copy of the same judge until it reads this test's report (#259, step 4).

| Here | camera-box path | Blob | Changed |
|---|---|---|---|
| `rig/bin/release/youtube/youtube_leg_ticks.py`, `_timeline.py`, `_audio.py`, `_verdict.py`, `_proc.py`, `_tiles.py` | `scripts/` the same names | `fbbb947ada87`, `5ca58cf58555`, `0906f0d66536`, `f9d94e0fada5`, `93614fffed2c`, `37648159cc90` | no |
| `rig/bin/release/youtube/program_audio_guard.py` | `scripts/program_audio_guard.py` | `c647722b982c` | `--url` is asked for (was: a default from camera-box's fleet list): the venue's facts name the stream PC |
| `rig/tests/youtube/test_youtube_leg_{ticks,verdict,runs,known_position,av_1080p,proc_signal}_1404.py`, `test_youtube_vod_fetch_retry_1404.py`, `test_youtube_vod_partial_video_1593.py`, `youtube_leg_fakes_1404.py`, `fixtures/` | `tests/python/`, `tests/fixtures/` | `e97731bde511`, `70fd8b32766f`, `4e186c6f0a4a`, `b9d7964c60fc`, `c9f0595de597`, `2b5d1e1fee65`, `6aa46ea63fc2`, `d211ca916583`, `fbffc7e7a252` | the paths. They run in a job of their own (`rig.yml`, `pytest-youtube`): OpenCV asks for a newer numpy than dev1's |
| `rig/tests/test_program_audio_guard_1404.py` | `tests/python/` the same name | `53db479ae61f` | the paths; the test of the default address and the one through the sampler's own server (`program_audio_http.py`, mediabox's) are not here |

`youtube_leg_e2e.py`, `youtube_leg_host.py`, `youtube_leg_obs.py`, `av_gate_session.py` and `lib/youtube-leg.sh` are not imported: `rig/bin/release/broadcast.py` has their work, on this runner's lease, clean-up and copies. Nor the capture of restreamer's input (`youtube_leg_tap.py`, report only).

## Not imported

| Test (camera-box `tests/python/`) | What it needs |
|---|---|
| `test_rig_links_check_1563.py::test_the_pins_come_from_the_pin_files` | the pin files (`obs-release.pin`, `capture-release.pin`, ...): mediabox's |
| `test_rig_links_check_1563.py::test_the_venue_comes_from_the_box_facts` | `scripts/strih-boxes/*.env`: mediabox's |
| `test_e2e_production_load_1569.py`: `test_the_e2e_starts_the_load_before_startrecord_and_stops_it_after_the_window`, `test_cleanup_stops_the_load_once`, `test_the_e2e_takes_its_tools_from_the_pin_and_builds_nothing` | read `scripts/recording-e2e.sh` (camera-box's full-path E2E) |
| `test_e2e_production_load_1569.py::test_the_pinned_probe_tools_carry_ndi_recv_probe` | reads `scripts/lib/capture-release.sh` (camera-box's capture pin reader) |

What replaces them here: `test_rig_test_259.py` checks that the rig test reads the pins and the venue from the helper bundle's directory (`RIG_MEDIABOX_SCRIPTS`) and that the probe tools it fetches carry `ndi-recv-probe`.
