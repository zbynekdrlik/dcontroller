import { test, expect, type ConsoleMessage } from "@playwright/test";
import { newEntries } from "../env";

// When a device is drawn on the Map (#255, owner 14.12.2026, proposal v2):
// nothing leaves the Map by itself; the owner sets a device "only when on"
// or "only on a problem" in its panel, on a confirm, logged in Changes. A
// device left out has no box and no line, its receiver says "1 source
// offline", and a chip in the bar draws it again.
const DEVICE = "dc-e2e-device";
const GONE = "dc-e2e-show-gone";

type Entry = { kind: string; what: string; rx_device: string; name_before: string | null; name_after: string | null; ok: boolean; user: string };

test("a device's Map setting leaves its box out, a chip draws it again, and every change is confirmed and logged", async ({ page }) => {
  test.setTimeout(180_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const posted: string[] = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/api/map-show")) posted.push(r.postData() ?? "");
  });
  // A source that is not on the network: a box of the Audio view, as an
  // absent device is (the SNV case: dsg at PP).
  const subscribe = (source: { channel: string; device: string } | null) =>
    page.request.post("/api/subscription", { data: { rx_device: DEVICE, rx_channel: 2, source } });
  const setting = async () =>
    ((await page.request.get("/api/places").then((r) => r.json())).shows as { device: string; show: string }[]).find((s) => s.device === GONE)?.show ?? "always";
  const changes = async (): Promise<Entry[]> => page.request.get("/api/changes").then((r) => r.json());

  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/#map");
  const map = page.getByTestId("map");
  const node = (name: string) => map.locator(`[data-testid="map-node"][data-node="${name}"]`);
  const line = map.locator(`[data-testid="map-edge"][data-from="${GONE}"][data-to="${DEVICE}"]`);
  const mark = node(DEVICE).getByTestId("map-node-hidden");
  const offline = page.getByTestId("map-reveal-offline");
  const quiet = page.getByTestId("map-reveal-quiet");
  await expect(node(DEVICE)).toBeVisible({ timeout: 40_000 });
  const before = await changes();
  try {
    expect((await subscribe({ channel: "Mic", device: GONE })).status()).toBe(200);
    // Drawn always until set (#255: the owner's correction, a key device
    // stays): its box, its dotted line, no chip, no mark.
    await expect(node(GONE)).toHaveClass(/\bmissing\b/, { timeout: 40_000 });
    await expect(line).toBeAttached();
    await expect(offline).toHaveCount(0);
    await expect(quiet).toHaveCount(0);
    await expect(mark).toHaveCount(0);

    // Its panel: the setting in force is "Always".
    await page.goto(`/#map/device/${GONE}`);
    const edit = page.locator(`[data-testid="map-show"][data-device="${GONE}"]`);
    await expect(edit).toHaveAttribute("data-show", "always");
    const value = (v: string) => edit.locator(`[data-testid="map-show-value"][data-value="${v}"]`);
    await expect(value("always")).toHaveAttribute("aria-pressed", "true");

    // A dismissed confirm changes nothing and sends nothing.
    page.once("dialog", (d) => d.dismiss());
    await value("when-on").click();
    await expect(value("always")).toHaveAttribute("aria-pressed", "true");
    expect(posted).toEqual([]);

    // "Only when on", confirmed: it is off, so its box and its line go;
    // the receiver says so; the chip counts it.
    let asked = "";
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await value("when-on").click();
    await expect(edit).toHaveAttribute("data-show", "when-on");
    expect(asked).toBe(`Show ${GONE} on the Map: only when on?`);
    await expect(edit.getByTestId("map-show-note")).toHaveText(`${GONE}: only when on`);
    expect(await setting()).toBe("when-on");
    await expect(node(GONE)).toHaveCount(0);
    await expect(line).toHaveCount(0);
    // Its words, the source's name in its hover (an SVG `<title>` inside the
    // text, so the text's content holds both).
    await expect(mark).toHaveAttribute("data-count", "1");
    await expect(mark).toContainText("1 source offline");
    await expect(mark.locator("title")).toHaveText(`${GONE}: not on the network · not drawn`);
    await expect(offline).toHaveText("1 offline");
    await expect(offline).toHaveAttribute("aria-pressed", "false");
    // Its panel stays: the box is chosen, only the drawing leaves it out.
    await expect(page.getByTestId("map-title")).toContainText(GONE);

    // The chip draws it again with its line; the mark goes; again: out.
    await offline.click();
    await expect(offline).toHaveAttribute("aria-pressed", "true");
    await expect(node(GONE)).toHaveCount(1);
    await expect(line).toBeAttached();
    await expect(mark).toHaveCount(0);
    await offline.click();
    await expect(offline).toHaveAttribute("aria-pressed", "false");
    await expect(node(GONE)).toHaveCount(0);

    // "Only on a problem": its line is not measured, nothing is wrong, so
    // it is quiet: out, the quiet chip counts it. It is off the network
    // all the same, so its receiver still says so.
    page.once("dialog", (d) => void d.accept());
    await value("on-problem").click();
    await expect(edit).toHaveAttribute("data-show", "on-problem");
    expect(await setting()).toBe("on-problem");
    await expect(quiet).toHaveText("1 quiet");
    await expect(offline).toHaveCount(0);
    await expect(node(GONE)).toHaveCount(0);
    await expect(mark).toContainText("1 source offline");
    await quiet.click();
    await expect(node(GONE)).toHaveCount(1);
    await expect(mark).toHaveCount(0);
    await quiet.click();
    await expect(node(GONE)).toHaveCount(0);

    // Its line in trouble (red: three late packets a minute and more) draws it with
    // no chip. The quiet namespace loses nothing, so the server's own
    // figures are passed on with the test device's line cloned as one
    // from it, late (#206's way: `route.fetch()`, one line changed).
    await expect
      .poll(async () => ((await page.request.get("/api/links").then((r) => r.json())).links as { to: string }[]).some((l) => l.to === DEVICE), { timeout: 40_000 })
      .toBe(true);
    await page.route("**/api/links", async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      const own = json.links.find((l: { from: string; to: string }) => l.to === DEVICE);
      json.links.push({ ...own, from: GONE, to: DEVICE, late_5m: 40, late_1h: 400, late_3h: 1200, late_6h: 2400 });
      await route.fulfill({ response, json });
    });
    await expect(node(GONE)).toHaveCount(1, { timeout: 30_000 });
    await expect(line).toHaveAttribute("data-state", "bad");
    await expect(quiet).toHaveCount(0);
    await expect(mark).toHaveCount(0);
    await page.unroute("**/api/links");
    await expect(node(GONE)).toHaveCount(0, { timeout: 30_000 });
    await expect(quiet).toHaveText("1 quiet");

    // Back to "Always": drawn as before, no chip.
    page.once("dialog", (d) => void d.accept());
    await value("always").click();
    await expect(edit).toHaveAttribute("data-show", "always");
    expect(await setting()).toBe("always");
    await expect(node(GONE)).toHaveCount(1);
    await expect(line).toBeAttached();
    await expect(quiet).toHaveCount(0);

    // A device set "only when on" that is on stays drawn: the test device.
    await page.goto(`/#map/device/${DEVICE}`);
    const own = page.locator(`[data-testid="map-show"][data-device="${DEVICE}"]`);
    page.once("dialog", (d) => void d.accept());
    await own.locator('[data-testid="map-show-value"][data-value="when-on"]').click();
    await expect(own).toHaveAttribute("data-show", "when-on");
    await expect(node(DEVICE)).toBeVisible();
    await expect(offline).toHaveCount(0);
    page.once("dialog", (d) => void d.accept());
    await own.locator('[data-testid="map-show-value"][data-value="always"]').click();
    await expect(own).toHaveAttribute("data-show", "always");

    // Every change logged with both words.
    const mine = newEntries(before, await changes()).filter((e) => e.kind === "place" && e.what === "show");
    expect(mine.map((e) => [e.rx_device, e.name_before, e.name_after, e.ok])).toEqual([
      [DEVICE, "only when on", "always", true],
      [DEVICE, "always", "only when on", true],
      [GONE, "only on a problem", "always", true],
      [GONE, "only when on", "only on a problem", true],
      [GONE, "always", "only when on", true],
    ]);
    expect(posted.length).toBe(5);
  } finally {
    await page.unroute("**/api/links");
    for (const device of [GONE, DEVICE]) await page.request.post("/api/map-show", { data: { device, show: "always" } });
    await subscribe(null);
  }
  expect(msgs).toEqual([]);
});
