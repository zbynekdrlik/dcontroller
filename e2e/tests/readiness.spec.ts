import { test, expect, type ConsoleMessage } from "@playwright/test";
import { EVENT, SERVICE, SWITCHES, VIDEO, problem } from "../env";

// The venue's event set (#294, owner 18.12.2026: the stage display, the
// shading notebook and resolume-pp were off during a rig test and nothing
// said so). The suite's config names seven things an event needs
// (`EVENT` in `env.ts`): the rig service's double, the test device, the
// OBS stand-in, its JPEG XS input from the camera, a Dante device nobody
// runs, and two wired links: the camera's port and the test device's. The
// strip's event tile counts what is not ready in grey until the event is due
// (#345), then the strip names the missing one, red, in words (#454: each
// one by itself); the double switched off (contract v2, its own API with the
// box's token, as another client would) is named before it, and its row in
// its PC's frame is red with its words where it stands; back on, it leaves
// the strip.
// Each entry not ok is its own box's or line's trouble too: the real
// answer passed on with three entries not ok in the judge's own words, the
// test device's box, the OBS node's box and the camera line are red with
// them. The server's judge is unit-tested per kind and state
// (`crates/server/src/readiness/tests.rs`), the boxes, rows and lines per
// kind in `crates/web/src/readiness/tests.rs`.

type Item = { name: string; state: string; why: string; read: { kind: string; target: string }; part_of?: string };

// A video line's choice on the Map, as `map::Sel::hash` writes it.
const videoEdge = (conn: string) =>
  `#map/video/${encodeURIComponent(conn).replace(/[!'()*]/g, (x) => "%" + x.charCodeAt(0).toString(16).toUpperCase())}`;

test("the strip names what the due event misses and why, red; a service switched off joins it and leaves when back on", async ({ page }) => {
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
  await expect.poll(async () => (await states())[EVENT.deviceLink], { timeout: 90_000 }).toBe("ok");
  expect(await states()).toEqual({ [EVENT.display]: "ok", [EVENT.device]: "ok", [EVENT.obs]: "ok", [EVENT.line]: "ok", [EVENT.missing]: "off", [EVENT.link]: "ok", [EVENT.deviceLink]: "ok" });
  const items = await ready();
  expect(items.map((i) => i.name)).toEqual([EVENT.display, EVENT.device, EVENT.obs, EVENT.line, EVENT.missing, EVENT.link, EVENT.deviceLink]);
  expect(items.find((i) => i.name === EVENT.deviceLink)!.why).toBe(`1000 Mbit/s on ${SWITCHES.sw1} ether1`);
  expect(items.find((i) => i.name === EVENT.missing)!.read).toEqual({ kind: "device", target: EVENT.missingDevice });

  // No event is near (#345: the suite runs no production and its config
  // names no event day): the strip counts what is not ready, in grey, the
  // whole words in its hover, and no box is red for it.
  await page.goto("/#map");
  const tile = page.getByTestId("map-tiles-top").getByTestId("tile-event");
  await expect(tile).toBeVisible({ timeout: 30_000 });
  await expect(tile).toHaveClass(/\bidle\b/);
  await expect(tile.locator(".tile-title")).toHaveText("Event");
  await expect(tile.locator(".tile-value")).toHaveText("1 not ready");
  await expect(tile).toHaveAttribute("title", `${EVENT.missing} off: not on the Dante network`);
  await expect(tile).toHaveAttribute("href", `#map/device/${EVENT.missingDevice}`);
  // A tile appearing before it in a full run could move it between a
  // pointer's aim and its press: the click goes to the element itself.
  await tile.dispatchEvent("click");
  await expect(page).toHaveURL(new RegExp(`#map/device/${EVENT.missingDevice}$`));

  // From here the event is due: the server's real answers passed on with
  // that said (a real production says it in `alarms.spec.ts`).
  let forge = false;
  const hangs: Record<string, string> = {};
  await page.route("**/api/readiness", async (route) => {
    const response = await route.fetch();
    const json = (await response.json()) as { due: boolean; items: Item[] };
    json.due = true;
    for (const i of forge ? json.items : []) {
      if (forged[i.name]) Object.assign(i, { state: forged[i.name][0], why: forged[i.name][1] });
      if (hangs[i.name]) i.part_of = hangs[i.name];
    }
    await route.fulfill({ response, json });
  });
  // The event's entries in the strip, in its order: name and words.
  const names = Object.values(EVENT) as string[];
  const said = async () => {
    const all = await page.getByTestId("map-tiles-top").getByTestId("map-problem").evaluateAll((l) =>
      l.map((t) => [".tile-title", ".tile-value"].map((c) => (t.querySelector(c) as HTMLElement | null)?.innerText ?? "")),
    );
    return all.filter(([name]) => names.includes(name)).map((x) => x.join(": "));
  };
  const gone = `${EVENT.missing}: not on the Dante network`;
  await page.goto("/#map");
  await expect.poll(said, { timeout: 30_000 }).toEqual([gone]);
  await expect(problem(page, EVENT.missing)).toHaveClass(/\bbad\b/);
  await expect(problem(page, EVENT.missing)).toHaveAttribute("href", `#map/device/${EVENT.missingDevice}`);
  // No tile counts them while each is said.
  await expect(tile).toHaveCount(0);

  // Each entry not ok on its own box or line (#294), in the judge's own
  // words: the real answer passed on with the test device off (the
  // namespace's device is always listed), the OBS node not read and its
  // camera line receiving nothing, as the server says them. The device's
  // box (a lone Dante device on the Audio view) is red, its third line the
  // entry's words, its hover and its panel's state the same;
  // on the Video view the OBS box likewise and the camera line red with
  // the entry in its hover; the strip names all three.
  const map = page.getByTestId("map");
  const lone = (name: string) => map.locator(`.node:not(.row):not(.machine)[data-node="${name}"]`);
  const deviceBox = lone(SERVICE.device);
  const obsBox = lone(VIDEO.obs);
  const forged: Record<string, [string, string]> = {
    [EVENT.device]: ["off", "not on the Dante network"],
    [EVENT.obs]: ["off", "not read: timed out"],
    [EVENT.line]: ["idle", "no frames received in the newest read"],
  };
  const words = (name: string) => `${name}: ${forged[name][1]}`;
  forge = true;
  await page.goto("/#map");
  await expect.poll(said, { timeout: 30_000 }).toEqual([words(EVENT.device), words(EVENT.obs), words(EVENT.line), gone]);
  await expect(deviceBox).toHaveClass(/\bbad\b/, { timeout: 30_000 });
  await expect(deviceBox.getByTestId("map-node-ready")).toHaveText(words(EVENT.device));
  await expect(deviceBox.locator(":scope > title")).toContainText(words(EVENT.device));
  await page.getByTestId("map-layer-video").click();
  await expect(obsBox).toHaveClass(/\bbad\b/, { timeout: 30_000 });
  await expect(obsBox.getByTestId("map-node-ready")).toHaveText(words(EVENT.obs));
  const line = map.locator(`[data-testid="map-edge"][data-edge="${videoEdge(VIDEO.conn)}"]`);
  await expect(line).toHaveAttribute("data-state", "bad");
  await expect(line.locator("title")).toContainText(words(EVENT.line));
  // Its panel's state says it whole, red.
  await page.goto(`/#map/device/${SERVICE.device}`);
  const state = page.getByTestId("map-state");
  await expect(state).toContainText(words(EVENT.device), { timeout: 30_000 });
  await expect(state).toHaveClass(/\bbad\b/);
  // The device hangs on the OBS node, which is not read (#454): one trouble,
  // named once. The hover still lists what hangs on it; its box has none.
  hangs[EVENT.device] = EVENT.obs;
  await page.goto("/#map");
  await expect.poll(said, { timeout: 30_000 }).toEqual([words(EVENT.obs), words(EVENT.line), gone]);
  await expect(problem(page, EVENT.obs)).toHaveAttribute("title", new RegExp(`${EVENT.device} off: ${forged[EVENT.device][1]}`));
  await expect(deviceBox).toBeVisible();
  await expect(deviceBox.getByTestId("map-node-ready")).toHaveCount(0);
  delete hangs[EVENT.device];
  forge = false;
  // The real states again: no box keeps an entry.
  await page.goto("/#map");
  await expect.poll(said, { timeout: 30_000 }).toEqual([gone]);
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
    await expect.poll(said, { timeout: 30_000 }).toEqual([`${EVENT.display}: switched off`, gone]);
    // Its hover says it whole, its link is the service's box.
    await expect(problem(page, EVENT.display)).toHaveAttribute("title", new RegExp(`^${EVENT.display} off: switched off`));
    await expect(problem(page, EVENT.display)).toHaveAttribute("href", `#map/service/${SERVICE.at.replace(":", "%3A")}`);
    await expect(problem(page, EVENT.display)).toHaveClass(/\bbad\b/);
    // Where it stands (#294): its row in its PC's frame (v2 names the
    // machine) says "off" in red, its dot still hollow (it is off), the
    // entry's words first under it and in its hover; the frame is red.
    await page.getByTestId("map-layer-video").click();
    const frame = map.locator(`.node.machine[data-machine="${SERVICE.machine}"]`);
    const row = map.locator(`.node.row[data-node="${SERVICE.at}"]`);
    await expect(frame).toHaveClass(/\bbad\b/, { timeout: 30_000 });
    await expect(row).toHaveClass(/\boff\b/);
    await expect(row).toHaveClass(/\bbad\b/);
    await expect(row.getByTestId("map-row-words")).toHaveText("off");
    await expect(row.getByTestId("map-row-words")).toHaveClass(/\bbad\b/);
    expect(await row.locator("circle.dot").evaluate((c) => getComputedStyle(c).fill)).toBe("none");
    // The entry first; the double's own problem (its health warns) on a
    // line of its own after it.
    await expect(row.getByTestId("map-row-why").first()).toHaveText(`${EVENT.display}: switched off`);
    await expect(row.getByTestId("map-row-why").first()).toHaveClass(/\bbad\b/);
    await expect(row.locator(":scope > title")).toContainText(`${EVENT.display}: switched off`);
  } finally {
    // Later specs expect the older service, on (e2e.md, contract v2).
    expect((await fake("/_test/reset")).ok()).toBe(true);
    await expect
      .poll(async () => ((await (await page.request.get("/api/services")).json()) as { id: string; machine: unknown }[]).find((s) => s.id === SERVICE.at)?.machine ?? null, { timeout: 30_000 })
      .toBeNull();
  }
  // Back on: only the missing one again.
  await expect.poll(said, { timeout: 30_000 }).toEqual([gone]);
  expect(msgs).toEqual([]);
});

// A wired link slower than declared (#259, from camera-box#1554: a camera's
// port at 10 Mbit/s after its cable was moved, 6.12.2026).
test("a wired link under its declared speed is named with its port, and leaves when it is back", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  const sw = (path: string) => page.request.post(`http://${SWITCHES.control}${path}`);
  const link = async () => {
    const items: Item[] = (await (await page.request.get("/api/readiness")).json()).items;
    const i = items.find((x) => x.name === EVENT.link)!;
    return `${i.state}: ${i.why}`;
  };
  const well = `ok: 1000 Mbit/s on ${SWITCHES.sw2} ether3`;
  await expect.poll(link, { timeout: 90_000 }).toBe(well);
  const words = `10 Mbit/s on ${SWITCHES.sw2} ether3, wanted 1000`;
  const tile = page.getByTestId("map-tiles-top").getByTestId("tile-event");
  try {
    expect((await sw("/_test/speed?mbit=10")).ok()).toBe(true);
    await expect.poll(link, { timeout: 60_000 }).toBe(`idle: ${words}`);
    await page.goto("/#map");
    await expect(tile.locator(".tile-value")).toHaveText("2 not ready", { timeout: 30_000 });
    await expect(tile).toHaveAttribute("title", new RegExp(`${EVENT.link} not working: ${words}`));
  } finally {
    expect((await sw("/_test/reset")).ok()).toBe(true);
  }
  await expect.poll(link, { timeout: 60_000 }).toBe(well);
  await expect(tile.locator(".tile-value")).toHaveText("1 not ready", { timeout: 30_000 });
  await expect(tile).not.toHaveAttribute("title", new RegExp(EVENT.link));
  expect(msgs).toEqual([]);
});
