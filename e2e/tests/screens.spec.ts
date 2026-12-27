import { test, expect, type ConsoleMessage } from "@playwright/test";

// The stage displays (#385, owner 27.12.2026): the Video view had none as a
// device of its own. presenter names each as a link of kind `stage`; here its
// answer (1.4.0 at SNV) is added to the suite's own services. A display's
// setting and its place are kept by its label, on the real server.
const PRESENTER = "e2e-presenter.lan:80";
const ON = "E2E Stage SD2";
const DARK = "E2E Stage SD3";

test("a stage display is a device of its own with presenter's line, grey while not connected, and hidden by its own setting", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const tv = (id: string, to: string, detail: string, problems: string[]) =>
    ({ id, to, kind: "stage", direction: "down", state: "on", health: problems.length ? "bad" : "ok", problems, detail });
  await page.route("**/api/services", async (route) => {
    const response = await route.fetch();
    const all = await response.json();
    const status = {
      app: "presenter", version: "1.4.0", health: "ok", problems: [],
      stage_displays: { b35b: { label: ON, health: "ok" }, "0459": { label: DARK, health: "bad" } },
      links: [tv("stage-1", "sd2l.lan", ON, []), tv("stage-2", "sd3l.lan", DARK, ["no page is paired with the display"])],
    };
    all.push({ ...all[0], id: PRESENTER, host: "e2e-presenter.lan", app: "presenter", version: "1.4.0", health: "ok", problems: [], status, error: null, machine: null, listed_by: null });
    await route.fulfill({ response, json: all });
  });
  const setting = async () =>
    ((await page.request.get("/api/places").then((r) => r.json())).shows as { device: string; show: string }[]).find((s) => s.device === DARK)?.show ?? "always";

  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/#map/video");
  const map = page.getByTestId("map");
  const node = (name: string) => map.locator(`[data-testid="map-node"][data-node="${name}"]`);
  await page.getByTestId("map-layer-video").click();
  await expect(node(ON)).toBeVisible({ timeout: 40_000 });
  try {
    // Each at the top of its column, its address below its name.
    await expect(node(ON)).toHaveClass(/\bscreen\b/);
    await expect(node(ON)).toContainText("sd2l.lan");
    await expect(node(ON)).toHaveAttribute("data-top", "");
    const line = (to: string) => map.locator(`[data-testid="map-edge"][data-from="${PRESENTER}"][data-to="${to}"]`);
    await expect(line(ON)).toBeAttached();
    // The one without power: grey, said why, no trouble of the rig.
    await expect(node(DARK)).toHaveClass(/\bmissing\b/);
    await expect(node(DARK)).toContainText("not connected");
    await expect(node(DARK)).not.toHaveClass(/\b(bad|warn)\b/);
    await expect(line(DARK)).toHaveAttribute("data-state", "unknown");
    await expect(page.locator('[data-testid^="tile-"]', { hasText: DARK })).toHaveCount(0);

    // A click opens its panel: when it is drawn is set there.
    await node(DARK).click();
    const edit = page.locator(`[data-testid="map-show"][data-device="${DARK}"]`);
    await expect(edit).toHaveAttribute("data-show", "always");
    page.once("dialog", (d) => void d.accept());
    await edit.locator('[data-testid="map-show-value"][data-value="when-on"]').click();
    await expect(edit).toHaveAttribute("data-show", "when-on");
    expect(await setting()).toBe("when-on");
    await expect(node(DARK)).toHaveCount(0);
    await expect(node(ON)).toBeVisible();
    await expect(page.getByTestId("map-hidden")).toContainText("hidden");
  } finally {
    expect((await page.request.post("/api/map-show", { data: { device: DARK, show: "always" } })).status()).toBe(200);
  }
  expect(await setting()).toBe("always");
  expect(msgs).toEqual([]);
});

// A wall (#347, PP 27.12.2026): Arena is closed between events, and
// presenter's line to it was red on a day with none. It is grey "not
// connected"; the event set names it, and with the event near its line is red.
test("a wall that is not connected is grey, and red once an event needs it", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const WALL = "e2e-wall.lan:8100";
  const WHY = "no answer of the wall";
  await page.route("**/api/services", async (route) => {
    const response = await route.fetch();
    const all = await response.json();
    const status = {
      app: "presenter", version: "1.4.0", health: "ok", problems: [],
      walls: { c81a: { label: "arena songs", health: "bad" } },
      links: [{ id: "resolume-arena-songs", to: WALL, kind: "resolume", direction: "down", state: "on", health: "bad", problems: [WHY], detail: "arena songs" }],
    };
    all.push({ ...all[0], id: PRESENTER, host: "e2e-presenter.lan", app: "presenter", version: "1.4.0", health: "ok", problems: [], status, error: null, machine: null, listed_by: null });
    await route.fulfill({ response, json: all });
  });
  // The server's own event set, with the wall in it.
  let due = false;
  await page.route("**/api/readiness", async (route) => {
    const response = await route.fetch();
    const all = await response.json();
    all.due = due;
    all.items = [{ name: "LED wall songs", state: "idle", why: WHY, read: { kind: "service", target: PRESENTER, pointer: "/walls/c81a/health" } }];
    await route.fulfill({ response, json: all });
  });

  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/#map");
  await page.getByTestId("map-layer-video").click();
  const line = page.getByTestId("map").locator(`[data-testid="map-edge"][data-from="${PRESENTER}"][data-to="${WALL}"]`);
  const said = page.getByTestId("map-tiles-top").getByTestId("map-problem").filter({ hasText: WHY });
  await expect(line).toHaveAttribute("data-state", "unknown", { timeout: 40_000 });
  await expect(said).toHaveCount(0);
  due = true;
  await expect(line).toHaveAttribute("data-state", "bad", { timeout: 30_000 });
  await expect(said).toHaveCount(1);
  await expect(said).toHaveClass(/\bbad\b/);
  expect(msgs).toEqual([]);
});
