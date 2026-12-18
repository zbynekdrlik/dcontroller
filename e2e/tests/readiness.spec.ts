import { test, expect, type ConsoleMessage } from "@playwright/test";
import { EVENT, SERVICE } from "../env";

// The venue's event set (#294, owner 18.12.2026: the stage display, the
// shading notebook and resolume-pp were off during a rig test and nothing
// said so). The suite's config names five things an event needs
// (`EVENT` in `env.ts`): the rig service's double, the test device, the
// OBS stand-in, its JPEG XS input from the camera, and a Dante device
// nobody runs. The strip's event tile names the missing one, red; the
// double switched off (contract v2, its own API with the box's token, as
// another client would) is named beside it; back on, it leaves the tile.
// The server's judge is unit-tested per kind and state
// (`crates/server/src/readiness/tests.rs`).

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
  // first read has no count to compare (its JPEG XS window's fps judges
  // it); from its second, the frames that read received.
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
