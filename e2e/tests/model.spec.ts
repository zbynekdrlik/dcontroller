import { test, expect, type ConsoleMessage, type Locator, type Page } from "@playwright/test";
import { INTERCOM, SERVICE, VDISPLAY, VIDEO, scrollTo, pointAt } from "../env";

// The Map's one interaction model (#213, owner 8.12.2026): every kind of
// box (Dante device, absent device, ASIO side, video node, rig service,
// leg box) and every kind of line (Dante, bridge, video, leg) is dragged,
// chosen, let go, labelled, drawn and given its panel by the same rules,
// in all three views (Audio, Video, Intercom).
const DEVICE = "dc-e2e-device";
const BRIDGE = "dc-e2e-bridge";
// A source no device on the network has: its box is an absent device.
const GONE = "dc-e2e-model-gone";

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

// A box's middle on the screen; the drawing is replaced on every change,
// so a box can be gone for a moment.
async function middleOf(l: Locator): Promise<{ x: number; y: number }> {
  for (let i = 0; i < 50; i++) {
    const b = await l.locator("rect").first().boundingBox().catch(() => null);
    if (b) return { x: b.x + b.width / 2, y: b.y + b.height / 2 };
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error("the box is not on the map");
}

// A free point of the drawing on the screen: the drawing itself is on top
// there, no box, line or label (the drawing can be higher than the window,
// #345, so a corner of it can be off the screen).
async function free(page: Page): Promise<{ x: number; y: number }> {
  for (let i = 0; i < 50; i++) {
    const at = await page
      .getByTestId("map")
      .locator("svg.map")
      .evaluate((svg) => {
        const b = svg.getBoundingClientRect();
        for (let y = Math.min(b.bottom, innerHeight) - 24; y > Math.max(b.top, 0); y -= 12) {
          for (let x = Math.max(b.left, 0) + 4; x < Math.min(b.right, innerWidth) - 4; x += 24) {
            if (document.elementFromPoint(x, y) === svg) return { x, y };
          }
        }
        return null;
      })
      .catch(() => null);
    if (at) return at;
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error("no free point on the drawing");
}

// A point on a line itself (a curve's box has its centre off the curve)
// where nothing else lies over it (labels lie over every line, #206): the
// middle first, then along it.
async function lineMiddle(line: Locator): Promise<{ x: number; y: number }> {
  for (let i = 0; i < 50; i++) {
    const at = await line
      .locator("path.hit")
      .evaluate((p) => {
        const path = p as SVGPathElement;
        const edge = path.closest("[data-edge]")!;
        const len = path.getTotalLength();
        const m = path.getScreenCTM()!;
        for (const t of [0.5, 0.42, 0.58, 0.34, 0.66, 0.26, 0.74, 0.18, 0.82]) {
          const pt = path.getPointAtLength(len * t);
          const x = pt.x * m.a + pt.y * m.c + m.e;
          const y = pt.x * m.b + pt.y * m.d + m.f;
          if (document.elementFromPoint(x, y)?.closest("[data-edge]") === edge) return { x, y };
        }
        return null;
      })
      .catch(() => null);
    if (at) return at;
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error("no free point on the line");
}

async function boxOf(l: Locator) {
  for (let i = 0; i < 50; i++) {
    const b = await l.boundingBox().catch(() => null);
    if (b) return b;
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error("not on the page");
}

// The panel under the map has the same parts, in the same order, for
// every choice: title, state, what, figures, (chart), (meters, #221),
// tables (under a closed "Details", #221), actions.
async function onePanel(page: Page, what: string) {
  const d = page.getByTestId("map-detail");
  await expect(d, what).toBeVisible();
  for (const id of ["map-title", "map-state", "map-what", "map-tiles", "map-tables", "map-actions"]) {
    await expect(d.getByTestId(id), `${what}: ${id}`).toHaveCount(1);
  }
  await expect(d.getByTestId("map-title"), what).not.toHaveText("");
  const order = await d.evaluate((root) => {
    const ids = ["map-title", "map-state", "map-what", "map-tiles", "map-chart", "map-meters", "map-details", "map-actions"];
    // The parts there for this choice, each after the one before it.
    const els = ids.map((id) => [id, root.querySelector(`[data-testid="${id}"]`)] as const).filter(([, e]) => e);
    const bad: string[] = [];
    for (let i = 1; i < els.length; i++) {
      const [ia, a] = els[i - 1];
      const [ib, b] = els[i];
      if (!(a!.compareDocumentPosition(b!) & Node.DOCUMENT_POSITION_FOLLOWING)) bad.push(`${ia} after ${ib}`);
    }
    return bad;
  });
  expect(order, what).toEqual([]);
  // Each part holds something for this kind: words, figures (or the wait
  // for them), a table (or "No connection."), an action.
  await expect(d.getByTestId("map-what"), what).not.toHaveText("");
  await expect(d.getByTestId("map-tiles").locator(".fig, [data-testid=map-wait]").first(), what).toBeAttached({ timeout: 15_000 });
  await expect(d.getByTestId("map-tables").locator("table, [data-testid=map-dev-none], [data-testid=svc-gone]").first(), what).toBeAttached({ timeout: 15_000 });
  // The tables are there, folded (#221: "Details" closed by default).
  await expect(d.getByTestId("map-details"), what).not.toHaveAttribute("open");
  await expect(d.getByTestId("map-actions").locator(".act, [data-testid=place-edit], [data-testid=svc-form]").first(), what).toBeAttached({ timeout: 15_000 });
}

// The chosen thing is the only one drawn as chosen; with nothing chosen,
// nothing is.
async function chosenDrawn(page: Page): Promise<string[]> {
  return page
    .getByTestId("map")
    .locator("svg.map .sel")
    .evaluateAll((es) => es.map((e) => e.getAttribute("data-node") ?? e.getAttribute("data-edge") ?? "?"));
}

const scrollY = (page: Page) => page.evaluate(() => window.scrollY);

test("every kind of box is chosen and let go the same way, its panel has one layout, and the page never scrolls by itself", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs = watchConsole(page);
  const subscribe = (source: { channel: string; device: string } | null) =>
    page.request.post("/api/subscription", { data: { rx_device: DEVICE, rx_channel: 3, source } });
  // A short window: the panel under the map makes the page scroll.
  await page.setViewportSize({ width: 1280, height: 720 });
  await expect
    .poll(async () => (await page.request.get("/api/video").then((r) => r.json())).nodes.some((n: any) => n.name === VIDEO.cam && !n.error), { timeout: 90_000 })
    .toBe(true);
  await expect
    .poll(async () => ((await page.request.get("/api/services").then((r) => r.json())) as any[]).filter((s) => s.health).length, { timeout: 30_000 })
    .toBe(4);
  try {
    expect((await subscribe({ channel: "Mic", device: GONE })).status()).toBe(200);
    await page.goto("/#map");
    const map = page.getByTestId("map");
    const node = (name: string) => map.locator(`[data-testid="map-node"][data-node="${name}"]`);
    await expect(node(GONE)).toHaveClass(/\bmissing\b/, { timeout: 40_000 });

    // Each kind, in the view it belongs to, with the hash its click gives.
    // `drawn`: what the drawing marks chosen — the box itself, or for a
    // leg's own box its leg (the line and its label).
    const legPhone = `#map/leg/${encodeURIComponent(INTERCOM.at)}/phone`;
    // `moves`: the name its place field (in the panel's actions) sets, the
    // one its drag moves.
    const boxes: { kind: string; view: View; name: string; hash: RegExp; drawn: string[]; moves: string }[] = [
      { kind: "Dante device", view: "audio", name: DEVICE, hash: new RegExp(`#map/device/${DEVICE}$`), drawn: [DEVICE], moves: DEVICE },
      { kind: "absent device", view: "audio", name: GONE, hash: new RegExp(`#map/device/${GONE}$`), drawn: [GONE], moves: GONE },
      { kind: "ASIO side", view: "audio", name: "SoundGrid", hash: new RegExp(`#map/asio/${BRIDGE}$`), drawn: ["SoundGrid"], moves: BRIDGE },
      { kind: "video node", view: "video", name: VIDEO.cam, hash: new RegExp(`#map/device/${VIDEO.cam}$`), drawn: [VIDEO.cam], moves: VIDEO.cam },
      { kind: "rig service", view: "video", name: VDISPLAY.at, hash: new RegExp(`#map/service/${encodeURIComponent(VDISPLAY.at)}$`), drawn: [VDISPLAY.at], moves: VDISPLAY.at },
      { kind: "intercom hub", view: "intercom", name: INTERCOM.at, hash: new RegExp(`#map/service/${encodeURIComponent(INTERCOM.at)}$`), drawn: [INTERCOM.at], moves: DEVICE },
      { kind: "leg box", view: "intercom", name: INTERCOM.phone, hash: new RegExp(`${legPhone}$`), drawn: [legPhone, legPhone], moves: DEVICE },
    ];
    for (const b of boxes) {
      await view(page, b.view);
      const box = node(b.name);
      await expect(box, b.kind).toHaveCount(1, { timeout: 30_000 });
      // Nothing chosen: nothing drawn as chosen.
      await expect.poll(() => chosenDrawn(page), { message: `${b.kind}: before` }).toEqual([]);
      await scrollTo(box);
      const before = await scrollY(page);
      const at = await middleOf(box);
      await page.mouse.click(at.x, at.y);
      await expect(page, b.kind).toHaveURL(b.hash);
      await onePanel(page, b.kind);
      // Its actions hold its place field, for the name its drag moves.
      await expect(page.getByTestId("map-actions").getByTestId("place-edit"), b.kind).toHaveAttribute("data-device", b.moves);
      await page.waitForTimeout(700);
      expect(await scrollY(page), `${b.kind}: the page stays where it is`).toBe(before);
      // Drawn as chosen: that box only, or for a leg's own box its leg.
      await expect.poll(() => chosenDrawn(page), { message: `${b.kind}: drawn chosen` }).toEqual(b.drawn);
      // A second click on it lets go.
      const again = await middleOf(box);
      await page.mouse.click(again.x, again.y);
      await expect(page, `${b.kind}: second click`).toHaveURL(/#map$/);
      await expect.poll(() => chosenDrawn(page), { message: `${b.kind}: let go` }).toEqual([]);
      expect(await scrollY(page), `${b.kind}: let go, no scroll`).toBe(before);
      // A click beside lets go too.
      const third = await middleOf(box);
      await page.mouse.click(third.x, third.y);
      await expect(page, b.kind).toHaveURL(b.hash);
      const beside = await free(page);
      await page.mouse.click(beside.x, beside.y);
      await expect(page, `${b.kind}: click beside`).toHaveURL(/#map$/);
    }

    // A box shows only in its own view, plus as the end of a line drawn
    // there: no rig service, video node or leg box on the Audio view; no
    // Dante device on the Video view (none ends a video line here).
    await view(page, "audio");
    await expect(map.locator("g.node.service, g.node.video, g.node.leg")).toHaveCount(0);
    await view(page, "video");
    await expect(map.locator("g.node.video").first()).toBeVisible({ timeout: 30_000 });
    await expect(map.locator("g.node:not(.video):not(.service):not(.leg)")).toHaveCount(0);
    await expect(node(SERVICE.at)).toHaveCount(1);
    await expect(node(INTERCOM.at)).toHaveCount(0);
    await view(page, "intercom");
    await expect(map.locator("g.node")).toHaveCount(5, { timeout: 30_000 });
    await expect(node(VDISPLAY.at)).toHaveCount(0);

    // One look: every box the same frame; nothing dashed; a box with no
    // trouble of its own (and not chosen, pointed at or looked for) has the
    // one fill and the one stroke every other such box has.
    await page.mouse.move(2, 2);
    const plain = new Set<string>();
    const fills = new Set<string>();
    const kinds = new Set<string>();
    for (const v of ["audio", "video", "intercom"] as View[]) {
      await view(page, v);
      const looks = await map.locator("svg.map g.node > rect").evaluateAll((es) =>
        es.map((e) => {
          const c = getComputedStyle(e);
          const g = e.parentElement!;
          const own = ["warn", "bad", "sel", "rel", "hit"].some((k) => g.classList.contains(k));
          const kind = ["missing", "asio", "video", "service", "leg"].find((k) => g.classList.contains(k)) ?? "device";
          return { dash: c.strokeDasharray, rx: e.getAttribute("rx"), own, kind, fill: c.fill, look: `${c.fill}|${c.stroke}|${c.strokeWidth}` };
        }),
      );
      expect(new Set(looks.map((l) => l.dash)), v).toEqual(new Set(["none"]));
      expect(new Set(looks.map((l) => l.rx)), v).toEqual(new Set(["10"]));
      for (const l of looks) {
        fills.add(l.fill);
        kinds.add(l.kind);
      }
      for (const l of looks.filter((l) => !l.own)) plain.add(l.look);
    }
    // Every kind was compared: one fill for every box (trouble is only the
    // stroke's colour; the suite's Dante devices are in trouble, their
    // dsync clocks are not locked here), one stroke for every plain box.
    expect([...kinds].sort()).toEqual(["asio", "device", "leg", "missing", "service", "video"]);
    expect([...fills]).toHaveLength(1);
    expect([...plain]).toHaveLength(1);
  } finally {
    await subscribe(null);
  }
  expect(msgs).toEqual([]);
});

test("every kind of box is dragged to a place; an attached one moves the box it stands under; the place is the same in every view", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs = watchConsole(page);
  const places = async (): Promise<Record<string, string>> =>
    Object.fromEntries(((await page.request.get("/api/places").then((r) => r.json())).places as any[]).map((p) => [p.device, p.place]));
  const kept = await places();
  const subscribe = (source: { channel: string; device: string } | null) =>
    page.request.post("/api/subscription", { data: { rx_device: DEVICE, rx_channel: 3, source } });
  await page.setViewportSize({ width: 1600, height: 900 });
  // Who moves for each kind: itself, or the box it stands under.
  const drags: { kind: string; view: View; name: string; moves: string }[] = [
    { kind: "Dante device", view: "audio", name: DEVICE, moves: DEVICE },
    { kind: "absent device", view: "audio", name: GONE, moves: GONE },
    { kind: "ASIO side", view: "audio", name: "SoundGrid", moves: BRIDGE },
    { kind: "video node", view: "video", name: VIDEO.cam, moves: VIDEO.cam },
    // Its PC (the test device) has no line on the Video view: it stands
    // alone there, placed by its own name.
    { kind: "rig service", view: "video", name: VDISPLAY.at, moves: VDISPLAY.at },
    // Under the test device on the Intercom view (a leg's end): moves it.
    { kind: "intercom hub", view: "intercom", name: INTERCOM.at, moves: DEVICE },
    { kind: "leg box", view: "intercom", name: INTERCOM.phone, moves: DEVICE },
  ];
  const touched = [...new Set(drags.map((d) => d.moves))];
  try {
    expect((await subscribe({ channel: "Mic", device: GONE })).status()).toBe(200);
    await page.goto("/#map");
    const map = page.getByTestId("map");
    const node = (name: string) => map.locator(`[data-testid="map-node"][data-node="${name}"]`);
    await expect(node(GONE)).toBeVisible({ timeout: 40_000 });
    for (const [i, d] of drags.entries()) {
      await view(page, d.view);
      // The first drag gave the rig a place: the absent device has none, so
      // its chip draws it (#345).
      if (d.name === GONE) await page.getByTestId("map-reveal-offline").click();
      const box = node(d.name);
      await expect(box, d.kind).toHaveCount(1, { timeout: 30_000 });
      await expect(box, d.kind).toHaveAttribute("data-drag", d.moves);
      const place = `K${i} ${d.kind}`.slice(0, 40);
      const from = await middleOf(box);
      page.once("dialog", (dlg) => dlg.accept(place));
      await page.mouse.move(from.x, from.y);
      await page.mouse.down();
      await page.mouse.move(from.x + 30, from.y + 10, { steps: 4 });
      await expect(page.getByTestId("map-new-place"), d.kind).toBeVisible();
      await expect(page.locator(".map-drag-ghost"), d.kind).toHaveText(d.moves);
      const t = (await page.getByTestId("map-new-place").boundingBox())!;
      await page.mouse.move(t.x + t.width / 2, t.y + t.height / 2, { steps: 8 });
      await page.mouse.up();
      await expect.poll(async () => (await places())[d.moves], { message: d.kind }).toBe(place);
      // A drag is no click: nothing chosen.
      await expect(page, d.kind).toHaveURL(/#map$/);
      // The box now stands in that place's area.
      await expect(box, d.kind).toHaveAttribute("data-place", place, { timeout: 30_000 });
    }
    // Every view lays out by places now, even one whose boxes have none.
    for (const v of ["audio", "video", "intercom"] as View[]) {
      await view(page, v);
      await expect(map.locator('[data-testid="map-area"]').first(), v).toBeVisible({ timeout: 30_000 });
      await expect(map.locator(".col-title", { hasText: "sends" }), v).toHaveCount(0);
    }
    // One place per name, the same in every view: the test device's place
    // on the Audio view is the one the Intercom drags gave it.
    const now = await places();
    await view(page, "audio");
    await expect(node(DEVICE)).toHaveAttribute("data-place", now[DEVICE]);
    await view(page, "intercom");
    await expect(node(DEVICE)).toHaveAttribute("data-place", now[DEVICE]);
  } finally {
    for (const name of touched) {
      await page.request.post("/api/place", { data: { device: name, place: kept[name] ?? "" } });
    }
    await subscribe(null);
  }
  expect(msgs).toEqual([]);
});

test("every kind of line is chosen and let go the same way, carries its latency or no label, and is solid", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs = watchConsole(page);
  await page.setViewportSize({ width: 1280, height: 720 });
  await expect
    .poll(async () => (await page.request.get("/api/video").then((r) => r.json())).connections.some((c: any) => c.id === VIDEO.conn && c.direction === "in"), { timeout: 90_000 })
    .toBe(true);
  await expect
    .poll(async () => ((await page.request.get("/api/services").then((r) => r.json())) as any[]).find((s) => s.id === INTERCOM.at)?.status?.links?.length ?? 0, { timeout: 30_000 })
    .toBe(4);
  await page.goto("/#map");
  const map = page.getByTestId("map");
  const leg = (id: string) => `#map/leg/${encodeURIComponent(INTERCOM.at)}/${id}`;
  const lines: { kind: string; view: View; hash: string }[] = [
    { kind: "Dante line", view: "audio", hash: `#map/link/${DEVICE}/${DEVICE}` },
    { kind: "bridge line", view: "audio", hash: `#map/bridge/${BRIDGE}/to-asio` },
    { kind: "video line", view: "video", hash: `#map/video/${encodeURIComponent(VIDEO.conn)}` },
    { kind: "leg line", view: "intercom", hash: leg("desk") },
  ];
  for (const l of lines) {
    await view(page, l.view);
    const line = map.locator(`[data-testid="map-edge"][data-edge="${l.hash}"]`);
    await expect(line, l.kind).toHaveCount(1, { timeout: 40_000 });
    await scrollTo(line);
    const before = await scrollY(page);
    const at = await lineMiddle(line);
    await page.mouse.click(at.x, at.y);
    await expect(page, l.kind).toHaveURL(new RegExp(`${l.hash.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}$`));
    await expect(line, l.kind).toHaveClass(/\bsel\b/);
    await onePanel(page, l.kind);
    await page.waitForTimeout(700);
    expect(await scrollY(page), `${l.kind}: the page stays where it is`).toBe(before);
    // A second click on the chosen line lets go.
    const again = await lineMiddle(line);
    await page.mouse.click(again.x, again.y);
    await expect(page, `${l.kind}: second click`).toHaveURL(/#map$/);
    await expect.poll(() => chosenDrawn(page), { message: `${l.kind}: let go` }).toEqual([]);
    expect(await scrollY(page), l.kind).toBe(before);
  }
  // A leg's panel is the leg's: no settings form of its service there.
  await view(page, "intercom");
  const legLine = map.locator(`[data-testid="map-edge"][data-edge="${leg("phone")}"]`);
  const at = await lineMiddle(legLine);
  await page.mouse.click(at.x, at.y);
  await expect(page).toHaveURL(new RegExp(`/${"phone"}$`));
  await expect(page.getByTestId("map-detail").getByTestId("svc-form")).toHaveCount(0);
  await expect(page.getByTestId("map-detail").getByTestId("map-tiles")).toContainText("40.5 ms");
  await page.mouse.click(at.x, at.y);
  await expect(page).toHaveURL(/#map$/);

  // Every view: at rest a line's label says only what is wrong, a good one
  // has none (#345); pointed at, its latency in ms, none when it is not
  // known; never a dash; every line solid but one not measured.
  for (const v of ["audio", "video", "intercom"] as View[]) {
    await view(page, v);
    // Attached, not "visible": a straight line's box has no height.
    await expect(map.locator('[data-testid="map-edge"]').first(), v).toBeAttached({ timeout: 30_000 });
    const seen = await map.evaluate((root) => {
      const out: { edge: string; state: string; dash: string; label: string | null }[] = [];
      for (const e of root.querySelectorAll('[data-testid="map-edge"]')) {
        const hash = e.getAttribute("data-edge")!;
        const lbl = root.querySelector(`[data-testid="map-label"][data-edge="${CSS.escape(hash)}"] text`);
        out.push({
          edge: hash,
          state: e.getAttribute("data-state")!,
          dash: getComputedStyle(e.querySelector("path.line")!).strokeDasharray,
          label: lbl ? lbl.textContent : null,
        });
      }
      return out;
    });
    expect(seen.length, v).toBeGreaterThan(0);
    for (const s of seen) {
      expect(s.dash === "none" || s.state === "unknown", `${v} ${s.edge}: ${s.dash}`).toBe(true);
      if (s.state !== "unknown") expect(s.dash, `${v} ${s.edge}`).toBe("none");
      if (s.label !== null) {
        expect(s.label, `${v} ${s.edge}`).not.toContain("–");
        expect(s.state, `${v} ${s.edge}: ${s.label}`).not.toBe("ok");
        expect(s.label, `${v} ${s.edge}`).not.toMatch(/ ms\b/);
      }
    }
    if (v === "intercom") {
      // A leg that names its latency says it; one that does not, nothing.
      for (const [id, says] of [["cam", "12 ms"], ["phone", "40.5 ms"], ["desk", null], ["screen", null]] as const) {
        await pointAt(page, map.locator(`[data-testid="map-edge"][data-edge="${leg(id)}"]`));
        await expect(map.locator('[data-testid="map-edge"].hov')).toHaveAttribute("data-edge", leg(id));
        const label = map.locator(`[data-testid="map-label"][data-edge="${leg(id)}"] text`);
        if (says) await expect(label).toHaveText(says);
        else await expect(label).toHaveCount(0);
      }
    }
    if (v === "video") {
      const line = seen.find((s) => s.edge.includes("video"))!.edge;
      await pointAt(page, map.locator(`[data-testid="map-edge"][data-edge="${line}"]`));
      await expect(map.locator(`[data-testid="map-label"][data-edge="${line}"] text`)).toHaveText(/^\d+(\.\d+)? ms/);
    }
  }
  expect(msgs).toEqual([]);
});

test("the status strip never cuts its text and pushes the page down when it wraps", async ({ page }) => {
  const msgs = watchConsole(page);
  for (const width of [1280, 1600, 1100]) {
    await page.setViewportSize({ width, height: 800 });
    await page.goto("/#map");
    const strip = page.getByTestId("map-tiles-top");
    // The clock comes with its own poll: the suite's second dsync node has
    // nothing behind it, so the strip always says it.
    await expect(strip.getByTestId("tile-clock")).toBeVisible({ timeout: 30_000 });
    await expect(strip.getByTestId("tile-event")).toBeVisible({ timeout: 30_000 });
    const cut = await strip.locator(".tile").evaluateAll((ts) =>
      ts.flatMap((t) =>
        [t, ...t.querySelectorAll(".tile-title, .tile-value")]
          .filter((e) => e.scrollWidth > e.clientWidth + 1)
          .map((e) => `${t.getAttribute("data-testid")}: ${(e as HTMLElement).innerText}`),
      ),
    );
    expect(cut, `${width} px`).toEqual([]);
    // Nothing under it is covered: the bar starts below the strip.
    const s = (await strip.boundingBox())!;
    const bar = (await page.locator(".bar").first().boundingBox())!;
    expect(bar.y, `${width} px`).toBeGreaterThanOrEqual(s.y + s.height - 1);
    // Every tile inside the window.
    const right = await strip.locator(".tile").evaluateAll((ts) => Math.max(...ts.map((t) => t.getBoundingClientRect().right)));
    expect(right, `${width} px`).toBeLessThanOrEqual(width);
  }
  expect(msgs).toEqual([]);
});

test("a rig service's group of items is a table: a row per item, its fields side by side, saved as one confirmed change", async ({ page }) => {
  test.setTimeout(180_000);
  const msgs = watchConsole(page);
  const hub = (path: string) => fetch(`http://${INTERCOM.at}${path}`, { method: "POST" });
  await hub("/_test/reset");
  try {
    await page.setViewportSize({ width: 1600, height: 900 });
    await page.goto(`/#map/service/${encodeURIComponent(INTERCOM.at)}`);
    await expect(page.getByTestId("map-layer-intercom")).toHaveAttribute("aria-pressed", "true", { timeout: 30_000 });
    const form = page.getByTestId("svc-form");
    const table = form.locator('[data-testid="svc-table"]');
    await expect(table).toHaveCount(1, { timeout: 30_000 });
    // The group's title once, as the section's head; no breadcrumbs.
    await expect(form.getByTestId("svc-section-head")).toContainText(["Hlasitosti v slúchadlách strihačov", "Pípanie v slúchadlách"]);
    await expect(form).not.toContainText("›");
    // A row per item, the item's name as its head, its fields side by side.
    const rows = table.locator("tbody tr");
    await expect(rows).toHaveCount(12);
    await expect(table.locator("thead th")).toHaveText(["", "dB", "Stlmené"]);
    const cam1 = rows.filter({ has: page.getByRole("rowheader", { name: "Kamera 1", exact: true }) });
    const db = cam1.locator('[data-testid="svc-input"][data-path="levels.cam1.db"]');
    const muted = cam1.locator('[data-testid="svc-input"][data-path="levels.cam1.muted"]');
    await expect(db).toHaveValue("-5.5");
    await expect(db).toHaveAttribute("type", "number");
    await expect(cam1).toContainText("dB");
    await expect(muted).toHaveAttribute("type", "checkbox");
    await expect(muted).not.toBeChecked();
    // A change of two fields of one row: one confirmed save, logged.
    await db.fill("-3");
    await db.blur();
    await muted.check();
    await page.getByTestId("svc-save").click();
    await expect(page.getByTestId("svc-change")).toHaveText([
      "Hlasitosti v slúchadlách strihačov › Kamera 1: -5.5 → -3",
      "Hlasitosti v slúchadlách strihačov › Kamera 1 › Stlmené: false → true",
    ]);
    await page.getByTestId("svc-confirm-save").click();
    await expect(page.getByTestId("svc-note")).toBeVisible({ timeout: 15_000 });
    const config = await (await fetch(`http://${INTERCOM.at}/api/config`)).json();
    expect(config.levels.cam1).toEqual({ db: -3, muted: true });
    const log = await page.request.get("/api/changes").then((r) => r.json());
    expect(log.some((e: any) => e.kind === "service" && e.ok && JSON.stringify(e).includes("cam1"))).toBe(true);
  } finally {
    await hub("/_test/reset");
  }
  expect(msgs).toEqual([]);
});

// "no place set" in sub-columns by its own lines (#213, main session's live
// read of v0.1.145): with a place on the rig (here only the bridge's, an
// Audio box), the Video and Intercom views stand every box in "no place
// set"; a box fed from another box there stands one sub-column right of
// it, so no line there leaves its column's edge and curls back into it.
test("no place set stands its boxes in sub-columns by their lines: no line curls back into its column", async ({ page }) => {
  test.setTimeout(180_000);
  const msgs = watchConsole(page);
  const places = async (): Promise<Record<string, string>> =>
    Object.fromEntries(((await page.request.get("/api/places").then((r) => r.json())).places as any[]).map((p) => [p.device, p.place]));
  const kept = await places();
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect
    .poll(async () => (await page.request.get("/api/video").then((r) => r.json())).nodes.some((n: any) => n.name === VIDEO.obs && !n.error), { timeout: 90_000 })
    .toBe(true);
  try {
    expect((await page.request.post("/api/place", { data: { device: BRIDGE, place: "T213 rack" } })).status()).toBe(200);
    await page.goto("/#map");
    const map = page.getByTestId("map");
    const node = (name: string) => map.locator(`[data-testid="map-node"][data-node="${name}"]`);
    // Each view: the boxes that must be there, the lines inside "no place
    // set" it must have at least.
    const views: { v: View; boxes: string[]; lines: number }[] = [
      { v: "video", boxes: [VIDEO.cam, VIDEO.obs], lines: 1 },
      { v: "intercom", boxes: [DEVICE, INTERCOM.phone, VIDEO.cam], lines: 4 },
    ];
    for (const { v, boxes, lines } of views) {
      await view(page, v);
      for (const b of boxes) await expect(node(b).first(), `${v} ${b}`).toBeAttached({ timeout: 30_000 });
      // Every line whose two boxes are in "no place set": where its path
      // starts and ends; every box's frame. Read in one go (the drawing is
      // replaced on every change).
      const read = () =>
        map.locator("svg.map").evaluate((svg) => {
          const place = new Map<string, string>();
          for (const n of svg.querySelectorAll("g.node")) place.set(n.getAttribute("data-node")!, n.getAttribute("data-place") ?? "?");
          const curls: string[] = [];
          let checked = 0;
          for (const e of svg.querySelectorAll('g.edge[data-testid="map-edge"]')) {
            const [from, to] = [e.getAttribute("data-from")!, e.getAttribute("data-to")!];
            if (from === to || place.get(from) !== "" || place.get(to) !== "") continue;
            const nums = (e.querySelector("path.line")!.getAttribute("d") ?? "").match(/-?\d+(\.\d+)?/g)!.map(Number);
            const [x1, x2] = [nums[0], nums[nums.length - 2]];
            checked += 1;
            if (Math.abs(x1 - x2) <= 1) curls.push(`${from} → ${to} (${x1})`);
          }
          const frames = [...svg.querySelectorAll("g.node > rect")].map((r) => {
            const b = (r as SVGGraphicsElement).getBBox();
            return { name: r.parentElement!.getAttribute("data-node")!, x: b.x, y: b.y, w: b.width, h: b.height };
          });
          const overlaps: string[] = [];
          for (let i = 0; i < frames.length; i++)
            for (let k = i + 1; k < frames.length; k++) {
              const [a, b] = [frames[i], frames[k]];
              if (a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h) overlaps.push(`${a.name} / ${b.name}`);
            }
          return { checked, curls, overlaps };
        });
      await expect.poll(async () => (await read()).checked, { message: v, timeout: 30_000 }).toBeGreaterThanOrEqual(lines);
      const r = await read();
      expect(r.curls, v).toEqual([]);
      expect(r.overlaps, v).toEqual([]);
    }
  } finally {
    await page.request.post("/api/place", { data: { device: BRIDGE, place: kept[BRIDGE] ?? "" } });
  }
  expect(msgs).toEqual([]);
});
