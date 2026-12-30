import { test, expect, type ConsoleMessage } from "@playwright/test";
import { DSYNC, FAR, NAMES, allProblems, clickBox, nav, noLosses, pointAt, problem, root, run } from "../env";
import { spawn } from "node:child_process";
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";

// The Map (#122): the schema of what is connected to what, and the chart
// of the connection the user clicks. The test device receives its own TX
// (one connection, a loop on its box); the bridge test device has its two
// delays as two connections to its ASIO side.
const DEVICE = "dc-e2e-device";
const BRIDGE = "dc-e2e-bridge";

test("the map is the start page: every device a box, every connection a line, a click shows that connection's chart or that device's detail", async ({ page }) => {
  // First on a fresh server it waits out the clock's minute (below).
  test.setTimeout(180_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  await allProblems(page);
  await page.goto("/");
  await expect(page.getByTestId("tab-map")).toHaveClass(/\bon\b/);
  await expect(page.locator(".page-head h1")).toHaveText("Map");

  // The server sums the last hour per connection and names the bridge.
  await expect
    .poll(async () => (await page.request.get("/api/links").then((r) => r.json())).links.length, { timeout: 40_000 })
    .toBeGreaterThan(0);
  await expect
    .poll(async () => (await page.request.get("/api/links").then((r) => r.json())).bridges.length, { timeout: 40_000 })
    .toBe(1);
  const links = await page.request.get("/api/links").then((r) => r.json());
  const own = links.links.find((l: any) => l.to === DEVICE);
  expect(own.from).toBe(DEVICE);
  expect(own.latency_us).toBe(10_000);
  expect(own.spark).toHaveLength(60);
  expect(links.bridges[0].device).toBe(BRIDGE);

  // Every listed device is a box; the bridge's ASIO side is one more.
  const map = page.getByTestId("map");
  const devices = await page.request.get("/api/devices").then((r) => r.json());
  for (const d of devices.devices) {
    await expect(map.locator(`[data-testid="map-node"][data-node="${d.name}"]`)).toHaveCount(1, { timeout: 30_000 });
  }
  await expect(map.locator('[data-testid="map-node"].asio')).toHaveCount(1, { timeout: 30_000 });
  await expect(map.locator('[data-testid="map-node"].asio')).toHaveAttribute("data-node", "SoundGrid");

  // The device's own connection: measured, its latency on the line.
  const line = map.locator(`[data-testid="map-edge"][data-from="${DEVICE}"][data-to="${DEVICE}"]`);
  await expect(line).toHaveCount(1);
  await expect(line).not.toHaveAttribute("data-state", "unknown", { timeout: 40_000 });
  // At rest it says nothing (#345): its latency while it is pointed at, on
  // a label of its own over every line (#206), naming the line.
  const lineLabel = map.locator(`[data-testid="map-label"][data-edge="#map/link/${DEVICE}/${DEVICE}"]`);
  if ((await line.getAttribute("data-state")) === "ok") await expect(lineLabel).toHaveCount(0);
  await pointAt(page, line);
  await expect(lineLabel.locator("text")).toContainText("10 ms");
  // #124: a dstack device's box carries its own dsync clock next to the
  // Dante PTP word, as the device says it (/api/clocks), once its trouble
  // has lasted a minute (HELD_MS, #345): alone, this test starts the server.
  await expect(map.locator(`[data-testid="map-node"][data-node="${DEVICE}"] [data-testid="map-node-dsync"]`)).toHaveText(
    /^dsync(: no PTP| locked| no time)$/,
    { timeout: 90_000 },
  );

  // #142: the colours speak of a window, 5 min by default (#235: what is
  // wrong now); the one time choice (#200) moves them to 1 h, 3 h or 6 h,
  // and the line's state follows /api/links for it.
  const range = (s: number) => page.locator(`[data-testid="map-range"][data-range="${s}"]`);
  await expect(range(300)).toHaveClass(/\bon\b/);
  await expect(page.locator(".legend")).toContainText("in the last 5 minutes");
  const sum = (await page.request.get("/api/links").then((r) => r.json())).links.find(
    (l: any) => l.from === DEVICE && l.to === DEVICE,
  );
  // Late packets only, by their rate a minute (#345): up to one none, three
  // and more red; a peak close to the latency is no colour (#206). More can
  // come between the two reads: never better than the first read says.
  const least = sum.late_6h >= 3 * 360 ? ["bad"] : sum.late_6h > 360 ? ["warn", "bad"] : ["ok", "warn", "bad"];
  await range(21600).click();
  await expect(range(21600)).toHaveClass(/\bon\b/);
  await expect(line).toHaveAttribute("data-state", new RegExp(`^(${least.join("|")})$`));
  await expect(page.locator(".legend")).toContainText("in the last 6 hours");
  // #192: the legend is the colour key only; how to click and drag is its hover.
  await expect(page.locator(".legend")).not.toContainText("click a device");
  await expect(page.locator(".legend")).toHaveAttribute("title", /Click a box/);
  // The hour picked: the figures below are the hour's.
  await range(3600).click();
  await expect(range(3600)).toHaveClass(/\bon\b/);
  await expect(page.locator(".legend")).toContainText("in the last hour");

  // What is wrong, in whole words (#345): the rig's clock (the suite's
  // second dsync node has nothing behind it), then the view's boxes and
  // lines in trouble; nothing that is fine.
  const top = page.getByTestId("map-tiles-top");
  await expect(top.getByTestId("tile-clock")).toContainText("Clock", { timeout: 30_000 });
  await expect(top.getByTestId("tile-clock")).toContainText("dsync newer than mcontrol reads: ");
  await expect(top.getByTestId("tile-clock")).toContainText(DSYNC.down);
  await expect(top.getByTestId("tile-clock")).toHaveClass(/\bbad\b/);
  // Class and testid read in one go (a tile's element is reused by
  // position when another comes before it, lean.spec.ts).
  const okTiles = await top.locator("a.tile").evaluateAll((l) => l.filter((t) => t.classList.contains("ok")).map((t) => (t as HTMLElement).dataset.testid));
  expect(okTiles).toEqual([]);
  // The test devices hear no PTP in the namespace: named, in words, each a
  // link to its box.
  await expect(problem(page, BRIDGE)).toContainText("dsync: no PTP");
  await expect(problem(page, BRIDGE)).toHaveAttribute("href", `#map/device/${BRIDGE}`);
  // The view's button counts what the view has in trouble.
  await expect(page.getByTestId("map-layer-audio").getByTestId("map-layer-count")).toHaveText(/^[1-9]\d*$/);
  // None cuts its text (#213, owner 8.12.2026: the strip wraps instead,
  // here at 1280 px).
  const cut = await top.locator(".tile").evaluateAll((l) =>
    l.flatMap((t) => [...t.querySelectorAll(".tile-title, .tile-value")].filter((e) => e.scrollWidth > e.clientWidth + 1).map((e) => (e as HTMLElement).innerText)),
  );
  expect(cut).toEqual([]);
  expect(await top.innerText()).not.toContain("…");
  // The Map's bar has no Schema / Links / Devices switch (#221): the Map
  // is the drawing, its tables are the menu's "Map as tables".
  await expect(page.getByTestId("map-view")).toHaveCount(0);
  await expect(page.getByTestId("map-view-schema")).toHaveCount(0);

  // Links: every connection in one table, the worst first; a row is a click
  // on its line.
  await nav(page, "map-tables");
  await expect(page.getByTestId("map-view-links")).toHaveClass(/\bon\b/);
  await expect(page.getByTestId("map-panel")).toBeHidden();
  const rows = page.getByTestId("map-links").getByTestId("map-dev-row");
  // The audio view's (#124): the video connection is on the Video one.
  await expect(rows).toHaveCount(3);
  await expect(page.getByTestId("map-links")).toContainText(`${DEVICE} → ${DEVICE}`);
  await expect(page.getByTestId("map-links")).toContainText("SoundGrid → Dante");
  await rows.filter({ hasText: "Dante → SoundGrid" }).click();
  await expect(page).toHaveURL(new RegExp(`#map/bridge/${BRIDGE}/to-asio$`));
  await expect(page.getByTestId("map-title")).toHaveText("Dante → SoundGrid");
  await expect(rows.filter({ hasText: "Dante → SoundGrid" })).toHaveClass(/\bsel\b/);
  // Devices: every device in one table (step 4); a row chooses the device.
  await page.getByTestId("map-view-devices").click();
  await expect(page.getByTestId("map-links-panel")).toBeHidden();
  const drows = page.getByTestId("map-devices").getByTestId("map-device-row");
  await expect(drows).toHaveCount(devices.devices.length);
  const drow = page.locator(`[data-testid="map-device-row"][data-name="${DEVICE}"]`);
  await expect(drow).toContainText("4 TX · 4 RX");
  await expect(drow).toContainText("latency 10.00 ms");
  await expect(drow).toContainText("there at start");
  await page.getByTestId("map-sort-newest").click();
  await expect(page.getByTestId("map-sort-newest")).toHaveClass(/\bon\b/);
  await expect(drows).toHaveCount(devices.devices.length);
  await page.getByTestId("map-sort-name").click();
  await drow.click();
  await expect(page).toHaveURL(new RegExp(`#map/device/${DEVICE}$`));
  await expect(page.getByTestId("map-title")).toHaveText(DEVICE);
  await expect(drow).toHaveClass(/\bsel\b/);
  await expect(page.getByTestId("map-device-body").getByTestId("rename-device")).toBeVisible();
  // The menu's Map is the way back to the drawing.
  await nav(page, "map");
  await expect(page.getByTestId("map-panel")).toBeVisible();
  await expect(page.getByTestId("map-links-panel")).toBeHidden();
  await expect(page.getByTestId("map-devices-panel")).toBeHidden();
  await page.goto("/#map");

  // Nothing chosen: the worst connection shows, and says so.
  const detail = page.getByTestId("map-detail");
  await expect(detail).toBeVisible();
  await expect(page.getByTestId("map-auto")).toBeVisible();

  // A click on the line: its chart under the schema, the choice in the URL.
  // The drawing is replaced whenever its data or what the mouse points at
  // changes (#206): `pointAt` finds the line again until it is there.
  const spot = await pointAt(page, line);
  await expect(lineLabel.locator("text")).toContainText("10 ms", { timeout: 30_000 });
  const scrolled = await page.evaluate(() => window.scrollY);
  await page.mouse.click(spot.x, spot.y);
  await expect(page).toHaveURL(new RegExp(`#map/link/${DEVICE}/${DEVICE}$`));
  await expect(line).toHaveClass(/\bsel\b/);
  await expect(page.getByTestId("map-auto")).toHaveCount(0);
  await expect(page.getByTestId("map-title")).toHaveText(`${DEVICE} → ${DEVICE}`);
  // #213 (owner 8.12.2026, replacing #142's scroll): a choice never moves
  // the page; the panel is right under the schema.
  await page.waitForTimeout(500);
  expect(await page.evaluate(() => window.scrollY)).toBe(scrolled);
  await expect(page.getByTestId("map-what")).toContainText("channel");
  await expect(page.getByTestId("map-latency").locator(".v")).toHaveText("10.00 ms", { timeout: 30_000 });
  // A count (the test device may lose a few packets as it starts).
  await expect(page.getByTestId("map-late").locator(".v")).toHaveText(/^\d[\d ]*$/);
  await expect(page.getByTestId("map-late").locator(".s")).toContainText("in the last hour");
  const chart = page.getByTestId("map-chart");
  await expect(chart.locator("canvas")).toBeVisible();
  await expect(chart.locator(".u-legend")).toContainText("latency 10.00 ms: a later packet is not played");
  expect(await chart.evaluate((el) => (el as any)._dcData.sources.length)).toBe(1);
  await expect(page.getByTestId("map-flows").getByTestId("lat-source")).toHaveCount(1);
  // The ranges read the same connection again.
  await page.locator('[data-testid="map-range"][data-range="300"]').click();
  await expect(page.locator('[data-testid="map-range"][data-range="300"]')).toHaveClass(/\bon\b/);
  await expect(chart.locator("canvas")).toBeVisible();

  // #142, as mockup v2: "Do something" under the chart, and the receiver's
  // other connections (never the one shown), each a row with its hour.
  const acts = page.getByTestId("map-actions");
  await expect(acts.getByRole("link", { name: `Change the latency of ${DEVICE}` })).toHaveAttribute(
    "href",
    `#map/device/${DEVICE}`,
  );
  await expect(acts.getByRole("link", { name: "Open in Routing" })).toHaveAttribute("href", "#routing");
  await expect(page.getByTestId("map-changes")).toHaveAttribute("href", `#changes/${DEVICE}`);
  const others = page.getByTestId("map-others");
  if ((await others.count()) > 0) {
    await expect(others.locator(`[data-edge="#map/link/${DEVICE}/${DEVICE}"]`)).toHaveCount(0);
  }

  // The bridge's way to Dante is a connection too: its hold time, its chart.
  const up = map.locator('[data-testid="map-edge"][data-from="SoundGrid"]');
  const upLabel = map.locator(`[data-testid="map-label"][data-edge="#map/bridge/${BRIDGE}/to-dante"]`);
  await expect(up).toHaveAttribute("data-edge", `#map/bridge/${BRIDGE}/to-dante`);
  const mid = await pointAt(page, up);
  await expect(upLabel.locator("text")).toContainText("7.3 ms");
  await page.mouse.click(mid.x, mid.y);
  await expect(page).toHaveURL(new RegExp(`#map/bridge/${BRIDGE}/to-dante$`));
  await expect(page.getByTestId("map-title")).toHaveText("SoundGrid → Dante");
  await expect(page.getByTestId("map-held").locator(".v")).toHaveText("7.30 ms", { timeout: 30_000 });
  await expect(page.getByTestId("map-underruns").locator(".v")).toHaveText("0");
  await expect(chart.locator(".u-legend")).toContainText("SoundGrid → Dante");
  expect(await chart.evaluate((el) => (el as any)._dcData.sources.length)).toBe(1);
  const down = map.locator('[data-testid="map-edge"][data-to="SoundGrid"]');
  await expect(down).toHaveAttribute("data-edge", `#map/bridge/${BRIDGE}/to-asio`);
  await pointAt(page, down);
  await expect(map.locator(`[data-testid="map-label"][data-edge="#map/bridge/${BRIDGE}/to-asio"] text`)).toContainText("7.5 ms");
  await page.screenshot({ path: "test-results/map.png", fullPage: true });

  // The choice survives a reload.
  await page.reload();
  await expect(page.getByTestId("map-title")).toHaveText("SoundGrid → Dante", { timeout: 30_000 });
  await expect(page.getByTestId("map-held").locator(".v")).toHaveText("7.30 ms", { timeout: 30_000 });

  // A click on a device's box: its detail under the schema (step 2), its
  // box and its connections standing out.
  await map.locator(`[data-testid="map-node"][data-node="${DEVICE}"]`).click();
  await expect(page).toHaveURL(new RegExp(`#map/device/${DEVICE}$`));
  await expect(page.getByTestId("tab-map")).toHaveClass(/\bon\b/);
  await expect(page.getByTestId("map-title")).toHaveText(DEVICE);
  await expect(map.locator(`[data-testid="map-node"][data-node="${DEVICE}"]`)).toHaveClass(/\bsel\b/);
  await expect(line).toHaveClass(/\bof\b/);
  await expect(page.getByTestId("map-what")).toContainText("4 TX · 4 RX");
  // Its own chart (#130): everything it receives, as the Devices page had it.
  await expect(page.getByTestId("map-chart").locator("canvas")).toBeVisible({ timeout: 30_000 });
  await expect(page.locator('[data-testid="map-range"]').first()).toBeVisible();
  // Its connections, each with the last hour's figures.
  const incoming = page.getByTestId("map-dev-in").getByTestId("map-dev-row");
  await expect(incoming).toHaveCount(1);
  await expect(incoming).toContainText(`from ${DEVICE}`);
  await expect(incoming).toContainText("10 ms");
  await expect(incoming.locator("svg.spark path.line")).toHaveAttribute("d", /^M/);
  await expect(page.getByTestId("map-dev-out").getByTestId("map-dev-row")).toHaveCount(1);
  // Everything today's device card holds, by the same code.
  const body = page.getByTestId("map-device-body");
  await expect(body.getByTestId("settings-table")).toContainText("Sample rate");
  await expect(body.getByTestId("rename-device")).toBeVisible();
  await expect(body.getByTestId("change-latency")).toBeVisible();
  await expect(body.getByTestId("rx-table").getByTestId("rx-channel")).toHaveCount(4);
  await expect(body.getByTestId("tx-list").getByTestId("tx-channel")).toHaveCount(4);
  // A change asked from here opens the same confirm dialog as on the card.
  await body.getByTestId("change-latency").click();
  await expect(page.getByTestId("setting-dialog")).toBeVisible();
  await page.getByTestId("setting-cancel").click();
  await expect(page.getByTestId("setting-dialog")).toBeHidden();
  await page.screenshot({ path: "test-results/map-device.png", fullPage: true });
  // A row leads to that connection's chart (the tables under "Details",
  // opened as a user would, #221; it stays open across the choices).
  await page.getByTestId("map-details-open").click();
  await incoming.click();
  await expect(page).toHaveURL(new RegExp(`#map/link/${DEVICE}/${DEVICE}$`));
  await expect(page.getByTestId("map-chart").locator("canvas")).toBeVisible();
  // The bridge: its two ways inside it.
  await map.locator(`[data-testid="map-node"][data-node="${BRIDGE}"]`).click();
  await expect(page.getByTestId("map-title")).toHaveText(BRIDGE);
  const inside = page.getByTestId("map-dev-bridge").getByTestId("map-dev-row");
  await expect(inside).toHaveCount(2);
  await expect(inside.first()).toContainText("SoundGrid → Dante");
  await expect(inside.first()).toContainText("7.3 ms");
  // The device's link from a connection's panel leads here too.
  await inside.first().click();
  await expect(page.getByTestId("map-title")).toHaveText("SoundGrid → Dante");
  await page.getByTestId("map-actions").getByRole("link", { name: `Device ${BRIDGE}` }).click();
  await expect(page).toHaveURL(new RegExp(`#map/device/${BRIDGE}$`));
  expect(msgs).toEqual([]);
});

// #122, the Map at scale: the page has the whole screen (the menu behind a
// burger, the tiles one thin strip), and the schema answers a click on a
// device, "Problems only" and a name looked for.
test("the map has the screen: a burger menu, a status strip, a device's click dims the rest, problems only, find a device", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/");
  const map = page.getByTestId("map");
  const node = (name: string) => map.locator(`[data-testid="map-node"][data-node="${name}"]`);
  await expect(node(DEVICE)).toBeVisible({ timeout: 40_000 });
  await expect(node(BRIDGE)).toBeVisible({ timeout: 40_000 });

  // The menu is closed and the page starts at the screen's edge.
  const menu = page.getByTestId("menu");
  await expect(menu).toBeHidden();
  expect(await page.locator(".main").evaluate((e) => e.getBoundingClientRect().left)).toBe(0);
  await expect(page.getByTestId("version")).toBeVisible();
  await page.getByTestId("menu-button").click();
  await expect(menu).toBeVisible();
  await expect(page.getByTestId("iface")).toBeVisible();
  // Clock is in the "Advanced" group (#221), behind its head.
  await page.getByTestId("menu-advanced-open").click();
  await page.getByTestId("tab-clock").click();
  await expect(page.locator(".page-head h1")).toHaveText("Clock");
  await expect(menu).toBeHidden();
  // A click beside the open menu closes it.
  await page.getByTestId("menu-button").click();
  await expect(menu).toBeVisible();
  await page.getByTestId("menu-scrim").click({ position: { x: 900, y: 400 } });
  await expect(menu).toBeHidden();
  await nav(page, "map");
  await expect(node(DEVICE)).toBeVisible();

  // The status strip: its first row level with the title, its words whole
  // on as many rows as they take (#345), here at most three.
  const strip = (await page.getByTestId("map-tiles-top").boundingBox())!;
  const first = (await page.getByTestId("map-tiles-top").locator(".tile").first().boundingBox())!;
  const title = (await page.locator(".page-head h1").boundingBox())!;
  expect(strip.height).toBeLessThanOrEqual(120);
  expect(Math.abs(first.y + first.height / 2 - (title.y + title.height / 2))).toBeLessThan(6);
  // The schema starts right under it and the buttons, and ends on the screen.
  const drawn = (await map.locator("svg.map").boundingBox())!;
  expect(drawn.y).toBeLessThan(strip.y + strip.height + 100);
  expect(drawn.y + drawn.height).toBeLessThanOrEqual(900);

  // A click on a device: the others step back, the page stays where it is.
  await node(DEVICE).click();
  await expect(page).toHaveURL(new RegExp(`#map/device/${DEVICE}$`));
  await expect(map.locator("svg.map")).toHaveClass(/\bhas-device\b/);
  await expect(node(BRIDGE)).toHaveCSS("opacity", "0.3");
  await expect(node(DEVICE)).toHaveCSS("opacity", "1");
  await expect(page.getByTestId("map-title")).toHaveText(DEVICE);
  await page.waitForTimeout(300);
  expect(await page.evaluate(() => window.scrollY)).toBe(0);
  // A second click lets the whole map back.
  await node(DEVICE).click();
  await expect(page).toHaveURL(/#map$/);
  await expect(node(BRIDGE)).toHaveCSS("opacity", "1");

  // Problems only: every good or unmeasured line steps back, the others stay.
  const edges = map.locator('[data-testid="map-edge"]');
  const states = await edges.evaluateAll((es) => es.map((e) => e.getAttribute("data-state")));
  expect(states.length).toBeGreaterThanOrEqual(3);
  await expect(map.locator(".quiet")).toHaveCount(0);
  await page.getByTestId("map-problems").click();
  await expect(page.getByTestId("map-problems")).toHaveAttribute("aria-pressed", "true");
  await expect(map.locator("svg.map")).toHaveClass(/\bproblems\b/);
  const good = states.filter((s) => s === "ok" || s === "unknown").length;
  expect(good).toBeGreaterThan(0);
  await expect(map.locator('[data-testid="map-edge"].quiet')).toHaveCount(good);
  await expect(map.locator('[data-testid="map-edge"].quiet').first()).toHaveCSS("opacity", "0.1");
  // Pointing at a quiet line lights it and its label together, though the
  // label lies in its own layer (#206); let go, it says nothing (#345).
  {
    const hash = `#map/bridge/${BRIDGE}/to-dante`;
    await expect(map.locator('[data-testid="map-label"].quiet')).toHaveCount(0);
    await pointAt(page, map.locator(`[data-testid="map-edge"][data-edge="${hash}"]`));
    const lit = map.locator(`[data-testid="map-label"][data-edge="${hash}"]`);
    await expect(lit).toHaveClass(/\bhov\b/);
    await expect(lit).toHaveCSS("opacity", "1");
    await expect(map.locator(`[data-testid="map-edge"][data-edge="${hash}"]`)).toHaveCSS("opacity", "1");
    await page.mouse.move(0, 0);
    await expect(lit).toHaveCount(0);
  }
  // A device chosen while showing problems: its good lines stay back too
  // (owner 5.12: "problems only" showed a green line without errors).
  await node(DEVICE).click();
  await expect(page).toHaveURL(new RegExp(`#map/device/${DEVICE}$`));
  // The pointer's lines are marked on hover (#206: the pointed box is the
  // page's own state, drawn into the SVG); point again until the drawing
  // with the device's lines is there. Each of the device's lines is quiet
  // exactly when it is good.
  await expect
    .poll(
      async () => {
        await page.mouse.move(0, 0);
        await node(DEVICE).hover();
        return map
          .locator('[data-testid="map-edge"].focus')
          .evaluateAll((es) =>
            es.length > 0 &&
            es.every((e) => e.classList.contains("quiet") === ["ok", "unknown"].includes(e.getAttribute("data-state") ?? "")),
          );
      },
      { timeout: 15_000 },
    )
    .toBe(true);
  await page.mouse.move(0, 0);
  const lit = await map
    .locator('[data-testid="map-edge"].quiet')
    .evaluateAll((es) => es.filter((e) => getComputedStyle(e).opacity !== "0.1").map((e) => e.getAttribute("data-edge")));
  expect(lit).toEqual([]);
  await node(DEVICE).click();
  await expect(page).toHaveURL(/#map$/);
  await page.getByTestId("map-problems").click();
  await expect(map.locator(".quiet")).toHaveCount(0);

  // The 5 min window (#122): what is wrong now. The server gives each
  // connection's last 5 minutes, and the map can be coloured by them.
  const five = await page.request.get("/api/links").then((r) => r.json());
  for (const l of five.links) {
    expect(typeof l.late_5m).toBe("number");
    expect(l.late_5m).toBeLessThanOrEqual(l.late_1h);
  }
  expect(typeof five.bridges[0].to_asio_underruns_5m).toBe("number");
  expect(five.bridges[0].to_asio_underruns_5m).toBeLessThanOrEqual(five.bridges[0].to_asio_underruns_1h);
  // #200: one time choice, four ranges, up to 6 hours.
  await expect(page.getByTestId("map-span").locator("button")).toHaveText(["5 min", "1 h", "3 h", "6 h"]);
  const span = (s: number) => page.locator(`[data-testid="map-range"][data-range="${s}"]`);
  // The Map opens on the last 5 minutes (#235).
  await expect(span(300)).toHaveClass(/\bon\b/);
  await expect(page.locator(".legend")).toContainText("in the last 5 minutes");
  await expect(node(DEVICE)).toBeVisible();
  // The bridge's way to ASIO is red in 5 min only for underruns of those
  // 5 minutes, not for the hour's.
  const toAsio = map.locator(`[data-testid="map-edge"][data-edge="#map/bridge/${BRIDGE}/to-asio"]`);
  const b5 = (await page.request.get("/api/links").then((r) => r.json())).bridges[0];
  if (b5.to_asio_underruns_1h > 0 && b5.to_asio_underruns_5m === 0) {
    await expect(toAsio).toHaveAttribute("data-state", "ok");
  } else if (b5.to_asio_underruns_5m > 0) {
    await expect(toAsio).toHaveAttribute("data-state", "bad");
  }
  await span(3600).click();
  await expect(page.locator(".legend")).toContainText("in the last hour");

  // A name looked for marks its device and no other.
  await page.getByTestId("map-find").fill("E2E-BRIDGE");
  await expect(node(BRIDGE)).toHaveClass(/\bhit\b/);
  await expect(node(DEVICE)).not.toHaveClass(/\bhit\b/);
  await page.getByTestId("map-find").fill("");
  await expect(map.locator(".node.hit")).toHaveCount(0);
  await page.screenshot({ path: "test-results/map-scale.png", fullPage: true });
  expect(msgs).toEqual([]);
});

// #122, places: the owner names where a device stands; the devices of one
// place stand in one area, and a site with no place set keeps its columns.
test("a device gets a place: the map draws the places as areas, the change is logged, and without places the columns are back", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const clear = async () => {
    for (const device of [DEVICE, BRIDGE, "cam-e2e"]) {
      expect((await page.request.post("/api/place", { data: { device, place: "" } })).status()).toBe(200);
    }
  };
  // A source that is not on the network, a box of the audio view (the Map's
  // default, #124): with places set it has none and is only counted as
  // offline (#345).
  const LOOSE = "dc-e2e-loose";
  const loose = (source: { channel: string; device: string } | null) =>
    page.request.post("/api/subscription", { data: { rx_device: DEVICE, rx_channel: 3, source } });
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto(`/#map/device/${DEVICE}`);
  const map = page.getByTestId("map");
  const node = (name: string) => map.locator(`[data-testid="map-node"][data-node="${name}"]`);
  await expect(node(DEVICE)).toBeVisible({ timeout: 40_000 });
  // The video nodes come with the server's first good read of their list
  // (they stand on the Video view, #124).
  await expect
    .poll(async () => (await page.request.get("/api/video").then((r) => r.json())).nodes.some((n: any) => n.name === "cam-e2e" && !n.error), { timeout: 90_000 })
    .toBe(true);
  try {
    expect((await loose({ channel: "Mic", device: LOOSE })).status()).toBe(200);
    await expect(node(LOOSE)).toHaveClass(/\bmissing\b/, { timeout: 40_000 });
    // No place yet: the columns, no area.
    await expect(map.locator('[data-testid="map-area"]')).toHaveCount(0);
    await expect(map.locator(".col-title").first()).toContainText(/sends|receives/);
    await expect(page.getByTestId("place-input")).toHaveValue("");

    // The server refuses what is not a place's name.
    const long = await page.request.post("/api/place", { data: { device: DEVICE, place: "x".repeat(41) } });
    expect(long.status()).toBe(400);
    expect(await long.text()).toContain("at most 40 characters");

    await page.getByTestId("place-input").fill("Stage");
    await page.getByTestId("place-save").click();
    await expect(page.getByTestId("place-note")).toHaveText(`${DEVICE}: in Stage`);
    const places = await page.request.get("/api/places").then((r) => r.json());
    expect(places.places).toEqual([{ device: DEVICE, place: "Stage" }]);
    expect(places.names).toContain("Stage");
    // The areas: Stage, and one for what has no place.
    await expect(map.locator('[data-testid="map-area"]')).toHaveCount(2);
    await expect(map.locator(".col-title")).toHaveText(["Stage", "no place set"]);
    // The device stands inside its area, the bridge in the other.
    const inside = async (name: string, area: number) => {
      const n = (await node(name).locator("rect").boundingBox())!;
      const a = (await map.locator('[data-testid="map-area"]').nth(area).boundingBox())!;
      return n.x >= a.x && n.x + n.width <= a.x + a.width && n.y >= a.y && n.y + n.height <= a.y + a.height;
    };
    expect(await inside(DEVICE, 0)).toBe(true);
    expect(await inside(BRIDGE, 1)).toBe(true);
    expect(await inside(BRIDGE, 0)).toBe(false);

    // A second place, offered from the ones known; the bridge's ASIO side follows it.
    await page.goto(`/#map/device/${BRIDGE}`);
    await expect(page.getByTestId("map-title")).toHaveText(BRIDGE);
    await expect(page.locator('[data-testid="place-names"] option')).toHaveCount(places.names.length);
    await page.getByTestId("place-input").fill("FOH");
    await page.getByTestId("place-save").click();
    await expect(page.getByTestId("place-note")).toHaveText(`${BRIDGE}: in FOH`);
    await expect(map.locator(".col-title")).toHaveText(["Stage", "FOH"]);
    await expect(node(LOOSE)).toHaveCount(0);
    expect(await inside(BRIDGE, 1)).toBe(true);
    expect(await inside("SoundGrid", 1)).toBe(true);
    await page.screenshot({ path: "test-results/map-places.png", fullPage: true });

    // It stays after a reload, and the change is in the log.
    await page.reload();
    await expect(map.locator('[data-testid="map-area"]')).toHaveCount(2, { timeout: 40_000 });
    await expect(page.getByTestId("place-input")).toHaveValue("FOH");
    const log = await page.request.get("/api/changes").then((r) => r.json());
    const made = log.find((e: any) => e.kind === "place" && e.rx_device === BRIDGE);
    expect(made).toMatchObject({ ok: true, name_before: null, name_asked: "FOH", name_after: "FOH" });
    await nav(page, "changes");
    await expect(page.getByText(`place on the Map @ ${BRIDGE}`).first()).toBeVisible();

    // A video node's panel holds its place field like every box's (#213).
    await page.goto(`/#map/device/cam-e2e`);
    const cam = page.locator('[data-testid="place-edit"][data-device="cam-e2e"]');
    await expect(cam).toContainText("Place on the Map", { timeout: 40_000 });
    await cam.getByTestId("place-input").fill("Stage");
    await cam.getByTestId("place-save").click();
    await expect(cam.getByTestId("place-note")).toHaveText("cam-e2e: in Stage");
    // The link to a video node opened the Video view: the camera stands in
    // Stage there.
    await expect(page.getByTestId("map-layer-video")).toHaveAttribute("aria-pressed", "true");
    await expect.poll(() => inside("cam-e2e", 0)).toBe(true);
    expect((await page.request.post("/api/place", { data: { device: "cam-e2e", place: "" } })).status()).toBe(200);
    // A place no device stands in is no longer offered.
    await page.request.post("/api/place", { data: { device: "cam-e2e", place: "Typo" } });
    expect((await page.request.get("/api/places").then((r) => r.json())).names).toContain("Typo");
    await page.request.post("/api/place", { data: { device: "cam-e2e", place: "" } });
    expect((await page.request.get("/api/places").then((r) => r.json())).names).toEqual(["Stage", "FOH"]);

    // Emptied: no place, and with none left the columns are back. The
    // link to a Dante device takes the Map back to the audio view.
    await page.goto(`/#map/device/${BRIDGE}`);
    await expect(page.getByTestId("place-input")).toHaveValue("FOH", { timeout: 40_000 });
    await expect(page.getByTestId("map-layer-audio")).toHaveAttribute("aria-pressed", "true");
    await page.getByTestId("place-input").fill("");
    await page.getByTestId("place-save").click();
    await expect(page.getByTestId("place-note")).toHaveText(`${BRIDGE}: no place`);
    await expect(map.locator('[data-testid="map-area"]')).toHaveCount(2);
    await clear();
    await page.reload();
    await expect(node(DEVICE)).toBeVisible({ timeout: 40_000 });
    await expect(map.locator('[data-testid="map-area"]')).toHaveCount(0);
    await expect(map.locator(".col-title").first()).toContainText(/sends|receives/);
  } finally {
    await clear();
    await loose(null);
  }
  expect(msgs).toEqual([]);
});

// #122, dragging: the owner moves a box with the mouse instead of typing a
// place for each device, and orders the boxes of a place himself.
test("a device is dragged on the map: to a new place, into another place, up and down in it, and out of every place", async ({ page }) => {
  // 26 s on a free CI runner: it waits out the page's 10 s poll of the
  // places twice. Cut off at 30 s it leaves its places to the next test.
  test.setTimeout(90_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const clear = async () => {
    for (const device of [DEVICE, BRIDGE, "cam-e2e"]) {
      expect((await page.request.post("/api/place", { data: { device, place: "" } })).status()).toBe(200);
    }
  };
  const stored = async () =>
    (await page.request.get("/api/places").then((r) => r.json())).places.map((p: any) => `${p.device}@${p.place}`);
  await page.setViewportSize({ width: 1600, height: 900 });
  await clear();
  await page.goto("/#map");
  const map = page.getByTestId("map");
  const node = (name: string) => map.locator(`[data-testid="map-node"][data-node="${name}"]`);
  const area = (place: string) => map.locator(`[data-testid="map-area"][data-place="${place}"]`);
  // Where something of the map is on the screen; the schema is drawn again on
  // a change, so it may be gone for a moment: a box, an area, a title.
  const drawn = async (l: ReturnType<typeof node>) => {
    for (let i = 0; i < 50; i++) {
      const b = await l.boundingBox().catch(() => null);
      if (b) return b;
      await page.waitForTimeout(100);
    }
    throw new Error("it is not on the map");
  };
  const box = (l: ReturnType<typeof node>) => drawn(l.locator("rect").first());
  await expect(node(DEVICE)).toBeVisible({ timeout: 40_000 });
  await expect(node(BRIDGE)).toBeVisible({ timeout: 40_000 });
  // Two sources that are not on the network: boxes of the audio view (the
  // Map's default, #124) for a second place and for "no place set".
  const ELSE = "dc-e2e-elsewhere";
  const LOOSE = "dc-e2e-loose";
  const subscribe = (rx_channel: number, source: { channel: string; device: string } | null) =>
    page.request.post("/api/subscription", { data: { rx_device: DEVICE, rx_channel, source } });
  // Takes the box of `name` and lets it go at the point `to` gives once the
  // drag has begun (the "new place" target is there only while dragging).
  const drag = async (name: string, to: () => Promise<{ x: number; y: number }>) => {
    const b = await box(node(name));
    await page.mouse.move(b.x + b.width / 2, b.y + b.height / 2);
    await page.mouse.down();
    await page.mouse.move(b.x + b.width / 2 + 30, b.y + b.height / 2 + 10, { steps: 4 });
    await expect(page.getByTestId("map-new-place")).toBeVisible();
    await expect(page.locator(".map-drag-ghost")).toHaveText(name);
    const p = await to();
    await page.mouse.move(p.x, p.y, { steps: 8 });
    await page.mouse.up();
    await expect(page.getByTestId("map-new-place")).toHaveCount(0);
  };
  const middle = (r: { x: number; y: number; width: number; height: number }) => ({ x: r.x + r.width / 2, y: r.y + r.height / 2 });
  try {
    expect((await subscribe(2, { channel: "Mic", device: ELSE })).status()).toBe(200);
    expect((await subscribe(3, { channel: "Mic", device: LOOSE })).status()).toBe(200);
    await expect(node(ELSE)).toHaveClass(/\bmissing\b/, { timeout: 40_000 });
    await expect(node(LOOSE)).toHaveClass(/\bmissing\b/, { timeout: 40_000 });
    // No place yet: the box goes to "new place", which asks its name once.
    page.once("dialog", (d) => d.accept("  Stage "));
    await drag(DEVICE, async () => middle((await page.getByTestId("map-new-place").boundingBox())!));
    await expect.poll(stored).toEqual([`${DEVICE}@Stage`]);
    await expect(map.locator(".col-title")).toHaveText(["Stage", "no place set"]);
    // On a rig with places, a device that is off and that nobody placed is
    // left out (#345); the button counts the two and draws them too.
    const hidden = page.getByTestId("map-hidden");
    await expect(hidden).toHaveText("2 hidden");
    await expect(node(LOOSE)).toHaveCount(0);
    await hidden.click();
    await expect(node(LOOSE)).toHaveClass(/\bmissing\b/);
    await expect(node(ELSE)).toHaveClass(/\bmissing\b/);
    // A drag is not a click: no device was chosen.
    await expect(page).toHaveURL(/#map$/);

    // Into that place, under the device there.
    await drag(BRIDGE, async () => {
      const a = await drawn(area("Stage"));
      const d = await box(node(DEVICE));
      return { x: a.x + a.width / 2, y: d.y + d.height + 30 };
    });
    await expect.poll(stored).toEqual([`${DEVICE}@Stage`, `${BRIDGE}@Stage`]);
    await expect(map.locator('[data-testid="map-area"]')).toHaveCount(2);
    await expect.poll(async () => (await box(node(DEVICE))).y < (await box(node(BRIDGE))).y).toBe(true);
    // Its ASIO side came along, under it.
    expect((await box(node("SoundGrid"))).y).toBeGreaterThan((await box(node(BRIDGE))).y);

    // Up: above the first one, and the map stands so.
    await drag(BRIDGE, async () => {
      const a = await drawn(area("Stage"));
      const d = await box(node(DEVICE));
      return { x: a.x + a.width / 2, y: d.y + 6 };
    });
    await expect.poll(stored).toEqual([`${BRIDGE}@Stage`, `${DEVICE}@Stage`]);
    await expect.poll(async () => (await box(node(BRIDGE))).y < (await box(node(DEVICE))).y).toBe(true);
    await page.screenshot({ path: "test-results/map-drag.png" });
    // It holds after a reload.
    await page.reload();
    await expect(node(DEVICE)).toBeVisible({ timeout: 40_000 });
    await expect.poll(async () => (await box(node(BRIDGE))).y < (await box(node(DEVICE))).y).toBe(true);
    await hidden.click();

    // The places themselves: a place is taken by its name and put before
    // another. A second place first, by the field's route.
    expect((await page.request.post("/api/place", { data: { device: ELSE, place: "FOH" } })).status()).toBe(200);
    const titles = map.locator(".col-title");
    // Set past the page: it reads the places on its 10 s poll.
    await expect(titles).toHaveText(["Stage", "FOH", "no place set"], { timeout: 30_000 });
    const dragPlace = async (name: string, x: () => Promise<number>) => {
      const h = await drawn(map.locator(`.col-title[data-place="${name}"]`));
      await page.mouse.move(h.x + h.width / 2, h.y + h.height / 2);
      await page.mouse.down();
      await page.mouse.move(h.x + h.width / 2 + 30, h.y + h.height / 2 + 12, { steps: 4 });
      await expect(page.locator(".map-drag-ghost")).toHaveText(name);
      // No device is being placed: no "new place" target.
      await expect(page.getByTestId("map-new-place")).toHaveCount(0);
      await page.mouse.move(await x(), h.y + 60, { steps: 8 });
      await page.mouse.up();
    };
    await dragPlace("FOH", async () => (await drawn(area("Stage"))).x + 10);
    await expect(titles).toHaveText(["FOH", "Stage", "no place set"]);
    expect((await page.request.get("/api/places").then((r) => r.json())).names).toEqual(["FOH", "Stage"]);
    // "no place set" has no handle and stays last: FOH dropped at the far
    // right stands before it.
    await expect(map.locator(".col-title:not([data-place])")).toHaveText(["no place set"]);
    await dragPlace("FOH", async () => (await drawn(area(""))).x + 100);
    await expect(titles).toHaveText(["Stage", "FOH", "no place set"]);
    const order = (await page.request.get("/api/changes").then((r) => r.json())).find((e: any) => e.kind === "place" && e.what === "order");
    expect(order).toMatchObject({ ok: true, rx_label: "FOH", name_asked: "FOH last", name_after: "Stage · FOH" });
    expect((await page.request.post("/api/place-order", { data: { place: "Attic", before: "" } })).status()).toBe(400);
    expect((await page.request.post("/api/place", { data: { device: ELSE, place: "" } })).status()).toBe(200);
    await expect(titles).toHaveText(["Stage", "no place set"], { timeout: 30_000 });

    // Let go beside every area: nothing changes.
    await drag(DEVICE, async () => ({ x: 20, y: 880 }));
    await page.waitForTimeout(500);
    expect(await stored()).toEqual([`${BRIDGE}@Stage`, `${DEVICE}@Stage`]);

    // Out: onto "no place set".
    await drag(DEVICE, async () => middle(await drawn(area(""))));
    await expect.poll(stored).toEqual([`${BRIDGE}@Stage`]);
    // Each drop is in the changes log.
    const log = await page.request.get("/api/changes").then((r) => r.json());
    expect(log.filter((e: any) => e.kind === "place" && e.rx_device === DEVICE && e.ok).length).toBeGreaterThanOrEqual(2);
  } finally {
    await clear();
    await page.request.post("/api/place", { data: { device: ELSE, place: "" } });
    await subscribe(2, null);
    await subscribe(3, null);
  }
  expect(msgs).toEqual([]);
});

// #122: a device that is switched off has a box too ("not on the network"),
// and the owner must be able to put it in its place. Its box is drawn with
// no fill, and the mouse fell through it onto the area behind.
test("the box of a device that is not on the network is dragged to a place like any other", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const OFF = "dc-e2e-switched-off";
  const place = (device: string, name: string) => page.request.post("/api/place", { data: { device, place: name } });
  const subscribe = (source: { channel: string; device: string } | null) =>
    page.request.post("/api/subscription", { data: { rx_device: DEVICE, rx_channel: 2, source } });
  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/#map");
  const map = page.getByTestId("map");
  const node = (name: string) => map.locator(`[data-testid="map-node"][data-node="${name}"]`);
  await expect(node(DEVICE)).toBeVisible({ timeout: 40_000 });
  try {
    expect((await subscribe({ channel: "Mic", device: OFF })).status()).toBe(200);
    expect((await place(DEVICE, "Stage")).status()).toBe(200);
    // Off and with no place on a rig that has them: drawn by the button (#345).
    const hidden = page.getByTestId("map-hidden");
    await expect(hidden).toHaveText("1 hidden", { timeout: 40_000 });
    await hidden.click();
    await expect(node(OFF)).toHaveClass(/\bmissing\b/, { timeout: 40_000 });
    await expect(map.locator('[data-testid="map-area"][data-place="Stage"]')).toHaveCount(1, { timeout: 30_000 });
    // The pointer over the middle of its box is over the box.
    const b = (await node(OFF).locator("rect").first().boundingBox())!;
    const [x, y] = [b.x + b.width / 2, b.y + b.height / 2];
    expect(await page.evaluate(([px, py]) => document.elementFromPoint(px, py)?.closest("g.node")?.getAttribute("data-node") ?? null, [x, y])).toBe(OFF);
    await page.mouse.move(x, y);
    await page.mouse.down();
    await page.mouse.move(x + 30, y + 10, { steps: 4 });
    await expect(page.locator(".map-drag-ghost")).toHaveText(OFF);
    const a = (await map.locator('[data-testid="map-area"][data-place="Stage"]').boundingBox())!;
    await page.mouse.move(a.x + a.width / 2, a.y + a.height - 30, { steps: 8 });
    await page.mouse.up();
    await expect
      .poll(async () => (await page.request.get("/api/places").then((r) => r.json())).places.map((p: any) => `${p.device}@${p.place}`))
      .toEqual([`${DEVICE}@Stage`, `${OFF}@Stage`]);
    await expect(node(OFF)).toHaveAttribute("data-place", "Stage");
  } finally {
    await page.mouse.up();
    await subscribe(null);
    await place(OFF, "");
    await place(DEVICE, "");
  }
  expect(msgs).toEqual([]);
});

// #122: the smaller site's PCs were switched off and their boxes went from
// the Map. A device that leaves the network keeps its box, "not on the
// network" with when it was last seen, its place and its last lines; the
// owner forgets one that is gone for good.
test("a device switched off keeps its box on the map until it is forgotten", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const OFF = "dc-e2e-switched";
  const config = resolve(run, "off-device.toml");
  const state = resolve(run, "off-state.toml");
  rmSync(state, { force: true });
  writeFileSync(config, readFileSync(resolve(root, "e2e/fixtures/off-device.toml"), "utf8") + `state_file = "${state}"\n`);
  const child = spawn(
    resolve(root, "target/debug/dstack-dev"),
    ["--config", config, "--ip", "10.199.0.3", "--clock", "system", "--control", resolve(run, "off-control.sock")],
    { stdio: "ignore" },
  );
  const listed = async () =>
    (await page.request.get("/api/devices").then((r) => r.json())).devices.some((d: any) => d.name === OFF);
  const absent = async () =>
    (await page.request.get("/api/devices").then((r) => r.json())).absent.find((a: any) => a.device.name === OFF) ?? null;
  try {
    // On, read (its channels), and written down (every 30 s).
    await expect
      .poll(async () => (await page.request.get("/api/devices").then((r) => r.json())).devices.find((d: any) => d.name === OFF)?.channels?.rx?.length ?? 0, { timeout: 60_000 })
      .toBe(2);
    expect((await page.request.post("/api/place", { data: { device: OFF, place: "Backstage" } })).status()).toBe(200);
    await page.waitForTimeout(35_000);
    // Off.
    const exited = new Promise((r) => child.once("exit", r));
    child.kill("SIGTERM");
    await exited;
    await expect.poll(listed, { timeout: 90_000, intervals: [2_000] }).toBe(false);
    const a = await absent();
    expect(a.device.model).toBe("off-box");
    expect(a.device.channels.rx.length).toBe(2);
    expect(a.ago_s).toBeLessThan(150);

    // The Map keeps its box in its place, and its detail says what it was.
    await page.setViewportSize({ width: 1600, height: 900 });
    await page.goto("/#map");
    const map = page.getByTestId("map");
    const box = map.locator(`[data-testid="map-node"][data-node="${OFF}"]`);
    await expect(box).toHaveClass(/\bmissing\b/, { timeout: 30_000 });
    await expect(box).toContainText("not on the network");
    await expect(box).toContainText(/last seen (just now|\d+ min ago)/);
    await expect(box).toHaveAttribute("data-place", "Backstage");
    await clickBox(box);
    await expect(page).toHaveURL(new RegExp(`#map/device/${OFF}$`));
    const detail = page.getByTestId("map-dev-absent");
    await expect(detail).toContainText("Not on the network");
    await expect(detail).toContainText("mcontrol-e2e off-box");
    await expect(page.getByTestId("place-input")).toHaveValue("Backstage");
    // Forgotten: asked first, then gone from the Map, its place with it.
    page.once("dialog", (d) => d.accept());
    await page.getByTestId("map-forget").click();
    await expect(page).toHaveURL(/#map$/);
    await expect(box).toHaveCount(0, { timeout: 30_000 });
    expect(await absent()).toBeNull();
    expect((await page.request.get("/api/places").then((r) => r.json())).places.some((p: any) => p.device === OFF)).toBe(false);
    const log = await page.request.get("/api/changes").then((r) => r.json());
    expect(log.find((e: any) => e.kind === "place" && e.what === "forget" && e.rx_device === OFF)).toMatchObject({ ok: true });
    // A device on the network is never forgotten.
    expect((await page.request.post("/api/forget", { data: { device: DEVICE } })).status()).toBe(409);
  } finally {
    child.kill("SIGTERM");
    await page.request.post("/api/forget", { data: { device: OFF } });
  }
  expect(msgs).toEqual([]);
});

// #188, 6.12.2026: the choir's AVIO played from the untagged LAN while the
// Map said it was not on the network. A device that moves off the Dante
// network to another one the server listens on (e2e1 here) is "seen on
// another network", with its address there.
test("a device that moved to another network the server hears is seen there, not gone", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const MOVED = "dc-e2e-moved";
  const config = resolve(run, "moved-device.toml");
  const state = resolve(run, "moved-state.toml");
  rmSync(state, { force: true });
  writeFileSync(config, readFileSync(resolve(root, "e2e/fixtures/moved-device.toml"), "utf8") + `state_file = "${state}"\n`);
  const start = (ip: string) =>
    spawn(resolve(root, "target/debug/dstack-dev"), ["--config", config, "--ip", ip, "--clock", "system", "--control", resolve(run, "moved-control.sock")], {
      stdio: "ignore",
    });
  const devices = async () => page.request.get("/api/devices").then((r) => r.json());
  let child = start("10.199.0.3");
  try {
    // On the Dante network, read, and written down (every 30 s).
    await expect
      .poll(async () => (await devices()).devices.find((d: any) => d.name === MOVED)?.channels?.rx?.length ?? 0, { timeout: 60_000 })
      .toBe(2);
    await page.waitForTimeout(35_000);
    // Moved: off the Dante network, on the other one.
    let exited = new Promise((r) => child.once("exit", r));
    child.kill("SIGTERM");
    await exited;
    child = start("10.198.0.5");
    await expect
      .poll(async () => (await devices()).absent.find((a: any) => a.device.name === MOVED)?.elsewhere ?? null, { timeout: 90_000, intervals: [2_000] })
      .toEqual({ address: "10.198.0.5", interface: "e2e1" });
    // Never listed (nor controlled) from there.
    expect((await devices()).devices.some((d: any) => d.name === MOVED)).toBe(false);

    await page.goto("/#map");
    const box = page.getByTestId("map").locator(`[data-testid="map-node"][data-node="${MOVED}"]`);
    await expect(box).toContainText("on another network", { timeout: 30_000 });
    await expect(box).toContainText("heard at 10.198.0.5");
    // The SVG is replaced whenever its data changes (a click can land on a
    // box being replaced): click again until its detail is open.
    await expect
      .poll(
        async () => {
          await box.locator("rect").first().click({ force: true, timeout: 5_000 }).catch(() => undefined);
          return page.url().endsWith(`#map/device/${MOVED}`);
        },
        { timeout: 30_000 },
      )
      .toBe(true);
    await expect(page.getByTestId("map-dev-elsewhere")).toContainText("Seen on another network · 10.198.0.5 on e2e1");
    expect(msgs).toEqual([]);
  } finally {
    child.kill("SIGTERM");
    await expect.poll(async () => (await devices()).absent.find((a: any) => a.device.name === MOVED)?.elsewhere ?? null, { timeout: 90_000, intervals: [2_000] }).toBeNull().catch(() => undefined);
    await page.request.post("/api/forget", { data: { device: MOVED } });
  }
});

test("on a phone the connections' table and the drawing fit, and no page scrolls sideways", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  // A small phone: narrower than the strip of ranges, so the rows must
  // let it scroll in itself (a wider font on another machine does the
  // same to a 390 px phone).
  await page.setViewportSize({ width: 330, height: 700 });
  // What reaches past the window's right edge (nothing, when the page
  // does not scroll sideways): named, so a failure says what to fix.
  const wide = () =>
    page.evaluate(() => {
      const w = window.innerWidth;
      if (document.documentElement.scrollWidth <= w) return [];
      // Not what a scrolling ancestor clips (the nav's own strip, a table
      // in its box): only what pushes the page itself wider.
      const clipped = (e: Element) => {
        for (let p = e.parentElement; p && p !== document.body; p = p.parentElement) {
          const o = getComputedStyle(p).overflowX;
          if (o !== "visible" && p.getBoundingClientRect().right <= w + 1) return true;
        }
        return false;
      };
      return Array.from(document.querySelectorAll("body *"))
        .filter((e) => e.getBoundingClientRect().right > w + 1 && !clipped(e))
        .slice(0, 6)
        .map((e) => {
          const h = e as HTMLElement;
          return `${h.tagName.toLowerCase()}.${String(h.className).replace(/\s+/g, ".")}[${h.dataset.testid ?? ""}] right=${Math.round(h.getBoundingClientRect().right)}`;
        });
    });

  // The Links table fits a phone (#123); it is the menu's "Map as tables"
  // since #221 (the Map is the drawing on every screen).
  await page.goto("/#map/links");
  await expect(page.getByTestId("map-view-links")).toHaveClass(/\bon\b/);
  await expect(page.getByTestId("map-links").getByTestId("map-dev-row").first()).toBeVisible({ timeout: 40_000 });
  await expect(page.getByTestId("map-panel")).toBeHidden();
  // The health tiles sit two to a row: all of them within the first screen.
  const tiles = page.getByTestId("map-tiles-top");
  await expect(tiles.getByTestId("tile-clock")).toBeVisible({ timeout: 30_000 });
  expect((await tiles.boundingBox())!.height).toBeLessThan(420);
  expect(await wide()).toEqual([]);
  await page.goto("/#map");
  await expect(page.getByTestId("map").locator("svg.map")).toBeVisible();
  await expect(page.getByTestId("map-view")).toHaveCount(0);
  // The schema scrolls inside its box, not the page.
  expect(await wide()).toEqual([]);

  // The wide tables scroll inside their boxes too.
  for (const view of ["changes", "routing", "clock", "network"]) {
    await page.goto(`/#${view}`);
    await expect(page.locator(".page-head h1")).not.toBeEmpty();
    await page.waitForTimeout(500);
    expect(await wide(), `${view} fits the phone's width`).toEqual([]);
  }
  expect(msgs).toEqual([]);
});

// #206 (owner, 7.12.2026): a connection that plays fine is green, however
// close its peak comes to its latency; only late packets colour it. The
// suite's quiet namespace never brings its own device near its 10 ms, so
// the server's real /api/links answer is passed on with that one line's
// peaks set to 94 % of the latency and no late packet: what a rig's
// wireless mic receiver → IEM mixer showed (625 of 666 µs).
test("a connection with its peak close to the latency and no late packet is green, its headroom a figure", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await expect
    .poll(async () => (await page.request.get("/api/links").then((r) => r.json())).links.some((l: any) => l.to === DEVICE), {
      timeout: 40_000,
    })
    .toBe(true);
  await page.route("**/api/links", async (route) => {
    const res = await route.fetch();
    const body = await res.json();
    for (const l of body.links) {
      if (l.from !== DEVICE || l.to !== DEVICE) continue;
      for (const w of ["", "_5m", "_3h", "_6h"]) {
        l[`latency${w}_us`] = 10_000;
        l[`peak${w}_us`] = 9_400;
      }
      for (const k of ["late_5m", "late_1h", "late_3h", "late_6h", "late_s_5m", "late_s_1h", "late_s_3h", "late_s_6h"]) l[k] = 0;
    }
    await route.fulfill({ response: res, json: body });
  });

  await noLosses(page);
  await page.goto("/#map");
  const line = page.getByTestId("map").locator(`[data-testid="map-edge"][data-from="${DEVICE}"][data-to="${DEVICE}"]`);
  await expect(line).toHaveAttribute("data-state", "ok", { timeout: 40_000 });
  await expect(line).toHaveClass(/\bok\b/);
  // Every window: still green.
  for (const s of [300, 10800, 21600, 3600]) {
    await page.locator(`[data-testid="map-range"][data-range="${s}"]`).click();
    await expect(line).toHaveAttribute("data-state", "ok");
  }
  // The headroom stays a figure on the line's hover, never a colour (the
  // rig line's count is map::tests' `h.warn`); the Audio legend's one
  // amber key is the late packets' (#345).
  await expect(line.locator("title")).toContainText("worst peak 9.40 ms at latency 10.00 ms");
  await expect(page.locator(".legend")).not.toContainText("near the latency");
  await expect(page.locator(".legend i.warn")).toHaveCount(1);
  await page.unrouteAll({ behavior: "wait" });
  expect(msgs).toEqual([]);
});

test("late packets the box's config accepts for their sender colour nothing and stay counted; any other line's are red (#351)", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await expect
    .poll(async () => (await page.request.get("/api/links").then((r) => r.json())).links.some((l: any) => l.from === DEVICE && l.to === DEVICE), {
      timeout: 40_000,
    })
    .toBe(true);
  // The quiet network makes no late packet: the real answer with 71 of them.
  let accepted = false;
  await page.route("**/api/links", async (route) => {
    const res = await route.fetch();
    const body = await res.json();
    for (const l of body.links) {
      if (l.from !== DEVICE || l.to !== DEVICE) continue;
      expect(l.late_accepted).toBe(false);
      l.late_accepted = accepted;
      l.late_5m = 71;
      l.late_s_5m = 40;
    }
    await route.fulfill({ response: res, json: body });
  });
  await page.route(`**/api/history/${DEVICE}?*`, async (route) => {
    const res = await route.fetch();
    const body = await res.json();
    for (const f of body.flows)
      if (f.sources.includes(DEVICE)) {
        f.late_total = 71;
        f.peak_us = 2 * f.latency_us;
      }
    await route.fulfill({ response: res, json: body });
  });
  const open = async (hash: string) => page.evaluate((h) => (location.hash = h), hash);

  const line = page.getByTestId("map").locator(`[data-testid="map-edge"][data-from="${DEVICE}"][data-to="${DEVICE}"]`);
  const strip = page.locator("a.tile", { hasText: "71 late" });
  await noLosses(page);
  await page.goto("/#map");
  await expect(line).toHaveAttribute("data-state", "bad", { timeout: 40_000 });
  await expect(strip).toHaveCount(1);
  await line.locator("path.hit").dispatchEvent("click");
  await expect(page.getByTestId("map-title")).toHaveText(`${DEVICE} \u2192 ${DEVICE}`);
  await page.getByTestId("map-details-open").click();
  await expect(page.getByTestId("map-late")).toHaveClass(/\bbad\b/);
  await expect(page.getByTestId("map-worst")).toHaveClass(/\bbad\b/);
  await expect(page.getByTestId("lat-source-late")).toHaveClass(/\bbad\b/);

  accepted = true;
  await expect(line).toHaveAttribute("data-state", "ok", { timeout: 30_000 });
  await expect(strip).toHaveCount(0);
  await expect(line.locator("title")).toContainText("late packets 71 in the last 5 minutes, accepted");
  // Its panel counts them all the same, none of the figures in a colour.
  await expect(page.getByTestId("map-late")).toContainText("71 in the last 5 minutes");
  await expect(page.getByTestId("map-late")).toContainText("accepted");
  await expect(page.getByTestId("map-state")).toContainText("71 late in the last 5 minutes, accepted");
  await expect(page.getByTestId("map-state")).not.toHaveClass(/\b(warn|bad)\b/);
  await expect(page.getByTestId("lat-source-late")).toHaveText("71");
  await expect(page.getByTestId("lat-source-late")).not.toHaveClass(/\b(warn|bad)\b/);
  await expect(page.getByTestId("map-late")).not.toHaveClass(/\b(warn|bad)\b/);
  await expect(page.getByTestId("map-worst")).toContainText("over the latency");
  await expect(page.getByTestId("map-worst")).not.toHaveClass(/\b(warn|bad)\b/);
  // The connections' table of the Map, and Routing's cross-point.
  await open("#map/links");
  const row = page.getByTestId("map-links").locator(`[data-edge="#map/link/${DEVICE}/${DEVICE}"]`);
  await expect(row.getByTestId("late-packets")).toHaveText("71");
  for (const f of [row.getByTestId("late-packets"), row.getByTestId("late-seconds")]) await expect(f).not.toHaveClass(/\b(warn|bad)\b/);
  // The devices' table never says "no late packets" over some.
  await open("#map/devices");
  const drow = page.locator(`[data-testid="map-device-row"][data-name="${DEVICE}"]`);
  await expect(drow).toBeVisible();
  await expect(drow).not.toContainText("no late packets");
  await open("#routing");
  const cell = page.locator(`[data-testid="cell"][data-rx="${DEVICE}"][data-tx="${DEVICE}"]`);
  await expect(cell).toHaveAttribute("title", /late packets in the last 5 minutes, accepted/);
  await expect(cell).toHaveClass(/\bok\b/);
  // A poll still in its handler as the test ends fails it.
  await page.unrouteAll({ behavior: "wait" });
  expect(msgs).toEqual([]);
});

// Owner, 25.12.2026 (#345): "teraz tam uz ani ip nie je", "nazov pc nie je
// jasne ci to je .lan alebo nieco ine", "chybaju url ako sa dostat na
// jednotlive sluzby". The names come from the venue's DNS, a service's page
// from the service itself, another page from the box's config.
test("a box says the name it answers to and its address, a service its page, and a click on that page chooses nothing", async ({ page, context }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const devices = (await page.request.get("/api/devices").then((r) => r.json())).devices;
  const ip = devices.find((d: any) => d.name === DEVICE).address.split(":")[0];
  await expect
    .poll(async () => (await page.request.get("/api/addresses").then((r) => r.json())).names[ip], { timeout: 60_000 })
    .toMatch(/\.lan$/);
  // The page the config names, on the far sender's bridge, which this suite
  // draws nowhere: the server's own answer is passed on with that page moved
  // to the test device's box (in the config it would stand in the middle of
  // a box other tests click).
  const known = await page.request.get("/api/addresses").then((r) => r.json());
  expect(known.pages).toContainEqual({ on: FAR.device, ...NAMES.page });
  await page.route("**/api/addresses", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    for (const p of json.pages) if (p.on === FAR.device) p.on = DEVICE;
    await route.fulfill({ response, json });
  });
  await page.goto("/#map");
  const map = page.getByTestId("map");
  const box = map.locator(`[data-testid="map-node"][data-node="${DEVICE}"]`);
  await expect(box.getByTestId("map-node-at").first()).toContainText(ip, { timeout: 30_000 });
  await expect(box.getByTestId("map-node-at").first()).toContainText(known.names[ip]);
  const link = box.getByTestId("map-page");
  await expect(link).toHaveAttribute("href", NAMES.page.url);
  await expect(link.locator("text")).toHaveText(`${NAMES.page.name} · ${NAMES.page.url.replace("http://", "")}`);

  // A click opens the page in a tab of its own; the Map chooses nothing.
  const [opened] = await Promise.all([context.waitForEvent("page"), link.click()]);
  expect(opened.url()).toBe(NAMES.page.url);
  await opened.close();
  await expect(page).toHaveURL(/#map$/);

  // A drawing replaced between the press and the release (a new read came)
  // costs no click: what was pressed is chosen, and a press beside is none.
  const redraw = () => map.evaluate((el) => void (el.innerHTML = el.innerHTML));
  const at = (await box.locator("rect").first().boundingBox())!;
  await page.mouse.move(at.x + at.width / 2, at.y + at.height - 3);
  await page.mouse.down();
  await redraw();
  await page.mouse.up();
  await expect(page).toHaveURL(new RegExp(`#map/device/${DEVICE}$`));
  const wrap = (await map.boundingBox())!;
  await page.mouse.move(wrap.x + 4, wrap.y + 4);
  await page.mouse.down();
  await redraw();
  await page.mouse.up();
  await expect(page).toHaveURL(/#map$/);

  // The ways to it when the published name fails (owner, 25.12.2026: "to
  // potrebujem len v 0.1% situacii"): in the chosen box's closed Details.
  const ways = page.getByTestId("map-ways");
  await clickBox(box);
  await expect(page.getByTestId("map-title")).toHaveText(DEVICE);
  await expect(ways.first()).toBeHidden();
  await page.getByTestId("map-details-open").click();
  await expect(ways).toHaveText([/^e2e-desk\.lan:18790\/desk/]);
  const hrefs = () => page.getByTestId("map-way").evaluateAll((all) => all.map((a) => a.getAttribute("href")));
  expect(await hrefs()).toEqual(NAMES.page.local);

  // A rig service nobody published: no link on the Map (never a `.lan`
  // one), its page as it answered, by the name and by the address.
  await page.getByTestId("map-layer-video").click();
  const service = map.locator(`[data-testid="map-node"][data-service="${ip}:18790"]`);
  await clickBox(service);
  await expect.poll(hrefs, { timeout: 60_000 }).toEqual([`http://${known.names[ip]}:18790/`, `http://${ip}:18790/`]);
  await expect(service.getByTestId("map-page")).toHaveCount(0);
  expect(msgs).toEqual([]);
});

// Owner, 25.12.2026 (#345): "neviem naco je ta duplicita ze nazov pc je
// mbc-snv a hned pod tym je napisane mbc-snv.lan".
test("a box that answers to its own name in the network says it once, as its title", async ({ page }) => {
  test.setTimeout(90_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const devices = (await page.request.get("/api/devices").then((r) => r.json())).devices;
  const ip = devices.find((d: any) => d.name === DEVICE).address.split(":")[0];
  let name = `${DEVICE}.lan`;
  await page.route("**/api/addresses", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    json.names[ip] = name;
    await route.fulfill({ response, json });
  });
  await page.goto("/#map");
  const box = page.getByTestId("map").locator(`[data-testid="map-node"][data-node="${DEVICE}"]`);
  await expect(box.locator("text.name")).toHaveText([name], { timeout: 30_000 });
  await expect(box.getByTestId("map-node-at")).toHaveText([ip]);
  // The search finds it by the title that is written on it.
  await page.getByTestId("map-find").fill(name.toUpperCase());
  await expect(box).toHaveClass(/\bhit\b/);
  await page.getByTestId("map-find").fill("");
  await expect(box).not.toHaveClass(/\bhit\b/);
  // Known by another name: both are said, on the page's next read.
  name = "desk-e2e.lan";
  await expect(box.locator("text.name")).toHaveText([DEVICE], { timeout: 30_000 });
  await expect(box.getByTestId("map-node-at")).toHaveText([`${name} · ${ip}`]);
  expect(msgs).toEqual([]);
});
