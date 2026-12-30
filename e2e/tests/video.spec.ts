import { test, expect, type ConsoleMessage } from "@playwright/test";
import { QUALITY, VIDEO, allProblems, clickBox, nav, pointAt, problem } from "../env";

// The video network on the Map (#124 phase 1): camera-box's node list and
// nodes, stood in by global-setup.ts after its draft contract
// (camera-box#1540). The OBS node's input from the cambox loses a frame per
// read after its third: its line turns red and its chart shows the losses.

// A video line's choice on the Map, as `map::Sel::hash` writes it.
const videoEdge = (conn: string) =>
  `#map/video/${encodeURIComponent(conn).replace(/[!'()*]/g, (x) => "%" + x.charCodeAt(0).toString(16).toUpperCase())}`;

test("a video connection is a line of its own on the Map, red with frames lost, its chart a click away", async ({ page }) => {
  test.setTimeout(150_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  // The server reads the list and the nodes and keeps what each read added.
  const video = async () => (await page.request.get("/api/video")).json();
  const obsIn = (v: any) => v.connections.find((c: any) => c.id === VIDEO.conn);
  await expect.poll(async () => obsIn(await video())?.lost_1h ?? 0, { timeout: 100_000, intervals: [2_000] }).toBeGreaterThan(0);
  // The cambox's own loss at its capture (#124): a figure of its node.
  const camNode = (v: any) => v.nodes.find((n: any) => n.name === VIDEO.cam);
  await expect.poll(async () => camNode(await video())?.capture?.lost_1h ?? 0, { timeout: 60_000, intervals: [2_000] }).toBeGreaterThan(0);
  const v = await video();
  expect(v.discovery_error).toBeNull();
  expect(v.nodes.map((n: any) => [n.name, n.kind, n.error])).toEqual([
    [VIDEO.cam, "cambox", null],
    [VIDEO.obs, "obs", null],
  ]);
  const cap = camNode(v).capture;
  // #200: the Map's windows, 5 min to 6 h; no day figure any more.
  expect(cap.lost_3h).toBeGreaterThanOrEqual(cap.lost_1h);
  expect(cap.lost_6h).toBeGreaterThanOrEqual(cap.lost_3h);
  expect(cap).not.toHaveProperty("lost_24h");
  // dcontroller#292: the lost pictures only, never the grid's repeats (the
  // stand-in's capture_lost runs 1000 a read).
  expect(cap.lost_6h).toBeLessThan(1000);
  // An OBS box counts no capture of its own.
  expect(v.nodes.find((n: any) => n.name === VIDEO.obs).capture).toBeNull();
  const capHist = await (await page.request.get(`/api/video/${encodeURIComponent(`capture:${VIDEO.cam}`)}`)).json();
  expect(capHist.points.reduce((a: number, p: any) => a + p.lost, 0)).toBeGreaterThan(0);
  const c = obsIn(v);
  // The cambox's outputs are read too (one with a null sink).
  expect(v.connections.filter((x: any) => x.node === VIDEO.cam).map((x: any) => [x.direction, x.sink])).toEqual([
    ["out", "10.199.0.9:7002"],
    ["out", ""],
  ]);
  expect(c).toMatchObject({ id: VIDEO.conn, node: VIDEO.obs, source: VIDEO.cam, sink: VIDEO.obs, kind: "jxs", direction: "in" });
  expect(c.latency_ms).toBeGreaterThanOrEqual(40);
  expect(c.spark).toHaveLength(60);
  // Each JPEG XS link's quality as its node judges it (#245, camera-box
  // issue 1589): the input warns, the program output is ok, the cambox's
  // output names its bpp alone; a link of another kind has none.
  expect(c).toMatchObject({ bpp: 4, fps: 25, quality_health: "warn", quality_detail: QUALITY.detail, quality_problems: [QUALITY.problem] });
  expect(c.resend_hold_ms).toBe(70);
  expect(c.resend[1].recovered).toBeGreaterThan(0);
  expect(c.slices[1]).toBeGreaterThan(c.lost_1h);
  const pgm = v.connections.find((x: any) => x.id === VIDEO.pgm);
  // Not published is none, never 0.
  expect(pgm).toMatchObject({ resend: null, resend_hold_ms: null });
  expect(pgm).toMatchObject({ direction: "out", sink: VIDEO.obs, source: "", sink_input: VIDEO.pgmInput, bpp: 8, fps: 30, quality_health: "ok", quality_detail: QUALITY.pgm, quality_problems: [] });
  const camJxs = v.connections.find((x: any) => x.node === VIDEO.cam && x.kind === "jxs");
  expect(camJxs).toMatchObject({ bpp: 4, fps: null, quality_health: null, quality_detail: null, quality_problems: [] });
  const camNdi = v.connections.find((x: any) => x.node === VIDEO.cam && x.kind === "ndi");
  expect(camNdi).toMatchObject({ bpp: null, quality_health: null });
  // The chart sums the same losses. The stand-in loses a frame per read and
  // the server keeps reading it, so a read can land between the two asks
  // (CI, PR 254: 168 against 167): the sum lies between the count before
  // the chart and the count after it.
  const h = await (await page.request.get(`/api/video/${encodeURIComponent(VIDEO.conn)}`)).json();
  const after = obsIn(await video()).lost_1h;
  const sum = h.points.reduce((a: number, p: any) => a + p.lost, 0);
  expect(sum).toBeGreaterThanOrEqual(c.lost_1h);
  expect(sum).toBeLessThanOrEqual(after);

  // The Map opens on the audio network: no video box, no video line.
  await allProblems(page);
  await page.goto("/#map");
  const map = page.getByTestId("map");
  await expect(page.getByTestId("map-layer-audio")).toHaveAttribute("aria-pressed", "true");
  await expect(map.locator('[data-testid="map-node"]').first()).toBeVisible({ timeout: 40_000 });
  await expect(map.locator(`[data-testid="map-node"][data-node="${VIDEO.cam}"]`)).toHaveCount(0);
  await expect(map.locator('[data-testid="map-edge"][data-edge^="#map/video/"]')).toHaveCount(0);
  // The Video button counts the video network's troubles from here (#345):
  // the camera's line that loses frames, in the worst one's colour.
  const count = page.getByTestId("map-layer-video").getByTestId("map-layer-count");
  await expect(count).toHaveText(/^[1-9]\d*$/, { timeout: 30_000 });
  await expect(count).toHaveClass(/\bbad\b/);

  // The Video switch: its two boxes and a line, red; no Dante line. A video
  // line is drawn like every line (#213): solid, its colour its state.
  await page.getByTestId("map-layer-video").click();
  await expect(page.getByTestId("map-layer-video")).toHaveAttribute("aria-pressed", "true");
  await expect(map.locator(`[data-testid="map-node"][data-node="${VIDEO.cam}"]`)).toHaveClass(/\bvideo\b/, { timeout: 30_000 });
  // The quality it sends, on its box (#381): its own report's.
  await expect(map.locator(`[data-testid="map-node"][data-node="${VIDEO.cam}"]`)).toContainText("JPEG XS 4 bpp");
  // The camera's own loss is its box's badge, coloured by its rate a
  // minute in the 5 min range (#292, owner 18.12.2026: up to 1 none, above
  // 1 amber, 3 and more red), over at most the camera's history (a shorter
  // one only raises the rate); the OBS box has none. Text and state come
  // from one drawing: read both at once.
  const camBadge = map.locator(`[data-testid="map-node"][data-node="${VIDEO.cam}"] [data-testid="map-node-capture"]`);
  await expect(camBadge).toHaveText(/^capture [1-9][\d ]* lost$/, { timeout: 20_000 });
  await expect(async () => {
    const [text, state, cls] = await camBadge.evaluate((e) => [e.textContent ?? "", e.getAttribute("data-state"), e.getAttribute("class") ?? ""]);
    const n = Number(text.replace(/[^\d]/g, ""));
    const rank = ["ok", "warn", "bad"];
    const least = n * 60 >= 900 ? "bad" : n * 60 > 300 ? "warn" : "ok";
    expect(n).toBeGreaterThan(0);
    expect(rank.indexOf(state ?? "")).toBeGreaterThanOrEqual(rank.indexOf(least));
    expect(cls.split(" ").includes("bad")).toBe(state === "bad");
    expect(cls.split(" ").includes("warn")).toBe(state === "warn");
  }).toPass({ timeout: 10_000 });
  await expect(map.locator(`[data-testid="map-node"][data-node="${VIDEO.obs}"] [data-testid="map-node-capture"]`)).toHaveCount(0);
  await expect(map.locator('[data-testid="map-edge"][data-edge^="#map/link/"]')).toHaveCount(0);
  // Every video node answers: nothing says why the view would be short.
  await expect(problem(page, "Video network")).toHaveCount(0);
  // The strip says the view's troubles: the line, by its ends, in words.
  await expect(problem(page, `${VIDEO.cam} → ${VIDEO.obs}`).locator(".tile-value")).toContainText("damaged");
  await expect(page.locator(".legend")).toContainText("frames damaged or lost in the last");
  // Video's amber is its own (#206): frames duplicated or skipped.
  await expect(page.locator(".legend i.warn")).toHaveCount(1);
  await expect(page.locator(".legend")).toContainText("duplicated or skipped");
  const line = map.locator(`[data-testid="map-edge"][data-edge="${videoEdge(VIDEO.conn)}"]`);
  await expect(line).toHaveClass(/^edge bad$/);
  await expect(line.locator("path.line")).toHaveCSS("stroke-dasharray", "none");
  await expect(line).toHaveAttribute("data-state", "bad");
  const hash = (await line.getAttribute("data-edge"))!;
  const lineLabel = map.locator(`[data-testid="map-label"][data-edge="${hash}"]`);
  await expect(lineLabel.locator("text")).toContainText(" damaged");
  await expect(lineLabel).toHaveAttribute("data-state", "bad");
  // At rest what it lost, pointed at its latency before it (#345: its bpp
  // and its resend are in its hover and its panel); red, the worse of its frames lost and its node's
  // "warn"; its hover the node's own line and problem.
  await expect(lineLabel.locator("text")).toHaveText(/^([1-9][\d ]* late · )?[1-9][\d ]* damaged$/);
  await pointAt(page, line);
  await expect(lineLabel.locator("text")).toHaveText(/^4[0-2] ms · ([1-9][\d ]* late · )?[1-9][\d ]* damaged$/);
  await expect(line.locator("title")).toContainText(` · ${QUALITY.detail} · ${QUALITY.problem}`);
  // A line is the receiver's view: the cambox's outputs draw no line and no
  // box of their own (none named after an address or after nothing).
  await expect(map.locator('[data-testid="map-edge"][data-edge^="#map/video/"]')).toHaveCount(1);
  await expect(map.locator('[data-testid="map-node"][data-node="10.199.0.9:7002"]')).toHaveCount(0);
  await expect(map.locator('[data-testid="map-node"][data-node=""]')).toHaveCount(0);
  // OBS's Dante audio is no box and no line here; its loss is on the OBS box.
  await expect(map.locator('[data-testid="map-node"][data-node="dante-input"]')).toHaveCount(0);
  await expect(map.locator(`[data-testid="map-node"][data-node="${VIDEO.obs}"]`)).toContainText(/Dante audio: [1-9][\d ]* samples lost/, { timeout: 20_000 });

  // A click: its detail and its chart.
  await lineLabel.click();
  await expect(page.getByTestId("map-title")).toHaveText(`${VIDEO.cam} → ${VIDEO.obs}`);
  // The Map opens on the last 5 minutes (#235); the stand-in loses a frame
  // on every read.
  await expect(page.getByTestId("map-state")).toHaveText("frames damaged or lost in the last 5 minutes");
  await expect(page.getByTestId("map-what")).toContainText(`video (jxs) into JXS cam-e2e src · reported by ${VIDEO.obs}`);
  await expect(page.getByTestId("map-video-lost").locator(".v")).toHaveText(/^[1-9][\d ]*$/, { timeout: 20_000 });
  await expect(page.getByTestId("map-video-latency").locator(".v")).toHaveText(/^4[0-2]\.0 ms$/);
  // Its quality now (#245): the bpp with the node's own line, its problem.
  const quality = page.getByTestId("map-video-quality");
  await expect(quality.locator(".v")).toHaveText("4 bpp");
  await expect(quality.locator(".s")).toHaveText(QUALITY.detail);
  await expect(quality).toHaveClass(/\bwarn\b/);
  await expect(page.getByTestId("map-video-problems").locator(".v")).toHaveText("1");
  await expect(page.getByTestId("map-video-problems").locator(".s")).toHaveText(QUALITY.problem);
  // What its resend did (#281): the stand-in asks 3 packets and 2 slices a
  // read, gets 2 packets in time, 1 slice too late, with 20 slices lost.
  const fig = (id: string) => page.getByTestId(`map-video-${id}`);
  await expect(fig("lost").locator(".k")).toHaveText("Damaged pictures");
  await expect(fig("lost").locator(".s")).toContainText(/[1-9][\d ]* slices lost$/);
  await expect(fig("reserve").locator(".v")).toHaveText("70 ms");
  await expect(fig("asked").locator(".v")).toHaveText(/^[1-9][\d ]* \+ [1-9][\d ]*$/);
  await expect(fig("asked").locator(".s")).toHaveText("packets + whole slices in this range");
  await expect(fig("recovered").locator(".v")).toHaveText(/^[1-9][\d ]*$/);
  await expect(fig("too-late").locator(".v")).toHaveText(/^[1-9][\d ]*$/);
  await expect(fig("too-late")).toHaveClass(/\bbad\b/);
  // 1 h: the stand-in's PC loss is as old as the run.
  await page.locator('[data-testid="map-range"][data-range="3600"]').click();
  // Where it was lost (#283): the main place, the PC's last loss with how
  // busy it was; every loss under Details, read back from the history.
  await expect(fig("why").locator(".v")).toHaveText(/^(Not received in time|Not processed in time|Lost before the PC|Not known)$/);
  await expect(fig("why").locator(".s")).toHaveText(new RegExp(`[1-9][\\d ]* pictures? while ${VIDEO.obs} dropped packets \\(network card 380\\)`));
  await expect(fig("last-loss").locator(".k")).toHaveText(`Last loss on ${VIDEO.obs}`);
  await expect(fig("last-loss").locator(".s")).toHaveText("network card 380 · another program's queue 3 892 · PC busy 85 % · python3 25, chrome 18");
  await page.getByTestId("map-details-open").click();
  const losses = page.getByTestId("map-video-loss");
  await expect(losses.filter({ hasText: "network card 380" })).toHaveCount(1);
  await expect(losses.filter({ hasText: "network card 380" })).toContainText("85 %");
  await expect(losses.filter({ hasText: "damaged pictures" }).first()).toBeVisible();
  await page.getByTestId("map-details-open").click();
  await page.locator('[data-testid="map-range"][data-range="300"]').click();
  const chart = page.getByTestId("map-chart");
  await expect(chart.locator("canvas")).toHaveCount(1, { timeout: 20_000 });
  await expect(chart).toHaveAttribute("data-resend-marks", /^[1-9]\d*$/);
  await expect(chart.locator(".u-legend")).toContainText(`${VIDEO.cam} → ${VIDEO.obs}`);
  await expect(chart).toHaveAttribute("data-late-marks", /^[1-9]\d*$/);
  // The ranges read it again.
  await page.locator('[data-testid="map-range"][data-range="3600"]').click();
  await expect(page.getByTestId("map-state")).toHaveText("frames damaged or lost in the last hour");
  await expect(chart.locator("canvas")).toBeVisible();
  // The choice survives a reload, and its link opens the video network.
  await page.reload();
  await expect(page.getByTestId("map-title")).toHaveText(`${VIDEO.cam} → ${VIDEO.obs}`, { timeout: 30_000 });
  await expect(page.getByTestId("map-layer-video")).toHaveAttribute("aria-pressed", "true");

  // The Links table (the menu's "Map as tables", #221) follows the switch:
  // the video connections only.
  await nav(page, "map-tables");
  const row = page.locator(`[data-testid="map-links"] [data-edge^="#map/video/"]`);
  await expect(row).toHaveCount(1);
  await expect(row).toContainText(`${VIDEO.cam} → ${VIDEO.obs}`);
  await expect(row).toContainText("frames damaged or lost in the last 5 minutes");
  await expect(page.locator('[data-testid="map-links"] [data-edge^="#map/link/"]')).toHaveCount(0);
  // A row chooses its connection, the table stays (#221).
  await row.click();
  await expect(page).toHaveURL(/#map\/video\//);
  await expect(page.getByTestId("map-links-panel")).toBeVisible();
  // Back to audio: the video connection shown lets go, the Dante ones are
  // back, and the table keeps its own address (#221: `#map` is the drawing).
  await page.getByTestId("map-layer-audio").click();
  await expect(page).toHaveURL(/#map\/links$/);
  await expect(page.getByTestId("map-links-panel")).toBeVisible();
  // A Dante line's amber is its late packets by the minute (#345).
  await expect(page.locator(".legend i.warn")).toHaveCount(1);
  await expect(page.locator(".legend")).toContainText("late a minute");
  await expect(row).toHaveCount(0);
  await expect(page.locator('[data-testid="map-links"] [data-edge^="#map/link/"]').first()).toBeVisible();
  expect(msgs).toEqual([]);
});

// #235 (owner 10.12.2026): opening mcontrol shows what is wrong now. The
// Map's one time choice opens on 5 min, so a line whose frames were lost
// earlier in the hour, none in the last 5 minutes, is green; 1 h picked, it
// is red. The stand-in loses frames on every read, so the server's real
// answer is passed on with that line's 5 minutes clean and its hour not.
test("the Map opens on the last 5 minutes: a line that lost frames earlier in the hour is green until 1 h is picked", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  // The stand-in's line is read and has a latency (else it is not measured).
  const video = async () => (await page.request.get("/api/video")).json();
  await expect
    .poll(async () => (await video()).connections.find((c: any) => c.id === VIDEO.conn)?.latency_ms ?? null, { timeout: 100_000, intervals: [2_000] })
    .not.toBeNull();
  // Duplicated frames, nothing lost: one a minute is no colour (#292).
  let duplicated = 5;
  await page.route((u: URL) => u.pathname === "/api/video", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    const c = json.connections.find((x: any) => x.id === VIDEO.conn);
    c.lost_5m = 0;
    // Only the 7 lost: none late, none that never came (#259).
    c.late = [0, 0, 0, 0];
    c.nothing = [0, 0, 0, 0];
    c.duplicated_5m = duplicated;
    c.skipped_5m = 0;
    c.lost_1h = 7;
    c.lost_3h = Math.max(c.lost_3h, 7);
    c.lost_6h = Math.max(c.lost_6h, 7);
    // Its frames alone make its state here: its node judges it ok (#245).
    c.quality_health = "ok";
    c.quality_problems = [];
    await route.fulfill({ response, json });
  });

  await page.goto("/#map");
  const range = (s: number) => page.locator(`[data-testid="map-range"][data-range="${s}"]`);
  await expect(range(300)).toHaveClass(/\bon\b/);
  for (const s of [3600, 10800, 21600]) await expect(range(s)).not.toHaveClass(/\bon\b/);
  await expect(page.locator(".legend")).toContainText("in the last 5 minutes");

  await page.getByTestId("map-layer-video").click();
  await expect(page.getByTestId("map-layer-video")).toHaveAttribute("aria-pressed", "true");
  const map = page.getByTestId("map");
  const hash = videoEdge(VIDEO.conn);
  const line = map.locator(`[data-testid="map-edge"][data-edge="${hash}"]`);
  const label = map.locator(`[data-testid="map-label"][data-edge="${hash}"]`);
  // Green in the 5 minutes: nothing to say, its latency when pointed at.
  await expect(line).toHaveAttribute("data-state", "ok", { timeout: 40_000 });
  await expect(label).toHaveCount(0);
  await pointAt(page, line);
  await expect(label.locator("text")).toHaveText(/^4[0-2] ms$/);

  // 1 h picked: the same line is red, its label says what it lost.
  await range(3600).click();
  await expect(range(3600)).toHaveClass(/\bon\b/);
  await expect(line).toHaveAttribute("data-state", "bad");
  await expect(label.locator("text")).toHaveText(/^7 damaged$/);
  await expect(page.locator(".legend")).toContainText("frames damaged or lost in the last hour");

  // Back to 5 min: green again.
  await range(300).click();
  await expect(line).toHaveAttribute("data-state", "ok");
  await expect(label).toHaveCount(0);

  // More than one duplicated a minute: amber, on the page's own next read.
  duplicated = 6;
  await expect(line).toHaveAttribute("data-state", "warn", { timeout: 40_000 });
  await expect(line.locator("title")).toContainText("duplicated 6");
  expect(msgs).toEqual([]);
});

// #245 (owner 11.12.2026, camera-box issue 1589): the quality each JPEG XS
// link carries, read on the Map. The stand-in's input warns (25 fps); with
// its frames clean in the window (the server's real answer passed on with
// that line's frames set to none), the node's judgement alone makes it
// amber, and its label and panel say why. Then camera-box's "no window yet"
// record for it (no latency, no bpp): red, its label says so. The OBS
// box's program output is its badge and a figure of its panel.
test("a JPEG XS line shows its bpp and is amber by its node's quality alone, its label and panel say why", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  const video = async () => (await page.request.get("/api/video")).json();
  await expect
    .poll(async () => (await video()).connections.find((c: any) => c.id === VIDEO.conn)?.quality_health ?? null, { timeout: 100_000, intervals: [2_000] })
    .toBe("warn");
  // The line's quality as served, or camera-box's record of an input
  // that has had no 5 s window yet.
  let noWindow = false;
  await page.route((u: URL) => u.pathname === "/api/video", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    const c = json.connections.find((x: any) => x.id === VIDEO.conn);
    c.late = [0, 0, 0, 0];
    c.nothing = [0, 0, 0, 0];
    for (const w of ["5m", "1h", "3h", "6h"]) {
      c[`lost_${w}`] = 0;
      c[`duplicated_${w}`] = 0;
      c[`skipped_${w}`] = 0;
    }
    if (noWindow) {
      Object.assign(c, {
        latency_ms: null,
        bpp: null,
        fps: null,
        quality_detail: "no window yet (cap 4)",
        quality_health: "bad",
        quality_problems: ["no window line yet"],
      });
    }
    await route.fulfill({ response, json });
  });

  await page.goto("/#map");
  await page.getByTestId("map-layer-video").click();
  await expect(page.getByTestId("map-layer-video")).toHaveAttribute("aria-pressed", "true");
  const map = page.getByTestId("map");
  const hash = videoEdge(VIDEO.conn);
  const line = map.locator(`[data-testid="map-edge"][data-edge="${hash}"]`);
  const label = map.locator(`[data-testid="map-label"][data-edge="${hash}"]`);
  // Amber by its quality, nothing lost; its label says why, in amber, and
  // its latency before it when pointed at.
  await expect(line).toHaveAttribute("data-state", "warn", { timeout: 40_000 });
  await expect(label).toHaveAttribute("data-state", "warn");
  await expect(label.locator("tspan.trouble.warn")).toHaveText("25 fps");
  await expect(label.locator("text")).toHaveText("25 fps");
  await pointAt(page, line);
  await expect(label.locator("text")).toHaveText(/^4[0-2] ms · 25 fps$/);
  await expect(line.locator("title")).toContainText(` · ${QUALITY.detail} · ${QUALITY.problem}`);

  // Its panel: the state's words are the node's problem, the figures its
  // quality now.
  await label.click();
  await expect(page.getByTestId("map-title")).toHaveText(`${VIDEO.cam} → ${VIDEO.obs}`);
  await expect(page.getByTestId("map-state")).toHaveText(`quality now: ${QUALITY.problem}`);
  await expect(page.getByTestId("map-state")).toHaveClass(/\bwarn\b/);
  const quality = page.getByTestId("map-video-quality");
  await expect(quality.locator(".v")).toHaveText("4 bpp");
  await expect(quality.locator(".s")).toHaveText(QUALITY.detail);
  await expect(quality).toHaveClass(/\bwarn\b/);
  const problems = page.getByTestId("map-video-problems");
  await expect(problems.locator(".v")).toHaveText("1");
  await expect(problems.locator(".s")).toHaveText(QUALITY.problem);
  await expect(problems).toHaveClass(/\bwarn\b/);

  // No window yet (camera-box's record before an input's first 5 s
  // window): red, no latency or bpp; its label says only why.
  noWindow = true;
  await expect(line).toHaveAttribute("data-state", "bad", { timeout: 30_000 });
  await expect(label.locator("text")).toHaveText("no window line yet");
  await expect(label.locator("tspan.trouble.bad")).toHaveText("no window line yet");
  await expect(page.getByTestId("map-state")).toHaveText("quality now: no window line yet");
  await expect(quality.locator(".v")).toHaveText("bad");
  await expect(quality.locator(".s")).toHaveText("no window yet (cap 4)");
  await expect(quality).toHaveClass(/\bbad\b/);

  // The OBS box: its program output's quality is a figure of its panel, no
  // word on the box while it is fine (#345).
  const obs = map.locator(`[data-testid="map-node"][data-node="${VIDEO.obs}"]`);
  await expect(obs).toBeVisible();
  await expect(obs.locator('[data-testid="map-node-out"]')).toHaveCount(0);
  await clickBox(obs);
  await expect(page.getByTestId("map-title")).toHaveText(VIDEO.obs);
  const encoder = page.getByTestId("map-fig-encoder");
  await expect(encoder.locator(".k")).toHaveText(VIDEO.pgmInput);
  await expect(encoder.locator(".v")).toHaveText("8 bpp");
  await expect(encoder.locator(".s")).toHaveText(QUALITY.pgm);
  await expect(encoder).not.toHaveClass(/\b(warn|bad)\b/);
  await expect(page.getByTestId("map-fig-encoder-problems").locator(".v")).toHaveText("0");
  await expect(page.getByTestId("map-what")).toContainText("out 8 bpp");
  expect(msgs).toEqual([]);
});

// A camera that is no part of the editing rig leaves the Map (#182, owner
// 5.12: cam2 has another role, yet stood on the Map with its errors).
test("a video node left out of the Map: its box and lines go, the Video view lists it, it comes back", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  page.on("dialog", (d) => d.accept());
  const leftOut = async () => (await (await page.request.get("/api/video")).json()).left_out;
  try {
    await page.goto("/#map");
    await page.getByTestId("map-layer-video").click();
    const map = page.getByTestId("map");
    const cam = map.locator(`[data-testid="map-node"][data-node="${VIDEO.cam}"]`);
    await expect(cam).toBeVisible({ timeout: 60_000 });
    await expect(map.locator('[data-testid="map-edge"][data-edge^="#map/video/"]')).toHaveCount(1);
    await expect(page.getByTestId("map-left-out")).toHaveCount(0);

    // Its panel (#213: the layout every box has), and the way off the Map.
    await clickBox(cam);
    await expect(page.getByTestId("map-what")).toContainText("cambox");
    await expect(page.getByTestId("map-video-node")).toBeVisible();
    await page.getByTestId("map-leave-out").click();
    await expect.poll(leftOut).toEqual([VIDEO.cam]);
    await expect(cam).toHaveCount(0, { timeout: 15_000 });
    await expect(map.locator('[data-testid="map-edge"][data-edge^="#map/video/"]')).toHaveCount(0);
    const listed = page.getByTestId("map-left-out-node");
    await expect(listed).toHaveAttribute("data-node", VIDEO.cam);
    // Logged with the changes.
    const changes = await (await page.request.get("/api/changes")).json();
    const rows = JSON.stringify(changes);
    expect(rows).toContain("leave out of the Map");

    // Back on the Map.
    await listed.getByTestId("map-put-back").click();
    await expect.poll(leftOut).toEqual([]);
    await expect(cam).toBeVisible({ timeout: 15_000 });
    await expect(page.getByTestId("map-left-out")).toHaveCount(0);
    expect(msgs).toEqual([]);
  } finally {
    // Later specs expect the camera on the Map.
    await page.request.post("/api/video/leave-out", { data: { node: VIDEO.cam, out: false } });
  }
});

// #292 (owner 18.12.2026, review 5 of PR #291): a camera's capture badge
// is coloured by its loss a minute over what each range read of it. The
// real `/api/video` passed on with the camera's capture fixed: 10 lost in
// 5 min is amber over a full 5 min read, red over one minute read.
test("a camera's capture colour is its loss a minute over what the range read", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await expect
    .poll(async () => {
      const v = await (await page.request.get("/api/video")).json();
      return v.nodes.some((n: any) => n.name === VIDEO.cam && n.capture);
    }, { timeout: 90_000, intervals: [2_000] })
    .toBe(true);
  for (const [read, want] of [
    [300, "warn"],
    [60, "bad"],
  ] as const) {
    await page.route("**/api/video", async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      for (const n of json.nodes) {
        if (n.name === VIDEO.cam) n.capture = { lost_5m: 10, lost_1h: 10, lost_3h: 10, lost_6h: 10, covered_s: [read, read, read, read] };
      }
      await route.fulfill({ response, json });
    });
    await page.goto("/#map");
    await page.getByTestId("map-layer-video").click();
    const badge = page.locator(`[data-testid="map-node"][data-node="${VIDEO.cam}"] [data-testid="map-node-capture"]`);
    // The same address twice is no new load: the page's next read of the
    // video report brings the new answer.
    await expect(badge).toHaveText("capture 10 lost", { timeout: 30_000 });
    await expect(badge).toHaveAttribute("data-state", want, { timeout: 30_000 });
    await expect(badge).toHaveClass(new RegExp(`\\b${want}\\b`));
    await page.unroute("**/api/video");
  }
  expect(msgs).toEqual([]);
});
