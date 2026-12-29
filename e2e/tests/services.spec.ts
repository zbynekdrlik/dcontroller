import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { test, expect, type ConsoleMessage, type Locator, type Page } from "@playwright/test";
import { INTERCOM, NOSETTINGS, SERVICE, VDISPLAY, VIDEO, nav, pointAt, root, scrollTo } from "../env";

// A rig service on the Map (#197): its box on the Video view (#213: a
// service that is no intercom is the Video view's), under its host's box
// where the view has it, coloured only for trouble by its own health; its
// panel shows the status and a settings form drawn from its schema; a save
// is confirmed, read back and logged; a refused save (400 a field, 412
// stale) shows the service's own words. The service is the suite's test
// double (`global-setup.ts` `startService`).
const ID = SERVICE.at;

// A real click on a Map line, on the line itself (its middle): a leg has no
// label (#206), and a curve's box has its centre off the curve.
async function clickLine(page: Page, line: Locator) {
  await scrollTo(line);
  const at = await line.locator("path.hit").evaluate((p) => {
    const path = p as SVGPathElement;
    const pt = path.getPointAtLength(path.getTotalLength() / 2);
    const m = path.getScreenCTM()!;
    return { x: pt.x * m.a + pt.y * m.c + m.e, y: pt.x * m.b + pt.y * m.d + m.f };
  });
  await page.mouse.click(at.x, at.y);
}
const svc = (path: string, init?: RequestInit) => fetch(`http://${SERVICE.at}${path}`, init);

test("a rig service is seen, set up and logged from the Map", async ({ page }) => {
  test.setTimeout(270_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await svc("/_test/reset", { method: "POST" });
  try {
    // The reader's first ask can come before the double listens: wait for
    // its answer.
    const state = async () =>
      ((await (await page.request.get("/api/services")).json()) as any[]).find((s) => s.id === ID)?.health ?? null;
    await expect.poll(state, { timeout: 30_000, intervals: [1_000] }).toBe("warn");

    await page.goto("/#map");
    const node = page.locator(`svg.map g.node.service[data-service="${ID}"]`);
    // Not on the Audio view (#213): a service that is no intercom is on
    // the Video one.
    await expect(page.locator(`svg.map g.node[data-node="${SERVICE.device}"]`)).toBeVisible({ timeout: 30_000 });
    await expect(node).toHaveCount(0);
    await page.getByTestId("map-layer-video").click();
    // Coloured by its own health once that has lasted a minute (#345),
    // named by the app it says it is.
    await expect(node).toHaveClass(/\bwarn\b/, { timeout: 90_000 });
    await expect(node).toContainText("e2e-display 1.2.3");
    await expect(node).toContainText("NDI source not found: CAM 1");
    // Its host (the test device on the same address) has no line on the
    // Video view: it stands alone there; on the Intercom view, where the
    // test device ends a leg, it stands under it.
    const host = page.locator(`svg.map g.node[data-node="${SERVICE.device}"]`);
    await expect(host).toHaveCount(0);
    await expect(node).toHaveAttribute("data-drag", ID);
    await page.getByTestId("map-layer-intercom").click();
    const at = async () => {
      const [a, b] = [await host.locator("rect").boundingBox(), await node.locator("rect").boundingBox()];
      return a && b ? Math.abs(a.x - b.x) < 1 && b.y > a.y : null;
    };
    await expect.poll(at, { timeout: 10_000 }).toBe(true);
    await expect(node).toHaveAttribute("data-drag", SERVICE.device);
    await page.getByTestId("map-layer-video").click();

    await node.click();
    await expect(page).toHaveURL(/#map\/service\//);
    await expect(node).toHaveClass(/\bsel\b/);
    // The panel under the map (#213: one layout): status, then settings.
    const panel = page.getByTestId("map-detail");
    // Its health is the panel's state, its app the panel's words (#213).
    await expect(panel.getByTestId("map-state")).toHaveText("warn");
    await expect(panel.getByTestId("map-what")).toContainText("e2e-display 1.2.3");
    await expect(panel.getByTestId("svc-problems")).toContainText("NDI source not found: CAM 1");
    // Its own fields by their key's words (#213).
    await expect(panel.getByTestId("svc-status")).toContainText("ndi connected");

    // The form from the schema: a picker from the sources, a number, a box.
    const field = (path: string) => panel.locator(`[data-testid="svc-input"][data-path="${path}"]`);
    await expect(field("ndi.source")).toHaveValue("CAM 1", { timeout: 15_000 });
    await expect(field("ndi.source").locator("option")).toHaveText(["none", "CAM 1", "CAM 2"]);
    await expect(field("output.mode")).toHaveValue("1920x1080@50");
    await expect(field("volume_db")).toHaveValue("-6");
    await expect(field("mute")).not.toBeChecked();

    // While the service says a trouble, settings nobody changed go as they
    // are too (#434): a damaged file of its own is healed by a save.
    await panel.getByTestId("svc-save").click();
    await expect(page.getByTestId("svc-change")).toHaveText(["no field changed, all are sent again"]);
    await page.getByTestId("svc-confirm-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText("saved and read back: 0 fields changed");
    await expect(page.getByTestId("svc-confirm")).toHaveCount(0);

    // A value past its schema's range is refused in the form, naming it.
    await field("volume_db").fill("20");
    await field("volume_db").blur();
    await expect(panel.getByTestId("svc-field-error")).toHaveText("Volume: at most 12");
    await panel.getByTestId("svc-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText("Volume: at most 12");
    await expect(page.getByTestId("svc-confirm")).toHaveCount(0);
    await field("volume_db").fill("-6");
    await field("volume_db").blur();
    await expect(panel.getByTestId("svc-field-error")).toHaveCount(0);

    // A value only the service refuses: its 400 in its own words, nothing saved.
    await field("output.mode").selectOption("1280x720@50");
    await panel.getByTestId("svc-save").click();
    await expect(page.getByTestId("svc-change")).toHaveText(["Output › Mode: 1920x1080@50 → 1280x720@50"]);
    await page.getByTestId("svc-confirm-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText(
      "refused by the service: HTTP 400: output.mode 1280x720@50 is not offered by this display",
    );
    expect((await (await svc("/api/config")).json()).output.mode).toBe("1920x1080@50");
    await field("output.mode").selectOption("1920x1080@50");

    // Two fields changed, confirmed in a dialog that lists them.
    await field("volume_db").fill("-3");
    await field("volume_db").blur();
    await field("ndi.source").selectOption("CAM 2");
    await panel.getByTestId("svc-save").click();
    await expect(page.getByTestId("svc-change")).toHaveText(["NDI › Source: CAM 1 → CAM 2", "Volume: -6 → -3"]);
    await page.getByTestId("svc-confirm-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText("saved and read back: 2 fields changed");
    await expect(page.getByTestId("svc-confirm")).toHaveCount(0);
    // Read back into the form, and really in the service.
    await expect(field("ndi.source")).toHaveValue("CAM 2");
    await expect(field("volume_db")).toHaveValue("-3");
    const now = await (await svc("/api/config")).json();
    expect([now.ndi.source, now.volume_db]).toEqual(["CAM 2", -3]);
    // Its source found, the service says ok: no trouble colour (#213).
    await expect(node).not.toHaveClass(/\b(warn|bad)\b/, { timeout: 30_000 });
    await expect(panel.getByTestId("map-state")).toHaveText("ok");

    // With nothing wrong there is nothing to send again.
    await panel.getByTestId("svc-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText("nothing changed");
    await expect(page.getByTestId("svc-confirm")).toHaveCount(0);

    // Another client saved meanwhile: the stale save is refused (412).
    await svc("/_test/touch", { method: "POST" });
    await field("mute").check();
    await panel.getByTestId("svc-save").click();
    await expect(page.getByTestId("svc-change")).toHaveText(["Mute: false → true"]);
    await page.getByTestId("svc-confirm-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText(
      "refused by the service: HTTP 412: config changed since it was read; read it again",
    );
    expect((await (await svc("/api/config")).json()).mute).toBe(false);
    // Read again: the edit is dropped, what the service holds shows.
    await panel.getByTestId("svc-reload").click();
    await expect(field("mute")).not.toBeChecked();
    await expect(field("ndi.source")).toHaveValue("CAM 2");

    // Every save is logged: who, the fields before, asked and after.
    await nav(page, "changes");
    // This service's rows (#213: model.spec saves the intercom's too).
    const rows = page.locator('[data-testid="change-row"][data-kind="service"]').filter({ hasText: `@ ${ID}` });
    // The save made here (#252: scene-settings.spec saves its volume alone).
    const saved = rows.filter({ hasText: "saved and read back" }).filter({ hasText: "ndi.source" });
    await expect(saved).toHaveCount(1);
    await expect(saved).toContainText(`e2e-display settings @ ${ID}`);
    await expect(saved.locator("td").nth(3)).toHaveText("ndi.source: CAM 1 · volume_db: -6");
    await expect(saved.locator("td").nth(4)).toHaveText("ndi.source: CAM 2 · volume_db: -3");
    await expect(saved.locator("td").nth(5)).toHaveText("ndi.source: CAM 2 · volume_db: -3");
    await expect(rows.filter({ hasText: "HTTP 412" })).toHaveCount(1);
    await expect(rows.filter({ hasText: "HTTP 400" })).toHaveCount(1);
  } finally {
    await svc("/_test/reset", { method: "POST" });
  }
  expect(msgs).toEqual([]);
});

// A service's legs on the Map (#198): the intercom hub's `links`, each an
// edge from its box to what the leg reaches (a Dante device, another
// service, a video node, else a small box of its own), coloured by the
// leg's own health, an arrow per way, its kind, values and problems on
// hover; the Intercom view shows only that. Owner 7.12.2026 (#206): no
// transport line styles or tags, so every leg is drawn in one style and
// carries no label. The hub is the suite's test double (`global-setup.ts`
// `startIntercom`).
test("an intercom's legs are drawn on the Map and its view shows only them", async ({ page }) => {
  test.setTimeout(180_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const hub = (path: string) => fetch(`http://${INTERCOM.at}${path}`, { method: "POST" });
  await hub("/_test/reset");
  try {
    const legs = async () =>
      ((await (await page.request.get("/api/services")).json()) as any[]).find((s) => s.id === INTERCOM.at)?.status?.links?.length ?? 0;
    await expect.poll(legs, { timeout: 30_000, intervals: [1_000] }).toBe(4);

    await page.goto("/#map");
    const map = page.getByTestId("map");
    const box = map.locator(`g.node.service[data-service="${INTERCOM.at}"]`);
    // The Audio view has none of it (#213): no hub, no leg.
    await expect(page.getByTestId("map-layer-audio")).toHaveAttribute("aria-pressed", "true");
    await expect(map.locator(`g.node[data-node="${SERVICE.device}"]`)).toBeVisible({ timeout: 30_000 });
    await expect(box).toHaveCount(0);
    await expect(map.locator("g.edge.leg")).toHaveCount(0);
    await expect(map.locator("g.node.leg")).toHaveCount(0);

    await page.getByTestId("map-layer-intercom").click();
    await expect(box).toContainText("intercom 0.4.0", { timeout: 30_000 });
    await expect(page.getByTestId("map-layer-intercom")).toHaveAttribute("aria-pressed", "true");
    // Only the intercom: its legs, the boxes they reach; no Dante line.
    await expect(map.locator("g.edge.leg")).toHaveCount(4, { timeout: 30_000 });
    await expect(map.locator("g.edge:not(.leg)")).toHaveCount(0);
    await expect(map.locator("g.node.asio")).toHaveCount(0);
    // The boxes no leg reaches are gone: the test device, the hub, the
    // display service, the camera and the phone stay.
    await expect(map.locator("g.node")).toHaveCount(5);
    await expect(page.getByTestId("map-legend-intercom")).toBeVisible();
    const edge = (id: string) => map.locator(`g.edge[data-edge="#map/leg/${encodeURIComponent(INTERCOM.at)}/${id}"]`);
    // Each leg ends at what the map knows by its `to`.
    await expect(edge("desk")).toHaveAttribute("data-to", SERVICE.device);
    await expect(edge("screen")).toHaveAttribute("data-to", SERVICE.at);
    await expect(edge("cam")).toHaveAttribute("data-to", VIDEO.cam);
    await expect(edge("phone")).toHaveAttribute("data-to", INTERCOM.phone);
    await expect(map.locator(`g.node.leg[data-node="${INTERCOM.phone}"]`)).toHaveCount(1);
    await expect(map.locator(`g.node.service[data-service="${SERVICE.at}"]`)).toHaveCount(1);
    // One style for every kind (#206): no class of its kind, one dash
    // pattern for all four (dante, hdmi, vban, webrtc); a leg carries its
    // latency when the hub names it (#213), while it is pointed at (#345),
    // none when it does not.
    const legLines = map.locator("g.edge.leg");
    expect((await legLines.evaluateAll((es) => es.map((e) => e.getAttribute("data-kind")))).sort()).toEqual(["dante", "hdmi", "vban", "webrtc"]);
    expect(await legLines.evaluateAll((es) => es.filter((e) => /\bleg-/.test(e.getAttribute("class") ?? "")).length)).toBe(0);
    const dashes = () => map.locator("g.edge.leg path.line").evaluateAll((es) => [...new Set(es.map((e) => getComputedStyle(e).strokeDasharray))]);
    expect(await dashes()).toEqual(["none"]);
    await expect(map.locator("g.lbl")).toHaveCount(0);
    for (const [id, says] of [["cam", "12 ms"], ["phone", "40.5 ms"]]) {
      await pointAt(page, edge(id));
      await expect(map.locator("g.lbl")).toHaveCount(1);
      await expect(map.locator(`[data-testid="map-label"][data-edge="#map/leg/${encodeURIComponent(INTERCOM.at)}/${id}"] text`)).toHaveText(says);
    }
    await pointAt(page, edge("desk"));
    await expect(map.locator("g.lbl")).toHaveCount(0);
    await expect(page.getByTestId("map-legend-intercom")).toHaveAttribute(
      "title",
      "Point at a line: its kind, values and problems. Click a line or a box: its panel.",
    );
    // An arrow per way, coloured by the leg's own health.
    await expect(edge("phone")).toHaveAttribute("data-direction", "up");
    await expect(edge("desk")).toHaveAttribute("data-direction", "both");
    await expect(edge("screen")).toHaveAttribute("data-direction", "down");
    const line = (id: string) => edge(id).locator("path.line");
    // A good leg's arrow has its line's shade (#345: its way, its sender).
    const start = /^url\(#map-arrow-start-[rl]\d\)$/;
    const end = /^url\(#map-arrow-[rl]\d\)$/;
    await expect(line("phone")).toHaveAttribute("marker-start", start);
    expect(await line("phone").getAttribute("marker-end")).toBeNull();
    await expect(line("screen")).toHaveAttribute("marker-end", end);
    expect(await line("screen").getAttribute("marker-start")).toBeNull();
    await expect(line("desk")).toHaveAttribute("marker-start", start);
    await expect(line("desk")).toHaveAttribute("marker-end", end);
    await expect(edge("phone")).toHaveAttribute("data-state", "ok");
    const colour = (id: string) => line(id).evaluate((el) => getComputedStyle(el).stroke);
    const ok = { phone: await colour("phone"), desk: await colour("desk") };
    // The hover: the leg's kind first, then its values.
    const title = (id: string) => edge(id).locator("path.hit title");
    await expect(title("phone")).toHaveText("webrtc\nopus 32 kbit/s · 40 ms");
    await expect(title("desk")).toHaveText("dante\n48 kHz · RX 4 / TX 0");
    // The Links table (#206): a leg's row has no figure of its own (a
    // dash), its hover is the line's, the kind first.
    await nav(page, "map-tables");
    const legRow = page.getByTestId("map-links").locator(`[data-testid="map-dev-row"][data-edge="#map/leg/${encodeURIComponent(INTERCOM.at)}/phone"]`);
    await expect(legRow).toHaveAttribute("title", "webrtc\nopus 32 kbit/s · 40 ms");
    await expect(legRow.locator("td").nth(2)).toHaveText("40.5 ms");
    const deskRow = page.getByTestId("map-links").locator(`[data-testid="map-dev-row"][data-edge="#map/leg/${encodeURIComponent(INTERCOM.at)}/desk"]`);
    await expect(deskRow.locator("td").nth(2)).toHaveText("–");
    await nav(page, "map");
    await expect(edge("phone")).toBeVisible();

    // The hub says one leg went bad: that line turns red, the others stay.
    await hub("/_test/link?id=phone&health=bad");
    await expect(edge("phone")).toHaveAttribute("data-state", "bad", { timeout: 30_000 });
    await expect(edge("phone")).toHaveClass(/\bbad\b/);
    await expect(edge("desk")).toHaveAttribute("data-state", "ok");
    await expect(line("phone")).toHaveAttribute("marker-start", "url(#map-arrow-start-bad)");
    expect(await colour("phone")).not.toBe(ok.phone);
    expect(await colour("desk")).toBe(ok.desk);
    await expect(title("phone")).toHaveText("webrtc\nopus 32 kbit/s · 40 ms\nno packets for 4 s");
    // A leg in trouble: its colour says it, and its label says why in the
    // hub's own words (owner 16.12.2026), one style.
    await page.mouse.move(2, 2);
    await expect(map.locator("g.lbl")).toHaveCount(1);
    await expect(map.locator(`[data-testid="map-label"][data-edge="#map/leg/${encodeURIComponent(INTERCOM.at)}/phone"]`)).toContainText("no packets for 4 s");
    // What it reaches in a box of its own is down with it and says why.
    const phoneBox = map.locator(`g.node.leg[data-node="${INTERCOM.phone}"]`);
    await expect(phoneBox).toHaveClass(/\bbad\b/);
    await expect(phoneBox.getByTestId("map-node-leg-down")).toHaveText("no packets for 4 s");
    expect(await dashes()).toEqual(["none"]);
    // The hub's own box is its own word: no trouble colour.
    await expect(box).not.toHaveClass(/\b(warn|bad)\b/);

    // Choosing the leg opens the leg's own panel (#213): its row, its
    // figures, the way to its service; never its service's settings.
    await clickLine(page, edge("phone"));
    await expect(page).toHaveURL(/#map\/leg\//);
    const detail = page.getByTestId("map-detail");
    const row = detail.locator('[data-testid="svc-leg"][data-leg="phone"]');
    await expect(row).toHaveClass(/\bsel\b/);
    await expect(row).toHaveAttribute("data-state", "bad");
    await expect(row).toContainText("no packets for 4 s");
    await expect(detail.getByTestId("svc-leg")).toHaveCount(1);
    await expect(detail.getByTestId("svc-form")).toHaveCount(0);
    // Its state says why, in the hub's words (owner 16.12.2026).
    await expect(detail.getByTestId("map-state")).toHaveText("no packets for 4 s");
    await expect(edge("phone")).toHaveClass(/\bsel\b/);
    // Its service's panel: every leg, the hub's own fields and settings.
    await detail.getByTestId("map-act-service").click();
    await expect(page).toHaveURL(new RegExp(`#map/service/${encodeURIComponent(INTERCOM.at)}$`));
    const panel = page.getByTestId("svc-panel");
    await expect(panel).toHaveAttribute("data-service", INTERCOM.at);
    await expect(detail.getByTestId("map-what")).toContainText("intercom 0.4.0");
    await expect(panel.getByTestId("svc-leg")).toHaveCount(4);
    // `links` is the contract's: not again among the hub's own fields.
    await expect(panel.getByTestId("svc-status")).toContainText("clients");
    await expect(panel.getByTestId("svc-status")).not.toContainText("links");
    await expect(detail.getByTestId("svc-form")).toBeVisible({ timeout: 15_000 });
    // A row chooses its leg (its table under "Details", #221); the leg's
    // own box chooses its leg.
    await detail.getByTestId("map-details-open").click();
    await panel.locator('[data-testid="svc-leg"][data-leg="desk"] a').click();
    await expect(detail.locator('[data-testid="svc-leg"][data-leg="desk"]')).toHaveClass(/\bsel\b/);
    await expect(edge("desk")).toHaveClass(/\bsel\b/);
    await map.locator(`g.node.leg[data-node="${INTERCOM.phone}"]`).click();
    await expect(detail.locator('[data-testid="svc-leg"][data-leg="phone"]')).toHaveClass(/\bsel\b/);

    // A leg's own box moves the box it stands under (#213): here its hub's
    // host, the test device.
    await expect(map.locator(`g.node.leg[data-node="${INTERCOM.phone}"]`)).toHaveAttribute("data-drag", SERVICE.device);

    // Back to Audio: the legs go, the chosen leg is let go.
    await page.getByTestId("map-layer-audio").click();
    await expect(map.locator("g.edge.leg")).toHaveCount(0);
    await expect(page).not.toHaveURL(/#map\/leg\//);
    // A link to a leg opens the Intercom view by itself.
    await page.goto(`/#map/leg/${encodeURIComponent(INTERCOM.at)}/screen`);
    await expect(page.getByTestId("map-layer-intercom")).toHaveAttribute("aria-pressed", "true", { timeout: 30_000 });
    await expect(page.locator('[data-testid="svc-leg"][data-leg="screen"]')).toHaveClass(/\bsel\b/, { timeout: 30_000 });
    await expect(edge("screen")).toHaveClass(/\bsel\b/);
  } finally {
    await hub("/_test/reset");
  }
  expect(msgs).toEqual([]);
});

// A leg not in use (#345, 24.12.2026: the hub at SNV showed four
// cameras of the other venue as green rows): its service says `state: off`.
// What the Map has no box for gets none; to a box it has the line is grey
// with no label; its panel and its service's say off, nothing to open there.
test("a leg not in use is no green row on the Map, and its service's panel says off", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const hub = (path: string) => fetch(`http://${INTERCOM.at}${path}`, { method: "POST" });
  await hub("/_test/reset");
  try {
    await page.goto("/#map");
    const map = page.getByTestId("map");
    await page.getByTestId("map-layer-intercom").click();
    const edge = (id: string) => map.locator(`g.edge[data-edge="#map/leg/${encodeURIComponent(INTERCOM.at)}/${id}"]`);
    const label = (id: string) => map.locator(`[data-testid="map-label"][data-edge="#map/leg/${encodeURIComponent(INTERCOM.at)}/${id}"]`);
    await expect(map.locator(`g.node.leg[data-node="${INTERCOM.phone}"]`)).toHaveCount(1, { timeout: 30_000 });
    await pointAt(page, edge("cam"));
    await expect(label("cam")).toContainText("12 ms", { timeout: 30_000 });

    await hub("/_test/link?id=phone&health=ok&state=off");
    await hub("/_test/link?id=cam&health=ok&state=off");
    await expect(map.locator(`g.node.leg[data-node="${INTERCOM.phone}"]`)).toHaveCount(0, { timeout: 30_000 });
    await expect(edge("phone")).toHaveCount(0);
    await expect(edge("cam")).toHaveAttribute("data-state", "unknown", { timeout: 30_000 });
    await expect(label("cam")).toHaveCount(0);
    await expect(edge("desk")).toHaveAttribute("data-state", "ok");

    await page.goto(`/#map/service/${encodeURIComponent(INTERCOM.at)}`);
    const detail = page.getByTestId("map-detail");
    await expect(detail.getByTestId("map-what")).toContainText("intercom 0.4.0", { timeout: 30_000 });
    await detail.getByTestId("map-details-open").click();
    const row = (id: string) => detail.locator(`[data-testid="svc-leg"][data-leg="${id}"]`);
    for (const id of ["phone", "cam"]) {
      await expect(row(id)).toHaveAttribute("data-state", "off");
      await expect(row(id).locator(".chip")).toHaveText("off");
      expect(await row(id).getByTestId("svc-leg-open").getAttribute("href")).toBeNull();
    }
    await expect(row("desk")).toHaveAttribute("data-state", "ok");

    // Its own panel, by its line.
    await clickLine(page, edge("cam"));
    await expect(page).toHaveURL(/#map\/leg\/.*\/cam$/);
    await expect(detail.getByTestId("map-fig-health")).toContainText("off");
    await expect(detail.getByTestId("map-state")).toHaveText("off");
  } finally {
    await hub("/_test/reset");
  }
  expect(msgs).toEqual([]);
});

// vdisplay's screens (#227, config v2 since vstack v0.1.42): its schema
// lists the box's HDMI connectors as a map of screens, so the Settings part
// is one table, a row per connector, a column per field and each object
// inside a screen named once above its columns. A screen's mode lists
// within its own card and connector; a card change resets only that
// screen's mode. A port with no screen in the config reads empty, and a
// change there fills its whole screen from the schema's defaults first.
// The save sends the whole config back with its format (`version: 2`),
// confirmed field by field. Every request says it is mcontrol. The
// double is `global-setup.ts` `startVdisplay`.
test("vdisplay's screens are a row per connector, picked within their own card and port, and saved whole", async ({ page }) => {
  test.setTimeout(180_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  // The spec's own reads say who they are, so they are told apart.
  const vd = (path: string, init?: RequestInit) =>
    fetch(`http://${VDISPLAY.at}${path}`, { ...init, headers: { "user-agent": "e2e-spec" } });
  await vd("/_test/reset", { method: "POST" });
  try {
    const state = async () =>
      ((await (await page.request.get("/api/services")).json()) as any[]).find((s) => s.id === VDISPLAY.at)?.health ?? null;
    await expect.poll(state, { timeout: 30_000, intervals: [1_000] }).toBe("ok");

    await page.goto("/#map");
    await page.getByTestId("map-layer-video").click();
    const node = page.locator(`svg.map g.node.service[data-service="${VDISPLAY.at}"]`);
    await expect(node).toContainText("vdisplay 0.1.46", { timeout: 30_000 });
    await node.click();
    await expect(page.getByTestId("svc-panel")).toHaveAttribute("data-service", VDISPLAY.at);
    const panel = page.getByTestId("map-detail");
    const form = panel.getByTestId("svc-form");
    const field = (screen: string, path: string) => panel.locator(`[data-testid="svc-input"][data-path="screens.${screen}.${path}"]`);
    const opts = (screen: string, path: string) => field(screen, path).locator("option");

    // One table, a row per connector by its name; the objects inside a
    // screen named once above their columns; no section per port.
    const table = form.getByTestId("svc-table");
    await expect(table).toHaveCount(1, { timeout: 15_000 });
    await expect(form.getByTestId("svc-section-head")).toHaveText(["Screens"]);
    await expect(table.locator("tbody th[scope=row]")).toHaveText(["HDMI-A-1", "HDMI-A-2", "HDMI-A-3"]);
    await expect(table.getByTestId("svc-table-group")).toHaveText(["Sound", "HDMI output", "Picture"]);
    await expect(table.locator("thead tr").last().locator("th")).toContainText(["On", "Graphics card", "Mode", "NDI stream", "NDI source"]);
    // Twelve columns never widen the page: the table scrolls in its own
    // wrap, inside the panel, at a desk and on a phone.
    for (const width of [1280, 420]) {
      await page.setViewportSize({ width, height: 800 });
      await expect(field("HDMI-A-3", "video.ndi_source")).toBeAttached();
      const sizes = await table.evaluate((t) => {
        const wrap = t.closest(".table-wrap") as HTMLElement;
        const panel = t.closest('[data-testid="map-detail"]') as HTMLElement;
        const doc = document.scrollingElement as HTMLElement;
        return { page: doc.scrollWidth - doc.clientWidth, wrap: wrap.getBoundingClientRect().right - panel.getBoundingClientRect().right };
      });
      expect(sizes.page, `${width} px`).toBeLessThanOrEqual(1);
      expect(sizes.wrap, `${width} px`).toBeLessThanOrEqual(1);
    }
    await page.setViewportSize({ width: 1280, height: 800 });
    // The config format (`version`, `const: 2`) is the config's own, no input.
    await expect(panel.locator('[data-testid="svc-input"][data-path="version"]')).toHaveCount(0);
    await expect(form).not.toContainText("Config format");

    // HDMI-A-1: on, the fleet default source; HDMI-A-2: off, its source.
    await expect(field("HDMI-A-1", "enabled")).toBeChecked();
    await expect(field("HDMI-A-1", "video.ndi_source")).toHaveValue("");
    await expect(opts("HDMI-A-1", "video.ndi_source")).toHaveText(["default", "CAM-A (Arena - BG)", "CAM-A (Arena - TXT)"]);
    await expect(field("HDMI-A-2", "enabled")).not.toBeChecked();
    await expect(field("HDMI-A-2", "video.ndi_source")).toHaveValue("CAM-A (Arena - TXT)");
    // HDMI-A-3 has no screen: its row reads empty, never a card or mode it lacks.
    await expect(table.getByRole("rowheader", { name: "HDMI-A-3", exact: true })).toHaveClass(/absent/);
    // Its On reads neither on nor off: no screen says either (an `auto`
    // screen may drive that port).
    await expect(field("HDMI-A-3", "enabled")).not.toBeChecked();
    await expect(field("HDMI-A-3", "enabled")).toHaveJSProperty("indeterminate", true);
    await expect(field("HDMI-A-2", "enabled")).toHaveJSProperty("indeterminate", false);
    await expect(field("HDMI-A-3", "output.card")).toHaveValue("");
    await expect(opts("HDMI-A-3", "output.card")).toHaveText(["none", "auto", "/dev/dri/card0", "/dev/dri/card1"]);

    // A screen's modes are its own connector's, on its own card.
    await expect(opts("HDMI-A-1", "output.mode")).toHaveText(["auto", "1920x1080@60", "1920x1080@50", "1280x720@60", "1280x720@50"]);
    await expect(opts("HDMI-A-2", "output.mode")).toHaveText(["auto", "3840x2160@30", "1920x1080@50"]);
    // The operator picks auto once by hand, then a mode: its option's own
    // pick state no longer follows its attribute.
    await field("HDMI-A-1", "output.mode").selectOption("1280x720@60");
    await field("HDMI-A-1", "output.mode").selectOption("auto");
    await field("HDMI-A-1", "output.mode").selectOption("1920x1080@50");
    await field("HDMI-A-2", "output.mode").selectOption("1920x1080@50");
    // card1's HDMI-A-1 has no 1920x1080@50: only its mode goes back to
    // auto, and the page shows auto again among card1's modes.
    await field("HDMI-A-1", "output.card").selectOption("/dev/dri/card1");
    await expect(field("HDMI-A-1", "output.mode")).toHaveValue("auto");
    await expect(field("HDMI-A-1", "output.mode").locator("option:checked")).toHaveText("auto");
    await expect(opts("HDMI-A-1", "output.mode")).toHaveText(["auto", "1920x1080@60", "1280x720@50"]);
    await expect(field("HDMI-A-2", "output.mode")).toHaveValue("1920x1080@50");
    await field("HDMI-A-1", "output.card").selectOption("/dev/dri/card0");
    await field("HDMI-A-1", "output.mode").selectOption("1920x1080@50");
    await field("HDMI-A-2", "output.mode").selectOption("auto");
    await field("HDMI-A-2", "enabled").check();

    // A click on HDMI-A-3's half-set On makes its screen, on; "Read again"
    // drops it and the row reads empty again (the edits above go too).
    await field("HDMI-A-3", "enabled").click();
    await expect(field("HDMI-A-3", "enabled")).toBeChecked();
    await expect(field("HDMI-A-3", "enabled")).toHaveJSProperty("indeterminate", false);
    await expect(field("HDMI-A-3", "output.card")).toHaveValue("auto");
    await expect(table.getByRole("rowheader", { name: "HDMI-A-3", exact: true })).not.toHaveClass(/absent/);
    await panel.getByTestId("svc-reload").click();
    await expect(field("HDMI-A-3", "enabled")).toHaveJSProperty("indeterminate", true);
    await expect(field("HDMI-A-3", "enabled")).not.toBeChecked();
    await expect(field("HDMI-A-3", "output.card")).toHaveValue("");
    await expect(table.getByRole("rowheader", { name: "HDMI-A-3", exact: true })).toHaveClass(/absent/);
    await expect(field("HDMI-A-2", "enabled")).not.toBeChecked();
    await expect(field("HDMI-A-1", "output.card")).toHaveValue("auto");
    await field("HDMI-A-1", "output.card").selectOption("/dev/dri/card0");
    await field("HDMI-A-1", "output.mode").selectOption("1920x1080@50");
    await field("HDMI-A-2", "enabled").check();

    // A source for HDMI-A-3: its whole screen comes from the schema first.
    await field("HDMI-A-3", "video.ndi_source").selectOption("CAM-A (Arena - BG)");
    await expect(field("HDMI-A-3", "enabled")).toBeChecked();
    await expect(field("HDMI-A-3", "enabled")).toHaveJSProperty("indeterminate", false);
    await expect(field("HDMI-A-3", "output.card")).toHaveValue("auto");
    await expect(field("HDMI-A-3", "output.mode")).toHaveValue("auto");
    await expect(field("HDMI-A-3", "audio.pcm")).toHaveValue("default");
    await expect(field("HDMI-A-3", "audio.latency_ms")).toHaveValue("60");
    await expect(table.getByRole("rowheader", { name: "HDMI-A-3", exact: true })).not.toHaveClass(/absent/);

    await panel.getByTestId("svc-save").click();
    await expect(page.getByTestId("svc-change")).toHaveText([
      "Screens › HDMI-A-1 › HDMI output › Graphics card: auto → /dev/dri/card0",
      "Screens › HDMI-A-1 › HDMI output › Mode: auto → 1920x1080@50",
      "Screens › HDMI-A-2 › On: false → true",
      "Screens › HDMI-A-3 › Sound › Gain: none → 0.0",
      "Screens › HDMI-A-3 › Sound › Device buffer: none → 60",
      "Screens › HDMI-A-3 › Sound › Limiter ceiling: none → -1.0",
      "Screens › HDMI-A-3 › Sound › Sound device: none → default",
      "Screens › HDMI-A-3 › Sound › Sound source: none → ndi",
      "Screens › HDMI-A-3 › Sound › Sound and picture: none → lowest_latency",
      "Screens › HDMI-A-3 › On: none → true",
      "Screens › HDMI-A-3 › HDMI output › Graphics card: none → auto",
      "Screens › HDMI-A-3 › HDMI output › Mode: none → auto",
      "Screens › HDMI-A-3 › Picture › NDI stream: none → full",
      "Screens › HDMI-A-3 › Picture › NDI source: none → CAM-A (Arena - BG)",
    ]);
    await page.getByTestId("svc-confirm-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText("saved and read back: 14 fields changed");
    // Really in the service: the whole v2 config, the new screen whole.
    const saved = await (await vd("/api/config")).json();
    expect(saved.version).toBe(2);
    expect(Object.keys(saved.screens)).toEqual(["HDMI-A-1", "HDMI-A-2", "HDMI-A-3"]);
    expect(saved.screens["HDMI-A-1"].output).toEqual({ card: "/dev/dri/card0", mode: "1920x1080@50" });
    expect(saved.screens["HDMI-A-2"].enabled).toBe(true);
    expect(saved.screens["HDMI-A-3"]).toEqual({
      audio: { gain_db: 0.0, latency_ms: 60, limiter_ceiling_dbfs: -1.0, pcm: "default", source: "ndi", sync: "lowest_latency" },
      enabled: true,
      output: { card: "auto", mode: "auto" },
      video: { bandwidth: "full", ndi_source: "CAM-A (Arena - BG)" },
    });
    // Read again: the saved values, with their lists.
    await panel.getByTestId("svc-reload").click();
    await expect(field("HDMI-A-1", "output.mode")).toHaveValue("1920x1080@50");
    await expect(field("HDMI-A-3", "video.ndi_source")).toHaveValue("CAM-A (Arena - BG)");
    await expect(opts("HDMI-A-3", "output.card")).toHaveText(["auto", "/dev/dri/card0", "/dev/dri/card1"]);

    // Every request named mcontrol and its version, the save too.
    const asked = async () => ((await (await vd("/_test/agents")).json()) as string[]).filter((a) => !a.endsWith(" e2e-spec"));
    // The reader's status ask comes every 2 s.
    await expect.poll(async () => (await asked()).some((a) => a.startsWith("GET /api/status ")), { timeout: 10_000 }).toBe(true);
    const agents = await asked();
    expect(agents.some((a) => a.startsWith("PUT /api/config "))).toBe(true);
    for (const a of agents) expect(a).toMatch(/ mcontrol\/\d+\.\d+\.\d+$/);
  } finally {
    await vd("/_test/reset", { method: "POST" });
  }
  expect(msgs).toEqual([]);
});

// vdisplay v0.1.46 (#267, vstack#76; owner 15.12.2026: no Dante inside
// vdisplay): its schema keeps the retired `audio.dante_channel` only as a
// `readOnly`, `deprecated` null, and its sound source is ndi or off. The
// Settings part shows no Dante anywhere. The sound turned off on a screen
// it has and on a port with no screen yet is saved, read back and logged,
// and the body the page sent names no Dante: a new screen is vdisplay's
// own new one, never the retired key (the double keeps each PUT body as
// sent, `GET /_test/puts`).
test("vdisplay v0.1.46's settings show no Dante, and a save sends none", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const vd = (path: string, init?: RequestInit) =>
    fetch(`http://${VDISPLAY.at}${path}`, { ...init, headers: { "user-agent": "e2e-spec" } });
  await vd("/_test/reset", { method: "POST" });
  try {
    const service = async () => ((await (await page.request.get("/api/services")).json()) as any[]).find((s) => s.id === VDISPLAY.at);
    // The reader's status after the reset: v0.1.46, its config with no Dante.
    await expect.poll(async () => {
      const st = (await service())?.status;
      return st?.version === "0.1.46" && st.config?.screens?.["HDMI-A-3"] === undefined;
    }, { timeout: 30_000, intervals: [1_000] }).toBe(true);
    await page.goto(`/#map/service/${encodeURIComponent(VDISPLAY.at)}`);
    const panel = page.getByTestId("map-detail");
    const form = panel.getByTestId("svc-form");
    const table = form.getByTestId("svc-table");
    const field = (screen: string, path: string) => panel.locator(`[data-testid="svc-input"][data-path="screens.${screen}.${path}"]`);
    const values = (screen: string, path: string) =>
      field(screen, path).locator("option").evaluateAll((os) => os.map((o) => (o as HTMLOptionElement).value));
    const screens = ["HDMI-A-1", "HDMI-A-2", "HDMI-A-3"];

    // No Dante column, no Dante input, no Dante word in the form; the
    // sound source is ndi or off on every port (HDMI-A-3's empty choice is
    // its missing screen).
    await expect(table.locator("tbody th[scope=row]")).toHaveText(screens, { timeout: 30_000 });
    await expect(table.getByTestId("svc-table-group")).toHaveText(["Sound", "HDMI output", "Picture"]);
    await expect(table.locator("thead")).toContainText("Sound source");
    await expect(form).not.toContainText(/dante/i);
    await expect(panel.locator('[data-testid="svc-input"][data-path*="dante"]')).toHaveCount(0);
    for (const s of screens) expect((await values(s, "audio.source")).filter((v) => v !== "")).toEqual(["ndi", "off"]);
    expect(await values("HDMI-A-3", "audio.source")).toEqual(["", "ndi", "off"]);

    // The sound off on HDMI-A-1 and on HDMI-A-3, whose whole screen comes
    // from the schema first.
    await field("HDMI-A-1", "audio.source").selectOption("off");
    await field("HDMI-A-3", "audio.source").selectOption("off");
    await expect(table.getByRole("rowheader", { name: "HDMI-A-3", exact: true })).not.toHaveClass(/absent/);
    await panel.getByTestId("svc-save").click();
    await expect(page.getByTestId("svc-change")).toHaveText([
      "Screens › HDMI-A-1 › Sound › Sound source: ndi → off",
      "Screens › HDMI-A-3 › Sound › Gain: none → 0.0",
      "Screens › HDMI-A-3 › Sound › Device buffer: none → 60",
      "Screens › HDMI-A-3 › Sound › Limiter ceiling: none → -1.0",
      "Screens › HDMI-A-3 › Sound › Sound device: none → default",
      "Screens › HDMI-A-3 › Sound › Sound source: none → off",
      "Screens › HDMI-A-3 › Sound › Sound and picture: none → lowest_latency",
      "Screens › HDMI-A-3 › On: none → true",
      "Screens › HDMI-A-3 › HDMI output › Graphics card: none → auto",
      "Screens › HDMI-A-3 › HDMI output › Mode: none → auto",
      "Screens › HDMI-A-3 › Picture › NDI stream: none → full",
    ]);
    await page.getByTestId("svc-confirm-save").click();
    await expect(panel.getByTestId("svc-note")).toHaveText("saved and read back: 11 fields changed");

    // What the page sent: one PUT, naming no Dante; the new screen is
    // vdisplay's own new one with its sound off.
    const puts = (await (await vd("/_test/puts")).json()) as string[];
    expect(puts).toHaveLength(1);
    expect(puts[0]).not.toMatch(/dante/i);
    const sent = JSON.parse(puts[0]);
    expect(sent.version).toBe(2);
    expect(sent.screens["HDMI-A-1"].audio.source).toBe("off");
    expect(sent.screens["HDMI-A-3"]).toEqual({
      audio: { gain_db: 0.0, latency_ms: 60, limiter_ceiling_dbfs: -1.0, pcm: "default", source: "off", sync: "lowest_latency" },
      enabled: true,
      output: { card: "auto", mode: "auto" },
      video: { bandwidth: "full", ndi_source: null },
    });
    // In the service, logged, and read again by the page.
    const saved = await (await vd("/api/config")).json();
    expect(saved.screens["HDMI-A-1"].audio.source).toBe("off");
    expect(saved.screens["HDMI-A-3"].audio.source).toBe("off");
    const logged = ((await (await page.request.get("/api/changes")).json()) as any[]).filter((e) => e.kind === "service" && e.rx_device === VDISPLAY.at);
    expect(logged[0].ok).toBe(true);
    expect(logged[0].name_asked).toContain("off");
    expect(logged[0].name_asked).not.toMatch(/dante/i);
    await panel.getByTestId("svc-reload").click();
    await expect(field("HDMI-A-1", "audio.source")).toHaveValue("off");
    await expect(field("HDMI-A-3", "audio.source")).toHaveValue("off");
    await expect(table.getByRole("rowheader", { name: "HDMI-A-3", exact: true })).not.toHaveClass(/absent/);
    await expect(form).not.toContainText(/dante/i);
  } finally {
    await vd("/_test/reset", { method: "POST" });
  }
  expect(msgs).toEqual([]);
});

// vdisplay v0.1.43's CPU cores (#241, vstack#51): a box-wide list of core
// numbers or none, from its schema (`["array", "null"]` of integers 0-1023,
// at least one, unique). Typed and shown as `0, 1`, never as JSON; what its
// schema refuses is refused by name before the save; the confirm and the
// log say it as numbers. The double runs on four cores: a core outside them
// is saved but not applied, and its status says so (health warn).
test("vdisplay's CPU cores are typed as numbers apart, refused by name, saved as a list and read in its status", async ({ page }) => {
  test.setTimeout(150_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const vd = (path: string, init?: RequestInit) =>
    fetch(`http://${VDISPLAY.at}${path}`, { ...init, headers: { "user-agent": "e2e-spec" } });
  await vd("/_test/reset", { method: "POST" });
  try {
    const service = async () => ((await (await page.request.get("/api/services")).json()) as any[]).find((s) => s.id === VDISPLAY.at);
    // The reader's status after the reset: its shape since v0.1.43, no error.
    await expect.poll(async () => {
      const st = (await service())?.status;
      return st && "cpus_error" in st ? st.cpus_error : "unread";
    }, { timeout: 30_000, intervals: [1_000] }).toBeNull();
    await page.goto(`/#map/service/${encodeURIComponent(VDISPLAY.at)}`);
    const panel = page.getByTestId("map-detail");
    const form = panel.getByTestId("svc-form");
    const cpus = panel.locator('[data-testid="svc-input"][data-path="cpus"]');
    const error = panel.getByTestId("svc-field-error");
    // The box's own field, by its title, before the screens' table; none
    // set (every core).
    await expect(cpus).toHaveValue("", { timeout: 30_000 });
    await expect(form.getByText("CPU cores", { exact: true })).toBeVisible();
    await expect(form.getByTestId("svc-section-head")).toHaveText(["Screens"]);
    expect(await cpus.evaluate((c) => (c.compareDocumentPosition(document.querySelector('[data-testid="svc-table"]')!) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0)).toBe(true);
    const typed = async (text: string) => {
      await cpus.fill(text);
      await cpus.press("Enter");
    };

    // What vdisplay refuses is refused by name; no save is asked.
    for (const [text, why] of [
      ["0, 0", "CPU cores: 0 given twice"],
      ["0, x", "CPU cores: x is not a number"],
      ["1024", "CPU cores: 1024 is more than 1023"],
    ]) {
      await typed(text);
      await expect(error).toHaveText(why);
      await panel.getByTestId("svc-save").click();
      await expect(panel.getByTestId("svc-note")).toHaveText(why);
      await expect(page.getByTestId("svc-change")).toHaveCount(0);
    }

    // Another box of the Map changes meanwhile: what is typed stays (it
    // was read anew with every change of the drawing, 24.12.2026).
    await typed("2 3");
    const cam = page.locator('[data-testid="map-node"][data-node="cam-e2e"]');
    expect((await page.request.post("/api/place", { data: { device: "cam-e2e", place: "Draft" } })).status()).toBe(200);
    await expect(cam).toHaveAttribute("data-place", "Draft", { timeout: 30_000 });
    await expect(cpus).toHaveValue(/^2,? 3$/);
    expect((await page.request.post("/api/place", { data: { device: "cam-e2e", place: "" } })).status()).toBe(200);

    // Two cores, spaces or commas: the confirm says them as numbers, the
    // service gets a list, the log says it so.
    const saved = async (text: string, change: string) => {
      await typed(text);
      await expect(error).toHaveCount(0);
      await panel.getByTestId("svc-save").click();
      await expect(page.getByTestId("svc-change")).toHaveText([change]);
      await page.getByTestId("svc-confirm-save").click();
      await expect(panel.getByTestId("svc-note")).toHaveText("saved and read back: 1 field changed");
    };
    await saved("0 1", "CPU cores: none → 0, 1");
    expect((await (await vd("/api/config")).json()).cpus).toEqual([0, 1]);
    // This save's row (the list is newest first): what it held, asked and holds.
    const logged = ((await (await page.request.get("/api/changes")).json()) as any[]).filter((e) => e.kind === "service" && e.rx_device === VDISPLAY.at);
    expect(logged[0]).toMatchObject({ name_before: "cpus: none", name_asked: "cpus: 0, 1", name_after: "cpus: 0, 1" });
    await panel.getByTestId("svc-reload").click();
    await expect(cpus).toHaveValue("0, 1");

    // Its status: the set in force and no error, as values.
    if (!(await panel.getByTestId("map-details").evaluate((d) => (d as HTMLDetailsElement).open))) {
      await panel.getByTestId("map-details-open").click();
    }
    const status = panel.getByTestId("svc-status");
    const row = (name: string) => status.locator("tr").filter({ has: page.getByRole("rowheader", { name, exact: true }) }).locator("td");
    await expect(row("cpus")).toHaveText("0, 1", { timeout: 15_000 });
    await expect(row("cpus error")).toHaveText("none");

    // A core the box does not have: saved, not applied; vdisplay keeps its
    // set, says why, and its health warns.
    await saved("7", "CPU cores: 0, 1 → 7");
    await expect.poll(async () => (await service())?.health, { timeout: 15_000 }).toBe("warn");
    await expect(row("cpus error")).toHaveText("core 7 is not one the unit allows (0-3): kept 0-3", { timeout: 15_000 });
    await expect(row("cpus")).toHaveText("0, 1, 2, 3");

    // Cleared: none, every core again.
    await saved("", "CPU cores: 7 → none");
    expect((await (await vd("/api/config")).json()).cpus).toBeNull();
    await expect.poll(async () => (await service())?.health, { timeout: 15_000 }).toBe("ok");
  } finally {
    await vd("/_test/reset", { method: "POST" });
  }
  expect(msgs).toEqual([]);
});

// A vdisplay before v0.1.42 (#227) still serves config v1: one screen at
// the config's root, its connector nested in its card and its mode in its
// connector, the save with `version: 1`. The page reads it as before: the
// server's real answer for the double, passed on with v0.1.33's own schema
// and sources and a v1 config; the save the page sends is answered as a
// v1 vdisplay reads it back.
test("a vdisplay on config v1 still reads in sections and saves v1", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const fixture = (name: string) => JSON.parse(readFileSync(resolve(root, "e2e/fixtures", name), "utf8"));
  const config = {
    version: 1,
    video: { ndi_source: null },
    audio: { source: "ndi", dante_channel: null, pcm: "default", latency_ms: 60, gain_db: 0.0, limiter_ceiling_dbfs: -1.0 },
    output: { card: "auto", connector: "auto", mode: "auto" },
  };
  const sent: any[] = [];
  await page.route(`**/api/services/${encodeURIComponent(VDISPLAY.at)}/config`, async (route) => {
    if (route.request().method() === "PUT") {
      const body = route.request().postDataJSON();
      sent.push(body);
      await route.fulfill({ json: { ok: true, sent: true, message: "saved and read back: 3 fields changed", config: body.config, etag: '"v1-2"', changed: [] } });
      return;
    }
    const response = await route.fetch();
    const json = await response.json();
    await route.fulfill({
      response,
      json: { ...json, ok: true, config, etag: '"v1-1"', schema: fixture("vdisplay-v1-schema.json"), sources: fixture("vdisplay-v1-sources.json"), sources_errors: [] },
    });
  });
  await page.goto(`/#map/service/${encodeURIComponent(VDISPLAY.at)}`);
  const panel = page.getByTestId("map-detail");
  const form = panel.getByTestId("svc-form");
  await expect(form).toBeVisible({ timeout: 30_000 });
  const field = (path: string) => panel.locator(`[data-testid="svc-input"][data-path="${path}"]`);
  const opts = (path: string) => field(path).locator("option");
  // Sections by the objects' titles, no table, no config format.
  await expect(form.getByTestId("svc-section-head")).toHaveText(["Sound", "HDMI output", "Picture"]);
  await expect(form.getByTestId("svc-table")).toHaveCount(0);
  await expect(field("version")).toHaveCount(0);
  // The card's connectors, the connector's modes.
  await expect(opts("output.connector")).toHaveText(["auto", "HDMI-A-1", "DP-1", "HDMI-A-2"]);
  await field("output.card").selectOption("/dev/dri/card1");
  await expect(opts("output.connector")).toHaveText(["auto", "HDMI-A-2"]);
  await field("output.connector").selectOption("HDMI-A-2");
  await expect(opts("output.mode")).toHaveText(["auto", "3840x2160@30", "1920x1080@50"]);
  await field("output.mode").selectOption("1920x1080@50");
  await panel.getByTestId("svc-save").click();
  await expect(page.getByTestId("svc-change")).toHaveText([
    "HDMI output › Graphics card: auto → /dev/dri/card1",
    "HDMI output › Output: auto → HDMI-A-2",
    "HDMI output › Mode: auto → 1920x1080@50",
  ]);
  await page.getByTestId("svc-confirm-save").click();
  await expect(panel.getByTestId("svc-note")).toHaveText("saved and read back: 3 fields changed");
  // The whole v1 config, its format kept, with the If-Match it was read with.
  expect(sent).toHaveLength(1);
  expect(sent[0].etag).toBe('"v1-1"');
  expect(sent[0].config).toEqual({ ...config, output: { card: "/dev/dri/card1", connector: "HDMI-A-2", mode: "1920x1080@50" } });
  expect(msgs).toEqual([]);
});

// A service's own status fields (#213, main session's live read of
// v0.1.145: vdisplay's `config`, `totals`, `rates`, `window` were one-line
// JSON running off the panel): every key in words, an object a short list
// of its fields (one level: an object inside said by its key's words
// first), numbers with at most two decimals and integers as integers,
// wrapped inside the panel; `config` left out (the Settings form shows it).
// Since v0.1.42 (#227) vdisplay's status is per screen: `screens` keyed by
// connector is a row per screen, its key as written, and `receivers` a row
// per receiver.
test("vdisplay's status reads as values: a row per screen and receiver, numbers rounded, inside the panel, no config", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const vd = (path: string, init?: RequestInit) =>
    fetch(`http://${VDISPLAY.at}${path}`, { ...init, headers: { "user-agent": "e2e-spec" } });
  await vd("/_test/reset", { method: "POST" });
  // The reader's next status after the reset (every 2 s): the first
  // config's two screens, HDMI-A-2 off (the spec before saved it on).
  const state = async () => {
    const screens = ((await (await page.request.get("/api/services")).json()) as any[]).find((s) => s.id === VDISPLAY.at)?.status?.screens;
    return screens ? Object.entries<any>(screens).map(([k, s]) => `${k} ${s.enabled}`) : null;
  };
  await expect.poll(state, { timeout: 30_000, intervals: [1_000] }).toEqual(["HDMI-A-1 true", "HDMI-A-2 false"]);
  for (const width of [1280, 420]) {
    await page.setViewportSize({ width, height: 800 });
    await page.goto(`/#map/service/${encodeURIComponent(VDISPLAY.at)}`);
    const panel = page.getByTestId("map-detail");
    // Its status table is under "Details" (#221), opened as a user would.
    await expect(panel.getByTestId("map-title"), `${width} px`).toContainText("vdisplay", { timeout: 30_000 });
    if (!(await panel.getByTestId("map-details").evaluate((d) => (d as HTMLDetailsElement).open))) {
      await panel.getByTestId("map-details-open").click();
    }
    const status = panel.getByTestId("svc-status");
    await expect(status, `${width} px`).toBeVisible({ timeout: 30_000 });
    const row = (name: string) => status.locator("tr").filter({ has: page.getByRole("rowheader", { name, exact: true }) });
    const pairs = async (name: string) => {
      const t = await row(name).locator("dt, dd").allTextContents();
      const out: Record<string, string> = {};
      for (let i = 0; i + 1 < t.length; i += 2) out[t[i]] = t[i + 1];
      return out;
    };
    await expect(row("config error").locator("td")).toHaveText("none");
    await expect(row("cpu pct").locator("td")).toHaveText("4.05");
    await expect(status.getByRole("rowheader", { name: "config", exact: true })).toHaveCount(0);
    // A row per screen, the connector's name as vdisplay writes it.
    await expect(status.locator("th[scope=row]")).toContainText(["screens HDMI-A-1", "screens HDMI-A-2", "receivers 1"]);
    const one = await pairs("screens HDMI-A-1");
    expect(one).toMatchObject({
      health: "ok",
      enabled: "true",
      output: "/dev/dri/card0 HDMI-A-1 1920x1080@50",
      "ndi source name": "CAM-A (Arena - BG)",
      "totals video received": "37955",
      "rates video received fps": "28.99",
      "rates audio underruns ps": "7",
      "window secs": "5",
      "window rates video received fps": "29.8",
      "window av offset ms": "106.75",
      "av offset ms": "99.19",
    });
    expect(await pairs("screens HDMI-A-2")).toMatchObject({ enabled: "false", output: "none", window: "none" });
    expect(await pairs("receivers 1")).toEqual({ source: "none", bandwidth: "full", connected: "CAM-A (Arena - BG)", screens: "HDMI-A-1" });
    // No JSON, no long float and no connector name split into words.
    const text = await status.innerText();
    expect(text, `${width} px`).not.toMatch(/[{}"]/);
    expect(text, `${width} px`).not.toMatch(/\d\.\d{3}/);
    expect(text, `${width} px`).not.toContain("HDMI A");
    // Never wider than the panel: no scroll inside it, its right edge inside.
    const wide = await status.evaluate((t) => {
      const wrap = t.closest(".table-wrap") as HTMLElement;
      return wrap.scrollWidth - wrap.clientWidth;
    });
    expect(wide, `${width} px`).toBeLessThanOrEqual(1);
    const [t, p] = [(await status.boundingBox())!, (await panel.boundingBox())!];
    expect(t.x + t.width, `${width} px`).toBeLessThanOrEqual(p.x + p.width + 1);
  }
  expect(msgs).toEqual([]);
});

// A service that serves no settings (#202, strih-tally on SNV: its config
// and schema answer 426 from its lamps' WebSocket server): its panel has no
// Settings part, never the raw error.
test("a service that serves no settings shows no Settings part", async ({ page }) => {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const id = NOSETTINGS.at;
  await expect
    .poll(async () => ((await (await page.request.get("/api/services")).json()) as any[]).find((s) => s.id === id)?.health ?? null, {
      timeout: 30_000,
    })
    .toBe("ok");
  // What the server says: no settings, not an error.
  const form = await (await page.request.get(`/api/services/${encodeURIComponent(id)}/config`)).json();
  expect([form.ok, form.none]).toEqual([false, true]);
  expect(form.message).toContain("HTTP 426");

  const read = page.waitForResponse((r) => r.url().includes(`/api/services/${encodeURIComponent(id)}/config`));
  await page.goto(`/#map/service/${encodeURIComponent(id)}`);
  const detail = page.getByTestId("map-detail");
  await expect(detail.getByTestId("map-title")).toContainText(NOSETTINGS.app, { timeout: 30_000 });
  await read;
  // The panel's other parts are there; the Settings part is not.
  await expect(detail.getByTestId("svc-panel")).toBeAttached({ timeout: 15_000 });
  await expect(detail.getByTestId("svc-reading")).toHaveCount(0, { timeout: 15_000 });
  await expect(detail.getByTestId("svc-form-error")).toHaveCount(0);
  await expect(detail.getByTestId("svc-save")).toHaveCount(0);
  await expect(detail.getByTestId("svc-reload")).toHaveCount(0);
  await expect(detail.getByTestId("map-actions")).not.toContainText("Settings");
  await expect(detail).not.toContainText("WebSocket");
  // A choice made again reads it again and shows nothing meanwhile: the
  // read held back 2 s, no Settings head or "Reading" line in that time.
  const path = `**/api/services/${encodeURIComponent(id)}/config`;
  await page.route(path, async (route) => {
    await new Promise((r) => setTimeout(r, 2000));
    await route.continue();
  });
  await page.goto("/#map");
  const again = page.waitForResponse((r) => r.url().includes(`/api/services/${encodeURIComponent(id)}/config`));
  await page.goto(`/#map/service/${encodeURIComponent(id)}`);
  await expect(detail.getByTestId("map-title")).toContainText(NOSETTINGS.app, { timeout: 30_000 });
  await page.waitForTimeout(500);
  await expect(detail.locator("h3.sub", { hasText: "Settings" })).toHaveCount(0);
  await expect(detail.getByTestId("svc-reading")).toHaveCount(0);
  await again;
  await expect(detail.getByTestId("svc-save")).toHaveCount(0);
  await page.unroute(path);
  expect(msgs).toEqual([]);
});
