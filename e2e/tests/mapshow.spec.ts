import { test, expect, type ConsoleMessage } from "@playwright/test";
import { newEntries } from "../env";

// When a device is drawn on the Map (#255, owner 14.12.2026, proposal v2):
// nothing leaves the Map by itself; the owner sets a device "only when on"
// or "only on a problem" in its panel, on a confirm, logged in Changes. A
// device left out has no box and no line, nothing else says so, and one button
// in the bar counts them and draws every device left out too, marked.
const DEVICE = "dc-e2e-device";
const BRIDGE = "dc-e2e-bridge";
const GONE = "dc-e2e-show-gone";

type Entry = { kind: string; what: string; rx_device: string; name_before: string | null; name_after: string | null; ok: boolean; user: string };

test("a device's Map setting leaves its box out, the hidden button draws it marked, and every change is confirmed and logged", async ({ page }) => {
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
  const hidden = page.getByTestId("map-hidden");
  await expect(node(DEVICE)).toBeVisible({ timeout: 40_000 });
  const before = await changes();
  try {
    expect((await subscribe({ channel: "Mic", device: GONE })).status()).toBe(200);
    // Drawn always until set (#255: the owner's correction, a key device
    // stays): its box, its dotted line, no button.
    await expect(node(GONE)).toHaveClass(/\bmissing\b/, { timeout: 40_000 });
    await expect(line).toBeAttached();
    await expect(hidden).toHaveCount(0);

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

    // "Only when on", confirmed: it is off, so its box and its line go; the
    // button counts it.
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
    // Only the button counts it: its receiver's box says nothing (owner,
    // 25.12.2026: "nerozumiem tym textom '1 sources offline'"). The strip's
    // words are a unit test's (`map/agree.rs`): here a trouble hides them.
    await expect(node(DEVICE)).not.toContainText("offline");
    await expect(hidden).toHaveText("1 hidden");
    await expect(hidden).toHaveAttribute("aria-pressed", "false");
    // Its panel stays: the box is chosen, only the drawing leaves it out.
    await expect(page.getByTestId("map-title")).toContainText(GONE);

    // The button draws it with its line. Nothing is
    // chosen meanwhile: what came stands out by its frame, the rest steps
    // back (owner, 25.12.2026: "vobec neviem ktore zariadenia vlastne
    // pribudli na mapu").
    await page.goto("/#map");
    await hidden.click();
    await expect(hidden).toHaveAttribute("aria-pressed", "true");
    await expect(node(GONE)).toHaveCount(1);
    await expect(line).toBeAttached();
    await page.mouse.move(2, 2);
    await expect(node(GONE)).toHaveCSS("opacity", "1");
    await expect(node(GONE).locator("text.name")).toHaveCSS("opacity", "1");
    await expect(line).toHaveCSS("opacity", "1");
    await expect(node(BRIDGE)).toHaveCSS("opacity", "0.3");
    const frame = (name: string) => node(name).locator("rect").first().evaluate((r) => getComputedStyle(r).stroke);
    expect(await frame(GONE)).not.toBe(await frame(BRIDGE));
    await hidden.click();
    await expect(hidden).toHaveAttribute("aria-pressed", "false");
    await expect(node(GONE)).toHaveCount(0);
    await expect(node(BRIDGE)).toHaveCSS("opacity", "1");
    await page.goto(`/#map/device/${GONE}`);

    // "Only on a problem": its line is not measured, nothing is wrong, so
    // it is out, and the button counts it.
    page.once("dialog", (d) => void d.accept());
    await value("on-problem").click();
    await expect(edit).toHaveAttribute("data-show", "on-problem");
    expect(await setting()).toBe("on-problem");
    await expect(hidden).toHaveText("1 hidden");
    await expect(node(GONE)).toHaveCount(0);
    await hidden.click();
    await expect(node(GONE)).toHaveCount(1);
    await hidden.click();
    await expect(node(GONE)).toHaveCount(0);

    // Its line in trouble (it left the network two minutes ago while its
    // receiver takes from it: amber, #345) draws it with no button. The suite's
    // absent source was never on the network, so the server's own answer is
    // passed on with it as one that just left (#206's way).
    await page.route("**/api/devices", async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      const own = json.devices.find((d: { name: string }) => d.name === DEVICE);
      const at = Math.floor(Date.now() / 1000) - 120;
      json.absent = [
        ...(json.absent ?? []).filter((a: { device: { name: string } }) => a.device.name !== GONE),
        { device: { ...structuredClone(own), name: GONE, address: "10.199.0.250:4440", channels: { rx: [], tx: [] } }, last_seen: at, ago_s: 120 },
      ];
      await route.fulfill({ response, json });
    });
    await expect(node(GONE)).toHaveCount(1, { timeout: 30_000 });
    await expect(line).toHaveAttribute("data-state", "warn");
    await expect(hidden).toHaveCount(0);
    await page.unroute("**/api/devices");
    await expect(node(GONE)).toHaveCount(0, { timeout: 30_000 });
    await expect(hidden).toHaveText("1 hidden");

    // Back to "Always": drawn as before, no button.
    page.once("dialog", (d) => void d.accept());
    await value("always").click();
    await expect(edit).toHaveAttribute("data-show", "always");
    expect(await setting()).toBe("always");
    await expect(node(GONE)).toHaveCount(1);
    await expect(line).toBeAttached();
    await expect(hidden).toHaveCount(0);

    // A device set "only when on" that is on stays drawn: the test device.
    await page.goto(`/#map/device/${DEVICE}`);
    const own = page.locator(`[data-testid="map-show"][data-device="${DEVICE}"]`);
    page.once("dialog", (d) => void d.accept());
    await own.locator('[data-testid="map-show-value"][data-value="when-on"]').click();
    await expect(own).toHaveAttribute("data-show", "when-on");
    await expect(node(DEVICE)).toBeVisible();
    await expect(hidden).toHaveCount(0);
    page.once("dialog", (d) => void d.accept());
    await own.locator('[data-testid="map-show-value"][data-value="always"]').click();
    await expect(own).toHaveAttribute("data-show", "always");
    // The server's answer, which comes after its log: the page's own read of
    // the places can bring the value before it.
    await expect(own.getByTestId("map-show-note")).toHaveText(`${DEVICE}: always`);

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
    await page.unroute("**/api/devices");
    for (const device of [GONE, DEVICE]) await page.request.post("/api/map-show", { data: { device, show: "always" } });
    await subscribe(null);
  }
  expect(msgs).toEqual([]);
});

// The server counts how long ago an absent device was heard, so with one
// absent every read differs. The chosen device's own actions stay the same
// elements meanwhile: one made anew between a press and its release took no
// click, and a half-typed value was lost (#345).
test("a chosen device's actions stay in place while another device's time runs", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  let reads = 0;
  await page.route("**/api/devices", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    const own = json.devices.find((d: { name: string }) => d.name === DEVICE);
    reads += 1;
    json.absent = [
      ...(json.absent ?? []),
      { device: { ...structuredClone(own), name: GONE, address: "10.199.0.250:4440", channels: { rx: [], tx: [] } }, last_seen: 1000, ago_s: 7200 + reads },
    ];
    await route.fulfill({ response, json });
  });
  await page.goto("/#map");
  await expect(page.getByTestId("map").locator(`[data-testid="map-node"][data-node="${DEVICE}"]`)).toBeVisible({ timeout: 40_000 });
  await page.goto(`/#map/device/${DEVICE}`);
  const edit = page.locator(`[data-testid="map-show"][data-device="${DEVICE}"]`);
  await expect(edit).toBeVisible();
  await edit.evaluate((e) => ((e as HTMLElement).dataset.same = "yes"));
  const from = reads;
  await expect.poll(() => reads, { timeout: 40_000 }).toBeGreaterThan(from + 3);
  await expect(edit).toHaveAttribute("data-same", "yes");
  expect(msgs).toEqual([]);
});

// Any box in any view (#385, owner 26.12.2026: "vidim tam dev2 a nemozem ho
// schovat ako sa mi to da v audiu"): a PC with one rig service stands in the
// Video view and is left out there by the same setting, in its own panel.
test("a PC of the Video view is left out by its own setting, and comes back by itself when its service is in trouble", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const PC = "dc-e2e-lone";
  const ID = "10.199.0.251:9898";
  const KEY = `machine:${PC}`;
  let health = "ok";
  // The server's own answer, passed on with one more service.
  await page.route("**/api/services", async (route) => {
    const response = await route.fetch();
    const json = await response.json();
    const machine = { name: PC, addresses: ["10.199.0.251"] };
    const problems = health === "ok" ? [] : ["no signal"];
    json.push({
      id: ID, host: "10.199.0.251", app: "lipsync", version: "1.8.43", run_id: "1", health, problems, age_s: 1, error: null, contract: 2, machine, state: "on", switchable: false, unwell_ms: health === "ok" ? null : 600_000,
      status: { app: "lipsync", version: "1.8.43", health, problems, contract: 2, machine, state: "on" },
    });
    await route.fulfill({ response, json });
  });
  const changes = async (): Promise<(Entry & { rx_label: string })[]> => page.request.get("/api/changes").then((r) => r.json());
  await page.setViewportSize({ width: 1600, height: 900 });
  const map = page.getByTestId("map");
  const frame = map.locator(`.node.machine[data-machine="${PC}"]`);
  const row = map.locator(`.node.row[data-node="${ID}"]`);
  const hidden = page.getByTestId("map-hidden");
  const before = await changes();
  try {
    await page.goto("/#map");
    await page.getByTestId("map-layer-video").click();
    await expect(frame).toBeVisible({ timeout: 40_000 });
    await expect(row).toBeVisible();
    await expect(hidden).toHaveCount(0);

    // Its head is chosen as the owner does, and its panel has the setting.
    const edit = page.locator(`[data-testid="map-show"][data-device="${KEY}"]`);
    await expect(async () => {
      const at = await frame.evaluate((g) => {
        const r = g.querySelector("text.name")!.getBoundingClientRect();
        return { x: r.x + 4, y: r.y + r.height / 2 };
      });
      await page.mouse.click(at.x, at.y);
      await expect(edit).toHaveAttribute("data-show", "always", { timeout: 2_000 });
    }).toPass({ timeout: 20_000 });
    let asked = "";
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await edit.locator('[data-testid="map-show-value"][data-value="on-problem"]').click();
    await expect(edit).toHaveAttribute("data-show", "on-problem");
    expect(asked).toBe(`Show ${PC} on the Map: only on a problem?`);
    await expect(edit.getByTestId("map-show-note")).toHaveText(`${PC}: only on a problem`);
    await expect(frame).toHaveCount(0);
    await expect(row).toHaveCount(0);
    await expect(hidden).toHaveText("1 hidden");

    // The button draws it, marked; the Audio view has nothing of it.
    await hidden.click();
    await expect(frame).toHaveClass(/\bwas-hidden\b/);
    await expect(row).toBeVisible();
    await hidden.click();
    await expect(frame).toHaveCount(0);
    await page.getByTestId("map-layer-audio").click();
    await expect(page.getByTestId("map-layer-audio")).toHaveClass(/\bon\b/);
    await expect(hidden).toHaveCount(0);
    await page.getByTestId("map-layer-video").click();
    await expect(hidden).toHaveText("1 hidden");

    // Its service in trouble brings it back by itself.
    health = "bad";
    await expect(frame).toBeVisible({ timeout: 30_000 });
    await expect(row).toContainText("no signal");
    health = "ok";
    await expect(frame).toHaveCount(0, { timeout: 30_000 });

    // Its service's own panel has the setting of the row; Changes says the
    // PC by its name and leads to it.
    await page.goto(`/#map/service/${encodeURIComponent(ID)}`);
    await expect(page.locator(`[data-testid="map-show"][data-device="${ID}"]`)).toHaveAttribute("data-show", "always");
    const mine = newEntries(before, await changes()).filter((e) => e.kind === "place" && e.what === "show");
    expect(mine.map((e) => [e.rx_device, e.rx_label, e.name_before, e.name_after, e.ok])).toEqual([[PC, "machine", "always", "only on a problem", true]]);
    await page.goto("/#changes");
    await expect(page.getByTestId("dev-link").filter({ hasText: PC }).first()).toHaveAttribute("href", `#map/machine/${PC}`);
  } finally {
    await page.request.post("/api/map-show", { data: { device: KEY, show: "always" } });
    await page.unroute("**/api/services");
  }
  expect(msgs).toEqual([]);
});
