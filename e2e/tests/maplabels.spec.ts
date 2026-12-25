import { test, expect, type ConsoleMessage, type Locator, type Page } from "@playwright/test";
import { pointAt, problem, scrollTo } from "../env";

// Owner, 25.12.2026 (#345): a latency shows only while its line (or lines)
// is brought forward. At rest a good line says nothing, one in trouble only
// what is wrong; the line pointed at or chosen, and every line of the box
// pointed at or chosen, says its latency, off every box and every other
// label (#206). Lines that end in one arrow and say the same share one
// label (`data-group`).
//
// The suite's namespace is a small rig. The dense one is the server's real
// /api/devices answer passed on with 16 more devices, each subscribed to
// the next 5 (80 more lines), and its real /api/links answer with a figure
// for each of them (the test device's own, renamed); one of them has late
// packets. The page's own wasm lays them out and places the labels.
const DEVICE = "dc-e2e-device";
const N = 16;
const K = 5;
const name = (i: number) => `dc-e2e-rig-${String(i).padStart(2, "0")}`;
// The one line in trouble: rig-01 → rig-00.
const BAD = { from: name(1), to: name(0) };

function watch(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

const map = (page: Page) => page.getByTestId("map");
// A line's label: its own layer over the lines (#206), naming its line.
const label = (page: Page, from: string, to: string) =>
  map(page).locator(`[data-testid="map-label"][data-edge="#map/link/${from}/${to}"]`);

// Lines and whether each has its label (its own or its group's), read in one
// go: the drawing is replaced whenever its data or the pointed box changes.
async function lines(page: Page): Promise<{ from: string; to: string; label: boolean }[]> {
  return map(page)
    .locator("svg.map")
    .evaluate((svg) => {
      const kept = new Set([...svg.querySelectorAll('[data-testid="map-label"]')].map((l) => l.getAttribute("data-edge")));
      const group = (e: Element) => e.querySelector("path.hit")!.getAttribute("data-group");
      const edges = [...svg.querySelectorAll('[data-testid="map-edge"]')];
      const said = new Set(edges.filter((e) => kept.has(e.getAttribute("data-edge"))).map(group));
      return edges.map((e) => ({
        from: e.getAttribute("data-from") ?? "",
        to: e.getAttribute("data-to") ?? "",
        label: said.has(group(e)),
      }));
    });
}

async function measured(page: Page) {
  await expect
    .poll(async () => (await page.request.get("/api/links").then((r) => r.json())).links.some((l: any) => l.from === DEVICE && l.to === DEVICE), {
      timeout: 40_000,
    })
    .toBe(true);
}

test("a line says its latency only while it, or its box, is pointed at", async ({ page }) => {
  const msgs = watch(page);
  await measured(page);
  await page.goto("/#map");
  // The bridge test device's two delays come once it is read.
  await expect.poll(async () => (await lines(page)).length, { timeout: 40_000 }).toBeGreaterThanOrEqual(3);
  const latencies = map(page).getByTestId("map-label").filter({ hasText: / ms\b/ });
  await expect(latencies).toHaveCount(0);
  await expect(map(page).locator('[data-testid="map-label"][data-state="ok"]')).toHaveCount(0);
  // Each line pointed at: its latency, and no other line's.
  const edges = map(page).getByTestId("map-edge");
  for (const hash of await edges.evaluateAll((es) => es.map((e) => e.getAttribute("data-edge")!))) {
    await pointAt(page, map(page).locator(`[data-testid="map-edge"][data-edge="${hash}"]`));
    await expect(latencies, hash).toHaveCount(1);
    await expect(latencies.first()).toHaveAttribute("data-edge", hash);
  }
  // The box: its lines'.
  await map(page).locator(`g.node[data-node="${DEVICE}"]`).hover();
  await expect(label(page, DEVICE, DEVICE).locator("text")).toContainText(" ms");
  await page.mouse.move(2, 2);
  await expect(latencies).toHaveCount(0);
  expect(msgs).toEqual([]);
});

// The dense rig: the server's real answers passed on with the fakes.
async function dense(page: Page, k = K) {
  await page.route("**/api/devices", async (route) => {
    const res = await route.fetch();
    const body = await res.json();
    const own = body.devices.find((d: any) => d.name === DEVICE);
    const rx0 = own.channels.rx[0];
    const tx = own.channels.tx.slice(0, 2);
    for (let i = 0; i < N; i++) {
      const d = structuredClone(own);
      d.name = name(i);
      d.address = `10.199.9.${10 + i}:4440`;
      d.info = null;
      d.clock = null;
      d.network = null;
      d.carriage = [];
      d.channels = {
        tx: structuredClone(tx),
        rx: Array.from({ length: k }, (_, j) => ({
          ...structuredClone(rx0),
          channel: j + 1,
          label: `In ${j + 1}`,
          source: { channel: tx[0].label, device: name((i + j + 1) % N) },
        })),
      };
      body.devices.push(d);
    }
    await route.fulfill({ response: res, json: body });
  });
  await page.route("**/api/links", async (route) => {
    const res = await route.fetch();
    const body = await res.json();
    const own = body.links.find((l: any) => l.from === DEVICE && l.to === DEVICE);
    for (let i = 0; i < N; i++) {
      for (let j = 1; j <= k; j++) {
        const l = structuredClone(own);
        l.from = name((i + j) % N);
        l.to = name(i);
        // Six a minute in every window: a loss is coloured by its rate (#345).
        const late = l.from === BAD.from && l.to === BAD.to ? 6 * 360 : 0;
        for (const k of ["late_5m", "late_1h", "late_3h", "late_6h", "late_s_5m", "late_s_1h", "late_s_3h", "late_s_6h"]) l[k] = late;
        body.links.push(l);
      }
    }
    await route.fulfill({ response: res, json: body });
  });

  await page.goto("/#map");
  const bad = map(page).locator(`[data-testid="map-edge"][data-from="${BAD.from}"][data-to="${BAD.to}"]`);
  await expect(bad).toHaveAttribute("data-state", "bad", { timeout: 40_000 });
  await expect.poll(async () => (await lines(page)).filter((l) => l.from.startsWith("dc-e2e-rig-")).length, { timeout: 30_000 }).toBe(N * k);
}

test("a dense view says only its trouble at rest; pointing at a box labels its lines, each group once, no label over another", async ({ page }) => {
  const msgs = watch(page);
  // Every box takes from nine others: 147 lines, more than any rig has.
  const k = 9;
  await measured(page);
  await dense(page, k);
  const badLabel = label(page, BAD.from, BAD.to);
  await expect(badLabel.locator("text")).toHaveText(/^\d[\d ]* late$/);

  // The labels: which groups of lines they speak for (#345), and how many
  // lie over another.
  const labels = map(page).getByTestId("map-label");
  const drawn = () =>
    map(page)
      .locator("svg.map")
      .evaluate((svg) => {
      const group = new Map([...svg.querySelectorAll('[data-testid="map-edge"]')].map((e) => [e.getAttribute("data-edge"), e.querySelector("path.hit")!.getAttribute("data-group")]));
      const said = [...svg.querySelectorAll('[data-testid="map-label"]')];
      const boxes = said.map((l) => l.getBoundingClientRect());
      const over = boxes.flatMap((a, i) => boxes.slice(i + 1).filter((b) => a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1));
      return { lines: group.size, said: said.map((l) => group.get(l.getAttribute("data-edge"))), over: over.length };
    });
  const calm = await drawn();
  expect(calm.lines).toBeGreaterThan(N * k);
  // At rest the lines in trouble alone.
  const wrong = await map(page).locator('[data-testid="map-edge"]:is(.bad, .warn)').count();
  expect(calm.said.length).toBeGreaterThan(0);
  expect(calm.said.length).toBeLessThanOrEqual(wrong);

  // Pointing at a box: every line of it comes forward, each group of them
  // said; the trouble label stays.
  const box = name(5);
  const mine = (l: { from: string; to: string }) => l.from === box || l.to === box;
  await map(page).locator(`g.node[data-node="${box}"]`).hover();
  await expect(map(page).locator("svg.map")).toHaveClass(/\bfocus-on\b/);
  await expect.poll(async () => (await lines(page)).filter((l) => mine(l) && !l.label).length).toBe(0);
  const pointed = await lines(page);
  expect(pointed.filter(mine).length).toBe(k + k);
  const lit = await drawn();
  expect(new Set(lit.said).size, "a group said twice").toBe(lit.said.length);
  expect(lit.over).toBe(0);
  await expect(map(page).locator('[data-testid="map-edge"].focus')).toHaveCount(k + k);
  await expect(badLabel).toHaveCount(1);

  // The pointer away: the view as it was.
  await page.mouse.move(2, 2);
  await expect(map(page).locator("svg.map")).not.toHaveClass(/\bfocus-on\b/);
  await expect(labels).toHaveCount(calm.said.length);
  expect(msgs).toEqual([]);
});

// The owner, 24.12.2026 (#345): "texty su urezane", "cele to je hroze
// malicke takze bez toho ze si to priblizim tak nic nevidim". On a laptop's
// screen, a rig of 18 devices: every letter of the drawing at least 12 px
// high on the screen, every name whole, nothing cut; what is wrong is said
// in the strip in the same words.
test("on a laptop every text of the Map is whole and big enough to read", async ({ page }) => {
  const msgs = watch(page);
  await measured(page);
  await page.setViewportSize({ width: 1536, height: 760 });
  await dense(page);
  const svg = map(page).locator("svg.map");
  const drawn = await svg.evaluate((s) => {
    const k = (s as SVGSVGElement).getScreenCTM()!.a;
    const texts = [...s.querySelectorAll("text")].map((t) => ({ px: parseFloat(getComputedStyle(t).fontSize) * k, words: [...t.childNodes].filter((c) => c.nodeName !== "title").map((c) => c.textContent).join("") }));
    return {
      small: texts.filter((t) => t.px < 12).map((t) => `${t.px.toFixed(1)} px: ${t.words}`),
      cut: texts.filter((t) => t.words.includes("…")).map((t) => t.words),
      out: [...s.querySelectorAll('g.node:not(.machine)')].flatMap((g) => {
        const r = g.querySelector("rect")!.getBoundingClientRect();
        return [...g.querySelectorAll("text")].filter((t) => t.getBoundingClientRect().right > r.right + 1).map((t) => t.textContent);
      }),
      names: [...s.querySelectorAll("g.node text.name")].map((t) => t.textContent),
    };
  });
  expect(drawn.small).toEqual([]);
  expect(drawn.cut).toEqual([]);
  expect(drawn.out).toEqual([]);
  for (let i = 0; i < N; i++) expect(drawn.names.some((n) => n?.startsWith(name(i))), name(i)).toBe(true);
  // The one line in trouble, in words, with its way to it.
  const said = problem(page, `${BAD.from} → ${BAD.to}`);
  await expect(said).toHaveClass(/\bbad\b/);
  await expect(said.locator(".tile-value")).toHaveText(/^\d[\d ]* late$/);
  await expect(said).toHaveAttribute("href", `#map/link/${BAD.from}/${BAD.to}`);
  expect(msgs).toEqual([]);
});

// PP's Intercom view, v0.1.143 (8.12.2026): a label was drawn inside its
// own line, so every line drawn after it crossed it. The labels are one
// layer over every line and under every box; each keeps its line's state
// colour and look, and a click on it chooses its line.
test("a label lies over every line and under every box; a click on it chooses its line", async ({ page }) => {
  const msgs = watch(page);
  await measured(page);
  await dense(page);
  const svg = map(page).locator("svg.map");
  // A box chosen: its lines say their latencies (#345).
  await map(page).locator(`g.node[data-node="${name(5)}"]`).click();
  // The pointer off the Map: over another box it would bring that one's
  // lines forward and step these back.
  await page.mouse.move(1, 1);
  await expect(map(page).locator('[data-testid="map-label"][data-state="ok"]').first()).toBeAttached();
  // The drawing's order: every line, then every label, then every box.
  const order = await svg.evaluate((s) => {
    const all = [...s.querySelectorAll('path.line, [data-testid="map-label"], [data-testid="map-node"]')];
    const at = (pick: (e: Element) => boolean) => all.map((e, i) => (pick(e) ? i : -1)).filter((i) => i >= 0);
    return {
      lines: at((e) => e.matches("path.line")),
      labels: at((e) => e.matches('[data-testid="map-label"]')),
      boxes: at((e) => e.matches('[data-testid="map-node"]')),
      inLine: s.querySelectorAll('[data-testid="map-edge"] .lbl').length,
    };
  });
  expect(order.labels.length).toBeGreaterThan(4);
  expect(order.inLine).toBe(0);
  expect(Math.max(...order.lines)).toBeLessThan(Math.min(...order.labels));
  expect(Math.max(...order.labels)).toBeLessThan(Math.min(...order.boxes));
  // Nothing covers a label: at its centre the label itself is on top
  // (every label of the chosen box's lines on the screen; another one is
  // stepped back and lets the pointer through to what lies under it).
  await scrollTo(svg);
  const covered = await svg.evaluate((s) => {
    const out: string[] = [];
    let seen = 0;
    for (const l of s.querySelectorAll('[data-testid="map-label"].of')) {
      const r = l.querySelector("rect")!.getBoundingClientRect();
      const [x, y] = [r.x + r.width / 2, r.y + r.height / 2];
      if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight) continue;
      seen++;
      const top = document.elementFromPoint(x, y)?.closest('[data-testid="map-label"]');
      if (top !== l) out.push(l.getAttribute("data-edge") ?? "");
    }
    return { seen, out };
  });
  // (One label per group of lines.)
  expect(covered.seen).toBeGreaterThan(3);
  expect(covered.out).toEqual([]);
  // Its line's colour: a good label edged green, the trouble one red.
  const edgeColour = (l: Locator) => l.locator("rect").evaluate((r) => getComputedStyle(r).stroke);
  const lineColour = (from: string, to: string) =>
    map(page).locator(`[data-testid="map-edge"][data-from="${from}"][data-to="${to}"] path.line`).evaluate((p) => getComputedStyle(p).stroke);
  expect(await edgeColour(label(page, BAD.from, BAD.to))).toBe(await lineColour(BAD.from, BAD.to));
  const good = map(page).locator('[data-testid="map-label"][data-state="ok"]').first();
  const hash = (await good.getAttribute("data-edge"))!;
  const [, , from, to] = hash.split("/");
  expect(await edgeColour(label(page, from, to))).toBe(await lineColour(from, to));
  // Pointing at a label lights its line (the label lies in its own layer;
  // the page marks both): the line wider than the others.
  const width = (h: string) =>
    map(page).locator(`[data-testid="map-edge"][data-edge="${h}"] path.line`).evaluate((p) => parseFloat(getComputedStyle(p).strokeWidth));
  const calmWidth = await width(hash);
  await label(page, from, to).hover();
  await expect(map(page).locator(`[data-testid="map-edge"][data-edge="${hash}"]`)).toHaveClass(/\bhov\b/);
  await expect(label(page, from, to)).toHaveClass(/\bhov\b/);
  await expect.poll(() => width(hash)).toBeGreaterThan(calmWidth);
  await expect(map(page).locator(".hov")).toHaveCount(2);
  // A real click on the label (no force: nothing may lie over it) chooses
  // its line; the label takes the chosen look, the others step back.
  await label(page, from, to).click();
  await expect(page).toHaveURL(new RegExp(`${hash}$`));
  await expect(map(page).locator(`[data-testid="map-edge"][data-edge="${hash}"]`)).toHaveClass(/\bsel\b/);
  await expect(label(page, from, to)).toHaveClass(/\bsel\b/);
  await expect(label(page, BAD.from, BAD.to)).toHaveCSS("opacity", "0.6");
  await expect(label(page, from, to)).toHaveCSS("opacity", "1");
  expect(msgs).toEqual([]);
});
