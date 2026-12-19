import { test, expect, type ConsoleMessage } from "@playwright/test";
import { EVENT, SERVICE } from "../env";

// The venue's event set (#294, owner 18.12.2026: the stage display, the
// shading notebook and resolume-pp were off during a rig test and nothing
// said so). The suite's config names five things an event needs
// (`EVENT` in `env.ts`): the rig service's double, the test device, the
// OBS stand-in, its JPEG XS input from the camera, and a Dante device
// nobody runs. The strip's event tile names the missing one, red; the
// double switched off (contract v2, its own API with the box's token, as
// another client would) is named beside it, and its row in its PC's frame
// is red with its words where it stands; back on, it leaves the tile.
// Each entry not ok is its own box's trouble too: the test device's box,
// its entry made "not working" in the real answer passed on, is red with
// its words. The server's judge is unit-tested per kind and state
// (`crates/server/src/readiness/tests.rs`), the boxes, rows and lines per
// kind in `crates/web/src/readiness.rs` and `map/onemodel.rs`.

type Item = { name: string; state: string; why: string; read: { kind: string; target: string } };

test("the event tile names what is off and why, red; a service switched off joins it and leaves when back on", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const fake = (path: string) => page.request.post(`http://${SERVICE.at}${path}`);
  const ready = async (): Promise<Item[]> => (await (await page.request.get("/api/readiness")).json()).items;
  const states = async () => Object.fromEntries((await ready()).map((i) => [i.name, i.state]));
  expect((await fake("/_test/reset")).ok()).toBe(true);

  // The server's reads: every stand-in answers (the video node's first
  // read can take a minute), the device nobody runs is off. The line's
  // first read has no count to compare ("frames not compared yet"); from
  // its second, the frames that read received.
  const lineWhy = async () => (await ready()).find((i) => i.name === EVENT.line)?.why ?? "unread";
  await expect.poll(lineWhy, { timeout: 150_000 }).toMatch(/^[1-9]\d* frames received in the newest read$/);
  expect(await states()).toEqual({ [EVENT.display]: "ok", [EVENT.device]: "ok", [EVENT.obs]: "ok", [EVENT.line]: "ok", [EVENT.missing]: "off" });
  const items = await ready();
  expect(items.map((i) => i.name)).toEqual([EVENT.display, EVENT.device, EVENT.obs, EVENT.line, EVENT.missing]);
  expect(items.find((i) => i.name === EVENT.missing)!.read).toEqual({ kind: "device", target: EVENT.missingDevice });

  await page.goto("/#map");
  const tile = page.getByTestId("map-tiles-top").getByTestId("tile-event");
  await expect(tile).toBeVisible({ timeout: 30_000 });
  await expect(tile).toHaveClass(/\bbad\b/);
  await expect(tile.locator(".tile-title")).toHaveText("Event");
  await expect(tile.locator(".tile-value")).toHaveText("1 off");
  const sub = tile.locator(".tile-sub");
  await expect(sub).toHaveText(`${EVENT.missing} off: not on the Dante network`);
  // Its sub shows where the pointer is (hover-only on a wide screen).
  await tile.hover();
  await expect(sub).toBeVisible();
  await expect(tile).toHaveAttribute("href", `#map/device/${EVENT.missingDevice}`);
  // A tile appearing before it in a full run could move it between a
  // pointer's aim and its press: the click goes to the element itself.
  await tile.dispatchEvent("click");
  await expect(page).toHaveURL(new RegExp(`#map/device/${EVENT.missingDevice}$`));

  // Each entry not ok on its own box (#294): the test device's entry made
  // "not working" in the real answer passed on (the namespace's device is
  // always listed). Its box (a lone Dante device on the Audio view) is
  // red, its third line the entry's words, its hover the same; the strip
  // names it beside the missing one.
  const map = page.getByTestId("map");
  const deviceBox = map.locator(`.node:not(.row):not(.machine)[data-node="${SERVICE.device}"]`);
  const notWorking = "e2e: no frames";
  await page.route("**/api/readiness", async (route) => {
    const response = await route.fetch();
    const json = (await response.json()) as { items: Item[] };
    for (const i of json.items) {
      if (i.name === EVENT.device) Object.assign(i, { state: "idle", why: notWorking });
    }
    await route.fulfill({ response, json });
  });
  await page.goto("/#map");
  await expect(tile.locator(".tile-value")).toHaveText("1 off · 1 not working", { timeout: 30_000 });
  await expect(deviceBox).toHaveClass(/\bbad\b/, { timeout: 30_000 });
  await expect(deviceBox.getByTestId("map-node-ready")).toHaveText(`${EVENT.device}: ${notWorking}`);
  await expect(deviceBox.locator(":scope > title")).toContainText(`${EVENT.device}: ${notWorking}`);
  // Its panel's state says it too, red.
  await page.goto(`/#map/device/${SERVICE.device}`);
  await expect(page.getByTestId("map-state")).toContainText(`${EVENT.device}: ${notWorking}`, { timeout: 30_000 });
  await page.unroute("**/api/readiness");
  // The real answer again: the box keeps no entry.
  await page.goto("/#map");
  await expect(tile.locator(".tile-value")).toHaveText("1 off", { timeout: 30_000 });
  await expect(deviceBox).toBeVisible();
  await expect(deviceBox.getByTestId("map-node-ready")).toHaveCount(0);

  try {
    // The display switched off, as another client would (contract v2 §3).
    expect((await fake("/_test/v2?on=1")).ok()).toBe(true);
    const put = await page.request.put(`http://${SERVICE.at}/api/state`, {
      headers: { authorization: `Bearer ${SERVICE.token}` },
      data: { state: "off" },
    });
    expect(put.status()).toBe(202);
    await expect.poll(states, { timeout: 30_000 }).toMatchObject({ [EVENT.display]: "off" });
    await page.goto("/#map");
    // The page reads the event set with the Map's other reads (10 s).
    await expect(tile.locator(".tile-value")).toHaveText("2 off", { timeout: 30_000 });
    await expect(sub).toHaveText(`${EVENT.display} off: switched off · ${EVENT.missing} off: not on the Dante network`);
    // The first one in the config's order is the one it links: the
    // service's box.
    await expect(tile).toHaveAttribute("href", `#map/service/${SERVICE.at.replace(":", "%3A")}`);
    await expect(tile).toHaveClass(/\bbad\b/);
    // Where it stands (#294): its row in its PC's frame (v2 names the
    // machine) says "off" in red, its dot still hollow (it is off), the
    // entry's words under it and in its hover; the frame is red.
    const frame = map.locator(`.node.machine[data-machine="${SERVICE.machine}"]`);
    const row = map.locator(`.node.row[data-node="${SERVICE.at}"]`);
    await expect(frame).toHaveClass(/\bbad\b/, { timeout: 30_000 });
    await expect(row).toHaveClass(/\boff\b/);
    await expect(row).toHaveClass(/\bbad\b/);
    await expect(row.getByTestId("map-row-words")).toHaveText("off");
    await expect(row.getByTestId("map-row-words")).toHaveClass(/\bbad\b/);
    expect(await row.locator("circle.dot").evaluate((c) => getComputedStyle(c).fill)).toBe("none");
    await expect(row.getByTestId("map-row-why")).toHaveText(`${EVENT.display}: switched off`);
    await expect(row.locator(":scope > title")).toContainText(`${EVENT.display}: switched off`);
  } finally {
    // Later specs expect the older service, on (e2e.md, contract v2).
    expect((await fake("/_test/reset")).ok()).toBe(true);
    await expect
      .poll(async () => ((await (await page.request.get("/api/services")).json()) as { id: string; machine: unknown }[]).find((s) => s.id === SERVICE.at)?.machine ?? null, { timeout: 30_000 })
      .toBeNull();
  }
  // Back on: only the missing one again.
  await expect(tile.locator(".tile-value")).toHaveText("1 off", { timeout: 30_000 });
  await expect(sub).not.toContainText(EVENT.display);
  for (const name of [EVENT.device, EVENT.obs, EVENT.line]) await expect(sub).not.toContainText(name);
  expect(msgs).toEqual([]);
});
