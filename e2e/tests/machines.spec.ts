import { test, expect, type ConsoleMessage, type Locator, type Page } from "@playwright/test";
import { INTERCOM, NOSETTINGS, SERVICE, VDISPLAY, VIDEO, newEntries, routed, scrollTo } from "../env";

// A Map box is the machine, its parts as rows (#260, owner 14.12.2026,
// mockup v1): a part is joined to a machine in its panel (asked, stored
// on the box, in Changes per part); the machine is a frame with a row per
// part, the same in all three views, rows of another view dimmed; its head
// chooses the machine, a row its part; a line ends at its row; a machine
// is named in its panel. Parts at one address are one machine by
// themselves: a video node and the rig services at its host.
const DEVICE = "dc-e2e-device";
// A second Dante device at the test device's address (the real
// `/api/devices` answer passed on with it): the two are one machine with
// no name of its own yet.
const TWIN = "dc-e2e-twin";
const SERVICES = [SERVICE.at, INTERCOM.at, VDISPLAY.at, NOSETTINGS.at];
// The services in their order with the test device right under the hub:
// a leg of the hub names it, so it stands as the hub's part (#280).
const underHub = (services: string[]) => services.flatMap((id) => (id === INTERCOM.at ? [id, DEVICE] : [id]));
const PLACE = "E2E vans";

type Entry = { kind: string; what: string; rx_device: string; name_before: string | null; name_after: string | null; ok: boolean; user: string; message: string };
type Join = { part: string; machine: string };
type View = "audio" | "video" | "intercom";

function watchConsole(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

async function view(page: Page, v: View) {
  await page.getByTestId(`map-layer-${v}`).click();
  await expect(page.getByTestId(`map-layer-${v}`)).toHaveAttribute("aria-pressed", "true");
}

// A point of a box on the screen, `down` of its height from its top; the
// drawing is replaced on every change, so a box can be gone for a moment.
async function pointOf(l: Locator, down: number): Promise<{ x: number; y: number }> {
  for (let i = 0; i < 50; i++) {
    const b = await l.locator("rect").first().boundingBox().catch(() => null);
    if (b) return { x: b.x + b.width / 2, y: b.y + b.height * down };
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error("the box is not on the map");
}

// Where a line starts and ends against its two boxes, in the drawing's own
// units: each end on a side of its box (its row), within the box's height.
async function endsAtItsBoxes(map: Locator, edge: string): Promise<boolean> {
  return map.locator(`[data-testid="map-edge"][data-edge="${edge}"]`).evaluate((g) => {
    const path = g.querySelector("path.line") as SVGPathElement;
    const svg = g.closest("svg")!;
    const box = (name: string | null) => {
      const rows = [...svg.querySelectorAll('[data-testid="map-node"]')].filter((n) => n.getAttribute("data-node") === name && !n.classList.contains("machine"));
      return (rows[0].querySelector("rect") as SVGRectElement).getBBox();
    };
    const on = (r: DOMRect, p: DOMPoint) => (Math.abs(p.x - r.x) < 0.2 || Math.abs(p.x - (r.x + r.width)) < 0.2) && p.y > r.y - 0.2 && p.y < r.y + r.height + 0.2;
    const from = path.getPointAtLength(0);
    const to = path.getPointAtLength(path.getTotalLength());
    return on(box(g.getAttribute("data-from")), from) && on(box(g.getAttribute("data-to")), to);
  });
}

// What both tests use: the Map's boxes, the joins as stored, this spec's
// places, and every `/api/machine` request the page sends.
function kit(page: Page) {
  const posted: string[] = [];
  page.on("request", (r) => {
    if (r.url().endsWith("/api/machine")) posted.push(r.postData() ?? "");
  });
  const changes = async (): Promise<Entry[]> => page.request.get("/api/changes").then((r) => r.json());
  const joins = async (): Promise<Join[]> => (await page.request.get("/api/places").then((r) => r.json())).machines;
  // The places of this test's names (other specs' places are theirs).
  const placed = async (): Promise<Record<string, string>> =>
    Object.fromEntries(
      ((await page.request.get("/api/places").then((r) => r.json())).places as { device: string; place: string }[])
        .filter((p) => ["e2e-van", "ob-van", "e2e-cam", "e2e-pc", VIDEO.cam, VIDEO.obs].includes(p.device))
        .map((p) => [p.device, p.place]),
    );
  const clear = async () => {
    const parts = (await joins()).map((j) => j.part);
    if (parts.length > 0) await page.request.post("/api/machine", { data: { parts, machine: "" } });
  };
  const map = page.getByTestId("map");
  const frame = (name: string) => map.locator(`.node.machine[data-machine="${name}"]`);
  const row = (name: string) => map.locator(`.node.row[data-node="${name}"]`);
  const box = (name: string) => map.locator(`[data-testid="map-node"][data-node="${name}"]:not(.row):not(.machine)`);
  // The rows of the frames drawn, top to bottom: each part's name (a
  // leg's own box inside its service's frame, #280, is no part).
  const rows = async () =>
    map.locator(".node.row:not(.leg)").evaluateAll((all) =>
      all
        .map((n) => ({ name: n.getAttribute("data-node"), y: (n.querySelector("rect") as SVGRectElement).getBBox().y }))
        .sort((a, b) => a.y - b.y)
        .map((n) => n.name),
    );
  const join = (part: string) => page.locator(`[data-testid="machine-join"][data-part="${part}"]`);
  const place = (machine: string) => page.locator(`[data-testid="place-edit"][data-device="${machine}"]`);
  // One name's stored place, `null` for none.
  const placeOf = async (name: string): Promise<string | null> =>
    ((await page.request.get("/api/places").then((r) => r.json())).places as { device: string; place: string }[]).find((p) => p.device === name)?.place ?? null;
  return { map, posted, changes, joins, placed, placeOf, clear, frame, row, box, rows, join, place };
}

test("parts joined to a machine stand in one frame as rows, in all three views; a machine is named; every change is asked and logged", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs = watchConsole(page);
  const { map, posted, changes, joins, placed, clear, frame, row, box, rows, join, place } = kit(page);

  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/#map");
  await expect(box(DEVICE)).toBeVisible({ timeout: 40_000 });
  // The server says where each video node runs (#260 step 1b): the host of
  // its URL in the stand-in list.
  await expect
    .poll(async () => ((await page.request.get("/api/video").then((r) => r.json())).nodes as { name: string; host: string | null }[]).map((n) => `${n.name}@${n.host}`).sort(), { timeout: 90_000 })
    .toEqual([`${VIDEO.cam}@127.0.0.1`, `${VIDEO.obs}@127.0.0.1`]);
  await clear();
  expect(await joins()).toEqual([]);
  const before = await changes();
  try {
    // Nothing joined: no machine, every box as before.
    await view(page, "video");
    await expect(box(VIDEO.cam)).toBeVisible({ timeout: 90_000 });
    await expect(box(VIDEO.obs)).toBeVisible();
    await expect(map.locator(".node.machine")).toHaveCount(0);
    await expect(map.locator(".node.row")).toHaveCount(0);

    // The camera's panel: "Machine…" joins it, only on a confirm.
    await page.goto(`/#map/device/${VIDEO.cam}`);
    await expect(join(VIDEO.cam)).toHaveAttribute("data-machine", "");
    await expect(join(VIDEO.cam).getByTestId("machine-out")).toHaveCount(0);
    await join(VIDEO.cam).getByTestId("machine-input").fill("e2e-van");
    page.once("dialog", (d) => d.dismiss());
    await join(VIDEO.cam).getByTestId("machine-set").click();
    expect(posted).toEqual([]);
    let asked = "";
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await join(VIDEO.cam).getByTestId("machine-set").click();
    await expect(join(VIDEO.cam)).toHaveAttribute("data-machine", "e2e-van");
    expect(asked).toBe(`Join ${VIDEO.cam} to the machine e2e-van?`);
    await expect(join(VIDEO.cam).getByTestId("machine-note")).toHaveText(`${VIDEO.cam}: joined to e2e-van`);
    expect(await joins()).toEqual([{ part: VIDEO.cam, machine: "e2e-van" }]);
    // One part joined to a name is that machine (#260, every PC reads as
    // a PC): a frame headed by the name, the camera its one row.
    await expect(frame("e2e-van")).toBeVisible({ timeout: 30_000 });
    expect(await rows()).toEqual([VIDEO.cam]);
    await expect(box(VIDEO.cam)).toHaveCount(0);

    // The OBS box joined to the same name, picked from the names offered:
    // the two are one machine.
    await page.goto(`/#map/device/${VIDEO.obs}`);
    await expect(join(VIDEO.obs).locator('[data-testid="machine-names"] option[value="e2e-van"]')).toHaveCount(1);
    await join(VIDEO.obs).getByTestId("machine-input").fill("e2e-van");
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await join(VIDEO.obs).getByTestId("machine-set").click();
    await expect(join(VIDEO.obs)).toHaveAttribute("data-machine", "e2e-van");
    expect(asked).toBe(`Join ${VIDEO.obs} to the machine e2e-van?`);
    await expect(frame("e2e-van")).toBeVisible({ timeout: 30_000 });
    // A frame with a row per part, in the machine's order; no box of
    // their own any more. The chosen part's row is marked.
    expect(await rows()).toEqual([VIDEO.cam, VIDEO.obs]);
    await expect(box(VIDEO.cam)).toHaveCount(0);
    await expect(box(VIDEO.obs)).toHaveCount(0);
    await expect(row(VIDEO.obs)).toHaveClass(/\bsel\b/);
    await expect(join(VIDEO.obs)).toHaveAttribute("data-in", "e2e-van");
    // A row moves its machine; the frame stands at the top of its column.
    await expect(row(VIDEO.cam)).toHaveAttribute("data-drag", "e2e-van");
    await expect(frame("e2e-van")).toHaveAttribute("data-drag", "e2e-van");
    await expect(frame("e2e-van")).toHaveAttribute("data-top", "");
    // The video line between the two ends at their rows, at the frame's
    // side.
    const line = map.locator(`[data-testid="map-edge"][data-from="${VIDEO.cam}"][data-to="${VIDEO.obs}"]`);
    await expect(line).toBeAttached();
    const edge = (await line.getAttribute("data-edge"))!;
    expect(edge.startsWith("#map/video/")).toBe(true);
    // (The drawing is replaced on every change: read it until it holds.)
    await expect(async () => expect(await endsAtItsBoxes(map, edge)).toBe(true)).toPass({ timeout: 15_000 });

    // A click on the head chooses the machine; the page does not scroll.
    await scrollTo(frame("e2e-van"));
    const y0 = await page.evaluate(() => window.scrollY);
    const head = await pointOf(frame("e2e-van"), 0.15);
    await page.mouse.click(head.x, head.y);
    await expect(page).toHaveURL(/#map\/machine\/e2e-van$/);
    expect(await page.evaluate(() => window.scrollY)).toBe(y0);
    await expect(frame("e2e-van")).toHaveClass(/\bsel\b/);
    // Its panel: the same parts in the same order as every choice.
    await expect(page.getByTestId("map-title")).toHaveText("e2e-van");
    await expect(page.getByTestId("map-state")).toBeVisible();
    await expect(page.getByTestId("map-what")).toContainText("127.0.0.1");
    await expect(page.getByTestId("map-fig-parts")).toContainText("2");
    const parts = page.getByTestId("map-machine-part");
    await expect(parts).toHaveCount(2);
    await expect(parts.nth(0)).toHaveAttribute("data-part", VIDEO.cam);
    await expect(parts.nth(1)).toHaveAttribute("data-part", VIDEO.obs);
    const order = await page.evaluate(() => {
      const ids = ["map-title", "map-state", "map-what", "map-tiles", "map-tables", "map-actions"];
      const els = ids.map((id) => document.querySelector(`[data-testid="${id}"]`));
      return els.every((e, i) => e !== null && (i === 0 || (els[i - 1]!.compareDocumentPosition(e) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0));
    });
    expect(order).toBe(true);
    await expect(page.getByTestId("map-actions").getByTestId("place-edit")).toHaveAttribute("data-device", "e2e-van");
    // A click on a row chooses that part, as its box did.
    await scrollTo(row(VIDEO.cam));
    const part = await pointOf(row(VIDEO.cam), 0.5);
    await page.mouse.click(part.x, part.y);
    await expect(page).toHaveURL(new RegExp(`#map/device/${VIDEO.cam}$`));
    await expect(page.getByTestId("map-title")).toHaveText(VIDEO.cam);

    // Its place, set in its panel: the frame and its rows stand there.
    await page.goto("/#map/machine/e2e-van");
    await place("e2e-van").getByTestId("place-input").fill(PLACE);
    await place("e2e-van").getByTestId("place-save").click();
    await expect(place("e2e-van").getByTestId("place-note")).toHaveText(`e2e-van: in ${PLACE}`);
    await expect(frame("e2e-van")).toHaveAttribute("data-place", PLACE);
    await expect(row(VIDEO.cam)).toHaveAttribute("data-place", PLACE);

    // The machine's name, set in its panel on a confirm: every part takes
    // it, the choice follows the machine, and so does its place (a place
    // is kept under a name).
    const name = page.locator('[data-testid="machine-name"][data-machine="e2e-van"]');
    await expect(name.getByTestId("machine-name-input")).toHaveValue("e2e-van");
    await name.getByTestId("machine-name-input").fill("ob-van");
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await name.getByTestId("machine-name-set").click();
    await expect(page).toHaveURL(/#map\/machine\/ob-van$/);
    expect(asked).toBe(`Name the machine e2e-van: ob-van? Parts: ${VIDEO.cam}, ${VIDEO.obs}.`);
    await expect(frame("ob-van")).toBeVisible();
    await expect(frame("e2e-van")).toHaveCount(0);
    await expect(page.locator('[data-testid="machine-name"][data-machine="ob-van"]').getByTestId("machine-name-note")).toHaveText(`${VIDEO.cam}, ${VIDEO.obs}: joined to ob-van`);
    expect((await joins()).map((j) => `${j.part}>${j.machine}`)).toEqual([`${VIDEO.cam}>ob-van`, `${VIDEO.obs}>ob-van`]);
    expect(JSON.parse(posted[posted.length - 1])).toEqual({ parts: [VIDEO.cam, VIDEO.obs], machine: "ob-van", was: "e2e-van" });
    await expect(frame("ob-van")).toHaveAttribute("data-place", PLACE);
    await expect(place("ob-van").getByTestId("place-input")).toHaveValue(PLACE);
    expect(await placed()).toEqual({ "ob-van": PLACE });

    // The three views (#280, owner 17.12.2026): the same frame with the
    // same rows in each, nothing dimmed; a view changes only the lines.
    // Its head says the same in each: the stand-in camera has no tally
    // light (amber) and loses frames at its capture from its fourth read
    // on (red): one problem, its row.
    const sum = frame("ob-van").getByTestId("map-machine-sum");
    await expect(sum).toHaveText("1 problem");
    // The frame's height and its lines of words: the same in every view.
    const shape = async () =>
      frame("ob-van").evaluate((g) => ({
        h: Math.round((g.querySelector("rect") as SVGRectElement).getBBox().height),
        why: [...document.querySelectorAll('[data-testid="map-row-why"]')].length,
      }));
    let first: { h: number; why: number } | null = null;
    for (const layer of ["video", "intercom", "audio"] as View[]) {
      await view(page, layer);
      await expect(frame("ob-van")).toBeVisible();
      expect((await rows()).filter((n) => n === VIDEO.cam || n === VIDEO.obs)).toEqual([VIDEO.cam, VIDEO.obs]);
      const now = await shape();
      first ??= now;
      expect(now, layer).toEqual(first);
      await expect(sum).toHaveText("1 problem");
      await expect(row(VIDEO.cam).locator("circle.dot")).toHaveClass(/\b(warn|bad)\b/);
      await expect(row(VIDEO.obs).locator("circle.dot")).toHaveClass(/\bok\b/);
    }
    // The camera's lost frames: its row red, its words under it, the head
    // counting it.
    await expect(row(VIDEO.cam).locator("circle.dot")).toHaveClass(/\bbad\b/, { timeout: 60_000 });
    await expect(sum).toHaveText("1 problem");
    await expect(sum).toHaveClass(/\bbad\b/);
    // A row chosen on any view: chosen there, the view stays.
    await view(page, "intercom");
    await scrollTo(row(VIDEO.obs));
    const at = await pointOf(row(VIDEO.obs), 0.5);
    await page.mouse.click(at.x, at.y);
    await expect(page).toHaveURL(new RegExp(`#map/device/${VIDEO.obs}$`));
    await expect(page.getByTestId("map-layer-intercom")).toHaveAttribute("aria-pressed", "true");
    await expect(row(VIDEO.obs)).toHaveClass(/\bsel\b/);

    // Parts at one address are one machine with no join: the OBS node at
    // the host of the rig services (the real `/api/video` answer passed on
    // with that one host). The services stand in its frame, each by its
    // app, never by its address; the Dante device they hang from with them.
    await page.route("**/api/video", async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      for (const n of json.nodes) if (n.name === VIDEO.obs) n.host = routed.ip;
      await route.fulfill({ response, json });
    });
    await expect(row(NOSETTINGS.at)).toBeVisible({ timeout: 40_000 });
    expect(await rows()).toEqual([VIDEO.cam, VIDEO.obs, ...underHub([...SERVICES].sort())]);
    for (const id of SERVICES) {
      await expect(row(id)).toHaveAttribute("data-service", id);
      await expect(row(id)).toHaveAttribute("data-drag", "ob-van");
      await expect(row(id).locator("text.name")).not.toContainText(routed.ip);
      await expect(box(id)).toHaveCount(0);
    }
    await expect(row(INTERCOM.at).locator("text.name")).toContainText("intercom");
    // The hub's Dante device under it, by its name with "Dante" (#280);
    // the hub's own leg box (the phone) inside the frame, no line to it.
    await expect(row(DEVICE)).toHaveClass(/\bsub\b/);
    await expect(row(DEVICE).locator("text.name")).toHaveText(new RegExp(`^Dante ${DEVICE}`));
    await expect(map.locator('.node.leg.row[data-node="phone-e2e"]')).toHaveClass(/\bsub\b/);
    await expect(map.locator('g.edge[data-to="phone-e2e"]')).toHaveCount(0);
    // The frame with its services: the same height and the same lines of
    // words in every view (#280 review: the hub's legs line came only on
    // the Intercom view), counted inside this frame's rect.
    const framed = async () =>
      frame("ob-van").evaluate((g) => {
        const f = (g.querySelector("rect") as SVGRectElement).getBBox();
        const inside = [...document.querySelectorAll('[data-testid="map-row-why"]')].filter((t) => {
          const b = (t as SVGTextElement).getBBox();
          return b.y >= f.y && b.y <= f.y + f.height;
        });
        return { h: Math.round(f.height), why: inside.map((t) => t.textContent) };
      });
    const seen: { h: number; why: (string | null)[] }[] = [];
    for (const layer of ["intercom", "video", "audio"] as View[]) {
      await view(page, layer);
      await expect(frame("ob-van")).toBeVisible();
      seen.push(await framed());
    }
    expect(seen[1], "video").toEqual(seen[0]);
    expect(seen[2], "audio").toEqual(seen[0]);
    expect(seen[0].why.some((t) => /intercom links? ok/.test(t ?? "")), JSON.stringify(seen[0])).toBe(true);
    // Audio: the same frame.
    await page.goto("/#map");
    await view(page, "audio");
    await expect(frame("ob-van")).toBeVisible();
    await expect(row(VIDEO.obs)).toBeVisible();
    await expect(box(DEVICE)).toHaveCount(0);
    // Its panel lists every part with its state.
    await page.goto("/#map/machine/ob-van");
    await expect(page.getByTestId("map-machine-part")).toHaveCount(7);
    // A service is named by its app there too, and in the machine's state.
    await expect(page.locator(`[data-testid="map-machine-part"][data-part="${INTERCOM.at}"]`).getByTestId("map-machine-part-open")).toHaveText(/^intercom /);
    await expect(page.getByTestId("map-state")).not.toContainText(routed.ip);
    await expect(page.getByTestId("map-what")).toContainText(routed.ip);
    await page.unroute("**/api/video");
    await expect(row(NOSETTINGS.at)).toHaveCount(0, { timeout: 40_000 });

    // Its place taken away in its panel: it stands in no place.
    await page.goto("/#map/machine/ob-van");
    await place("ob-van").getByTestId("place-input").fill("");
    await place("ob-van").getByTestId("place-save").click();
    await expect(place("ob-van").getByTestId("place-note")).toHaveText("ob-van: no place");
    expect(await placed()).toEqual({});
    await expect(frame("ob-van")).toHaveAttribute("data-place", "");
    // With no place of its own a machine takes its first part's: the
    // camera's (kept from before it was a part). Its field says where it
    // stands, and taking that away takes the part's place, so it leaves.
    expect((await page.request.post("/api/place", { data: { device: VIDEO.cam, place: PLACE } })).status()).toBe(200);
    await page.goto("/#map/machine/ob-van");
    await expect(frame("ob-van")).toHaveAttribute("data-place", PLACE, { timeout: 30_000 });
    await expect(place("ob-van").getByTestId("place-input")).toHaveValue(PLACE);
    await place("ob-van").getByTestId("place-input").fill("");
    await place("ob-van").getByTestId("place-save").click();
    await expect(place("ob-van").getByTestId("place-note")).toHaveText("ob-van: no place");
    await expect(frame("ob-van")).toHaveAttribute("data-place", "");
    expect(await placed()).toEqual({});

    // A part joined to a machine by its name alone: the test device typed
    // into "ob-van" stands in that frame, with the services that hang from
    // it (a machine is one by its name).
    await page.goto(`/#map/device/${DEVICE}`);
    await join(DEVICE).getByTestId("machine-input").fill("ob-van");
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await join(DEVICE).getByTestId("machine-set").click();
    await expect(join(DEVICE)).toHaveAttribute("data-machine", "ob-van");
    expect(asked).toBe(`Join ${DEVICE} to the machine ob-van?`);
    expect(JSON.parse(posted[posted.length - 1])).toEqual({ parts: [DEVICE], machine: "ob-van" });
    await expect(row(DEVICE)).toHaveClass(/\bsel\b/, { timeout: 30_000 });
    await expect(row(DEVICE)).toHaveAttribute("data-drag", "ob-van");
    expect(await rows()).toEqual([VIDEO.cam, VIDEO.obs, ...underHub([...SERVICES].sort())]);
    page.once("dialog", (d) => void d.accept());
    await join(DEVICE).getByTestId("machine-out").click();
    await expect(join(DEVICE)).toHaveAttribute("data-machine", "");
    await expect(box(DEVICE)).toBeVisible({ timeout: 30_000 });

    // The camera taken out, on a confirm: its box again; the OBS box,
    // still joined to the name, is that machine alone (one row).
    await page.goto(`/#map/device/${VIDEO.cam}`);
    await expect(join(VIDEO.cam)).toHaveAttribute("data-machine", "ob-van");
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await join(VIDEO.cam).getByTestId("machine-out").click();
    await expect(join(VIDEO.cam)).toHaveAttribute("data-machine", "");
    expect(asked).toBe(`Take ${VIDEO.cam} out of the machine ob-van?`);
    expect(JSON.parse(posted[posted.length - 1])).toEqual({ parts: [VIDEO.cam], machine: "" });
    await expect(box(VIDEO.cam)).toBeVisible({ timeout: 30_000 });
    await expect(frame("ob-van")).toBeVisible();
    expect(await rows()).toEqual([VIDEO.obs]);
    await expect(box(VIDEO.obs)).toHaveCount(0);

    // Every change is in Changes, per part, with the machine before and
    // after, by the user.
    const mine = newEntries(before, await changes()).filter((e) => e.kind === "place" && e.what === "machine");
    expect(mine.every((e) => e.ok && e.user !== "")).toBe(true);
    expect(mine.map((e) => `${e.rx_device}: ${e.name_before} > ${e.name_after}`).sort()).toEqual(
      [
        `${VIDEO.cam}: null > e2e-van`,
        `${VIDEO.obs}: null > e2e-van`,
        `${VIDEO.cam}: e2e-van > ob-van`,
        `${VIDEO.obs}: e2e-van > ob-van`,
        `${DEVICE}: null > ob-van`,
        `${DEVICE}: ob-van > null`,
        `${VIDEO.cam}: ob-van > null`,
      ].sort(),
    );
    expect(posted.length).toBe(6);
    // The place that followed the machine's name is logged with it.
    const moved = newEntries(before, await changes()).filter((e) => e.kind === "place" && e.what === "place" && e.rx_device === "ob-van");
    expect(moved.map((e) => e.message)).toContain("place kept with the machine's new name (was e2e-van)");
    await page.goto("/#changes");
    await expect(page.getByTestId("change-row").filter({ hasText: `machine on the Map @ ${VIDEO.cam}` }).first()).toBeVisible({ timeout: 30_000 });
  } finally {
    await page.unroute("**/api/video");
    await clear();
    for (const device of ["e2e-van", "ob-van", VIDEO.cam, VIDEO.obs]) await page.request.post("/api/place", { data: { device, place: "" } });
  }
  expect(await joins()).toEqual([]);
  expect(await placed()).toEqual({});
  expect(msgs).toEqual([]);
});

test("a part joined to a lone box's name is one machine with it; a part its named machine holds takes no other name; a machine keeps its place when its name is taken off or its last join is taken out", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs = watchConsole(page);
  const { map, posted, changes, joins, placed, placeOf, clear, frame, row, box, rows, join } = kit(page);

  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/#map");
  await expect(box(DEVICE)).toBeVisible({ timeout: 40_000 });
  await view(page, "video");
  await expect(box(VIDEO.cam)).toBeVisible({ timeout: 90_000 });
  await clear();
  expect(await joins()).toEqual([]);
  const before = await changes();
  let asked = "";
  try {
    // One name, one machine: the test device joined to the name of a box
    // that stands alone and has no join (the camera) is one machine with
    // that box, by the name alone. The services that hang from the device
    // come with it.
    await page.goto(`/#map/device/${DEVICE}`);
    await join(DEVICE).getByTestId("machine-input").fill(VIDEO.cam);
    page.once("dialog", (d) => void d.accept());
    await join(DEVICE).getByTestId("machine-set").click();
    await expect(join(DEVICE)).toHaveAttribute("data-machine", VIDEO.cam);
    expect(JSON.parse(posted[posted.length - 1])).toEqual({ parts: [DEVICE], machine: VIDEO.cam });
    await expect(frame(VIDEO.cam)).toBeVisible({ timeout: 30_000 });
    await expect(map.locator(".node.machine")).toHaveCount(1);
    await expect(row(DEVICE)).toHaveAttribute("data-drag", VIDEO.cam);
    expect(await rows()).toEqual([VIDEO.cam, ...underHub([...SERVICES].sort())]);
    await expect(join(DEVICE)).toHaveAttribute("data-in", VIDEO.cam);
    expect(await joins()).toEqual([{ part: DEVICE, machine: VIDEO.cam }]);
    page.once("dialog", (d) => void d.accept());
    await join(DEVICE).getByTestId("machine-out").click();
    await expect(join(DEVICE)).toHaveAttribute("data-machine", "");
    await expect(box(DEVICE)).toBeVisible({ timeout: 30_000 });
    await expect(map.locator(".node.machine")).toHaveCount(0);

    // A machine's name taken off in its panel: its parts' joins are
    // cleared, and its place stays with its first part, so the box stands
    // where the machine stood.
    expect((await page.request.post("/api/machine", { data: { parts: [VIDEO.cam, VIDEO.obs], machine: "ob-van" } })).status()).toBe(200);
    expect((await page.request.post("/api/place", { data: { device: "ob-van", place: PLACE } })).status()).toBe(200);
    await page.goto("/#map/machine/ob-van");
    await expect(frame("ob-van")).toHaveAttribute("data-place", PLACE, { timeout: 30_000 });
    const named = page.locator('[data-testid="machine-name"][data-machine="ob-van"]');
    await named.getByTestId("machine-name-input").fill("");
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await named.getByTestId("machine-name-set").click();
    await expect(map.locator(".node.machine")).toHaveCount(0, { timeout: 30_000 });
    expect(asked).toBe(`Take the name off the machine ob-van? Parts: ${VIDEO.cam}, ${VIDEO.obs}.`);
    expect(JSON.parse(posted[posted.length - 1])).toEqual({ parts: [VIDEO.cam, VIDEO.obs], machine: "", was: "ob-van" });
    expect(await joins()).toEqual([]);
    expect(await placed()).toEqual({ [VIDEO.cam]: PLACE });
    // A machine stands in every view (#280), so its choice left the page
    // on the view it opened on: the camera alone is the Video view's.
    await view(page, "video");
    await expect(box(VIDEO.cam)).toHaveAttribute("data-place", PLACE, { timeout: 30_000 });
    expect((await page.request.post("/api/place", { data: { device: VIDEO.cam, place: "" } })).status()).toBe(200);

    // A part its named machine holds takes no other name (#260, the
    // join-name line): the test device, a row of the OBS machine by the
    // rig services at the node's host (the real `/api/video` answer passed
    // on with that one host), is offered that machine alone, asks nothing
    // for another name and says where the machine's name is set.
    await page.route("**/api/video", async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      for (const n of json.nodes) if (n.name === VIDEO.obs) n.host = routed.ip;
      await route.fulfill({ response, json });
    });
    await page.goto(`/#map/device/${DEVICE}`);
    await expect(join(DEVICE)).toHaveAttribute("data-in", VIDEO.obs, { timeout: 40_000 });
    await expect(join(DEVICE)).toHaveAttribute("data-held", VIDEO.obs);
    await expect(join(DEVICE).locator('[data-testid="machine-names"] option')).toHaveCount(1);
    await expect(join(DEVICE).locator('[data-testid="machine-names"] option')).toHaveAttribute("value", VIDEO.obs);
    await expect(join(DEVICE).getByTestId("machine-rename")).toHaveAttribute("href", `#map/machine/${VIDEO.obs}`);
    const sent = posted.length;
    let dialogs = 0;
    const count = () => void (dialogs += 1);
    page.on("dialog", count);
    await join(DEVICE).getByTestId("machine-input").fill("e2e-van");
    await join(DEVICE).getByTestId("machine-set").click();
    await expect(join(DEVICE).getByTestId("machine-note")).toHaveText(`${DEVICE} stays in the machine ${VIDEO.obs} whatever its join`);
    page.off("dialog", count);
    expect(dialogs).toBe(0);
    expect(posted.length).toBe(sent);
    expect(await joins()).toEqual([]);
    await expect(frame(VIDEO.obs)).toBeVisible();
    await page.unroute("**/api/video");
    await expect(row(DEVICE)).toHaveCount(0, { timeout: 40_000 });

    // The last join of a machine taken out in a part's panel: the name
    // goes with it, and the machine stands where it stood. The machine is
    // the test device and a twin at its address (the real `/api/devices`
    // answer passed on with it), with the rig services that hang from the
    // device: no name of its own (its address), so a join of the test
    // device names it; placed; the join taken out.
    await page.route("**/api/devices", async (route) => {
      const response = await route.fetch();
      const json = await response.json();
      const me = json.devices.find((d: { name: string }) => d.name === DEVICE);
      if (me) json.devices.push({ ...me, name: TWIN, channels: null, settings: null, info: null, clock: null, network: null, carriage: [] });
      await route.fulfill({ response, json });
    });
    await page.goto(`/#map/device/${DEVICE}`);
    await expect(join(DEVICE)).toHaveAttribute("data-in", routed.ip, { timeout: 40_000 });
    await expect(join(DEVICE)).toHaveAttribute("data-held", "");
    await join(DEVICE).getByTestId("machine-input").fill("e2e-van");
    page.once("dialog", (d) => void d.accept());
    await join(DEVICE).getByTestId("machine-set").click();
    await expect(join(DEVICE)).toHaveAttribute("data-machine", "e2e-van");
    // It had no name of its own: the address it went by is sent, so a
    // place kept under it would follow.
    expect(JSON.parse(posted[posted.length - 1])).toEqual({ parts: [DEVICE], machine: "e2e-van", was: routed.ip });
    await expect(frame("e2e-van")).toBeVisible({ timeout: 30_000 });
    expect((await page.request.post("/api/place", { data: { device: "e2e-van", place: PLACE } })).status()).toBe(200);
    await expect(frame("e2e-van")).toHaveAttribute("data-place", PLACE, { timeout: 30_000 });
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await join(DEVICE).getByTestId("machine-out").click();
    await expect(join(DEVICE)).toHaveAttribute("data-machine", "");
    expect(asked).toBe(`Take ${DEVICE} out of the machine e2e-van?`);
    expect(JSON.parse(posted[posted.length - 1])).toEqual({ parts: [DEVICE, TWIN, ...[...SERVICES].sort()], machine: "", was: "e2e-van" });
    await expect(frame(routed.ip)).toHaveAttribute("data-place", PLACE, { timeout: 30_000 });
    await expect(join(DEVICE)).toHaveAttribute("data-in", routed.ip);
    expect(await joins()).toEqual([]);
    expect(await placed()).toEqual({});
    expect(await placeOf(DEVICE)).toBe(PLACE);
    await page.unroute("**/api/devices");
    await expect(row(DEVICE)).toHaveCount(0, { timeout: 40_000 });

    // Every change is in Changes; a part no join named is not one.
    const mine = newEntries(before, await changes()).filter((e) => e.kind === "place");
    expect(mine.every((e) => e.ok && e.user !== "")).toBe(true);
    expect(
      mine
        .filter((e) => e.what === "machine")
        .map((e) => `${e.rx_device}: ${e.name_before} > ${e.name_after}`)
        .sort(),
    ).toEqual(
      [
        `${DEVICE}: null > ${VIDEO.cam}`,
        `${DEVICE}: ${VIDEO.cam} > null`,
        `${VIDEO.cam}: null > ob-van`,
        `${VIDEO.obs}: null > ob-van`,
        `${VIDEO.cam}: ob-van > null`,
        `${VIDEO.obs}: ob-van > null`,
        `${DEVICE}: null > e2e-van`,
        `${DEVICE}: e2e-van > null`,
      ].sort(),
    );
    expect(posted.length).toBe(5);
    // The place that stayed with a part when the machine's name went.
    const kept = mine.filter((e) => e.what === "place" && e.message.startsWith("place kept with the part")).map((e) => `${e.rx_device}: ${e.message}`);
    expect(kept.sort()).toEqual([`${VIDEO.cam}: place kept with the part (the machine's name ob-van taken off)`, `${DEVICE}: place kept with the part (the machine's name e2e-van taken off)`].sort());
  } finally {
    await page.unroute("**/api/video");
    await page.unroute("**/api/devices");
    await clear();
    for (const device of ["e2e-van", "ob-van", VIDEO.cam, VIDEO.obs]) await page.request.post("/api/place", { data: { device, place: "" } });
    // The test device's place only when this test gave it one.
    if ((await placeOf(DEVICE)) === PLACE) await page.request.post("/api/place", { data: { device: DEVICE, place: "" } });
  }
  expect(await joins()).toEqual([]);
  expect(await placed()).toEqual({});
  expect(msgs).toEqual([]);
});

test("every PC reads as a PC: a lone box joined to a new name in its panel is that machine, its head and its row, where the box stood; taken out, the lone box again where the machine stood", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs = watchConsole(page);
  const { map, posted, changes, joins, placed, placeOf, clear, frame, row, box, rows, join, place } = kit(page);
  const STAGE = "E2E stage";

  await page.setViewportSize({ width: 1600, height: 900 });
  await page.goto("/#map");
  await expect(box(DEVICE)).toBeVisible({ timeout: 40_000 });
  await clear();
  expect(await joins()).toEqual([]);
  const before = await changes();
  let asked = "";
  try {
    // The camera, a lone box on the Video view, placed in a place of its
    // own (#260: the one box dcontroller knows of a PC).
    expect((await page.request.post("/api/place", { data: { device: VIDEO.cam, place: PLACE } })).status()).toBe(200);
    await view(page, "video");
    await expect(box(VIDEO.cam)).toHaveAttribute("data-place", PLACE, { timeout: 90_000 });
    await expect(map.locator(".node.machine")).toHaveCount(0);

    // Joined in its panel to the PC's name, on a confirm: the part alone
    // is asked, with nothing to follow (the machine stands in its part's
    // place). A frame headed by that name, the camera its one row, where
    // the box stood; no box of its own any more.
    await page.goto(`/#map/device/${VIDEO.cam}`);
    await join(VIDEO.cam).getByTestId("machine-input").fill("e2e-cam");
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await join(VIDEO.cam).getByTestId("machine-set").click();
    await expect(join(VIDEO.cam)).toHaveAttribute("data-machine", "e2e-cam");
    expect(asked).toBe(`Join ${VIDEO.cam} to the machine e2e-cam?`);
    expect(JSON.parse(posted[posted.length - 1])).toEqual({ parts: [VIDEO.cam], machine: "e2e-cam" });
    await expect(frame("e2e-cam")).toBeVisible({ timeout: 30_000 });
    await expect(frame("e2e-cam").locator("text.name")).toHaveText("e2e-cam");
    expect(await rows()).toEqual([VIDEO.cam]);
    await expect(box(VIDEO.cam)).toHaveCount(0);
    await expect(frame("e2e-cam")).toHaveAttribute("data-place", PLACE);
    await expect(row(VIDEO.cam)).toHaveAttribute("data-place", PLACE);
    await expect(row(VIDEO.cam)).toHaveAttribute("data-drag", "e2e-cam");
    await expect(join(VIDEO.cam)).toHaveAttribute("data-in", "e2e-cam");
    // Its own join is all that makes it: it is held by nothing.
    await expect(join(VIDEO.cam)).toHaveAttribute("data-held", "");
    expect(await placed()).toEqual({ [VIDEO.cam]: PLACE });

    // The machine put in another place in its panel (kept under its name).
    await page.goto("/#map/machine/e2e-cam");
    await expect(place("e2e-cam")).toBeVisible({ timeout: 30_000 });
    await place("e2e-cam").getByTestId("place-input").fill(STAGE);
    await place("e2e-cam").getByTestId("place-save").click();
    await expect(place("e2e-cam").getByTestId("place-note")).toHaveText(`e2e-cam: in ${STAGE}`);
    await expect(frame("e2e-cam")).toHaveAttribute("data-place", STAGE);
    expect(await placeOf("e2e-cam")).toBe(STAGE);

    // Taken out in its panel, on a confirm: the machine goes, so the
    // request takes its name off (the row, the name it had) and the place
    // goes to the part: the lone box again, where the machine stood.
    await page.goto(`/#map/device/${VIDEO.cam}`);
    page.once("dialog", (d) => {
      asked = d.message();
      void d.accept();
    });
    await join(VIDEO.cam).getByTestId("machine-out").click();
    await expect(join(VIDEO.cam)).toHaveAttribute("data-machine", "");
    expect(asked).toBe(`Take ${VIDEO.cam} out of the machine e2e-cam?`);
    expect(JSON.parse(posted[posted.length - 1])).toEqual({ parts: [VIDEO.cam], machine: "", was: "e2e-cam" });
    await expect(box(VIDEO.cam)).toBeVisible({ timeout: 30_000 });
    await expect(map.locator(".node.machine")).toHaveCount(0);
    await expect(box(VIDEO.cam)).toHaveAttribute("data-place", STAGE);
    expect(await joins()).toEqual([]);
    expect(await placed()).toEqual({ [VIDEO.cam]: STAGE });

    // The test device, the one Dante box of its PC, joined the same way on
    // the Audio view: the machine of that name, the device its row and the
    // rig services that hang from it its rows too.
    await page.goto(`/#map/device/${DEVICE}`);
    await join(DEVICE).getByTestId("machine-input").fill("e2e-pc");
    page.once("dialog", (d) => void d.accept());
    await join(DEVICE).getByTestId("machine-set").click();
    await expect(join(DEVICE)).toHaveAttribute("data-machine", "e2e-pc");
    // Only its own join makes it a machine: held by nothing, so its field
    // takes any name.
    await expect(join(DEVICE)).toHaveAttribute("data-in", "e2e-pc", { timeout: 30_000 });
    await expect(join(DEVICE)).toHaveAttribute("data-held", "");
    await page.goto("/#map");
    await view(page, "audio");
    await expect(frame("e2e-pc")).toBeVisible({ timeout: 30_000 });
    expect(await rows()).toEqual(underHub([...SERVICES].sort()));
    await expect(box(DEVICE)).toHaveCount(0);
    await page.goto(`/#map/device/${DEVICE}`);
    page.once("dialog", (d) => void d.accept());
    await join(DEVICE).getByTestId("machine-out").click();
    await expect(join(DEVICE)).toHaveAttribute("data-machine", "");
    await expect(box(DEVICE)).toBeVisible({ timeout: 30_000 });
    await expect(map.locator(".node.machine")).toHaveCount(0);

    // Every change is in Changes, per part, and the place that went to the
    // part with the name.
    const mine = newEntries(before, await changes()).filter((e) => e.kind === "place");
    expect(mine.every((e) => e.ok && e.user !== "")).toBe(true);
    expect(
      mine
        .filter((e) => e.what === "machine")
        .map((e) => `${e.rx_device}: ${e.name_before} > ${e.name_after}`)
        .sort(),
    ).toEqual([`${VIDEO.cam}: null > e2e-cam`, `${VIDEO.cam}: e2e-cam > null`, `${DEVICE}: null > e2e-pc`, `${DEVICE}: e2e-pc > null`].sort());
    const kept = mine.filter((e) => e.what === "place" && e.message.startsWith("place kept with the part")).map((e) => `${e.rx_device}: ${e.message}`);
    expect(kept).toEqual([`${VIDEO.cam}: place kept with the part (the machine's name e2e-cam taken off)`]);
    expect(posted.length).toBe(4);
  } finally {
    await clear();
    for (const device of ["e2e-cam", "e2e-pc", VIDEO.cam]) await page.request.post("/api/place", { data: { device, place: "" } });
  }
  expect(await joins()).toEqual([]);
  expect(await placed()).toEqual({});
  expect(msgs).toEqual([]);
});
