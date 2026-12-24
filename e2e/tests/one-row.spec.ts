import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { INTERCOM, NOSETTINGS, SERVICE, VDISPLAY, VIDEO, routed } from "../env";

// One row per app and machine (#259, SNV on 20.12.2026). The rig service's
// double speaks as a machine service, with the real answers of strih-snv's,
// cam2's and cam5's (`e2e/fixtures/rig-status-2026-12-20`) on the suite's
// addresses. It lists: the OBS on the video node's own port; the tally at
// another port than the config's; a service whose unit is stopped; one that
// runs and does not answer. The Map's PC box then has one row for the OBS
// (its video node with the service's version, health and problems), one for
// the tally (the config's), none for the stopped one (its machine's problem
// says it, amber), and the one that does not answer in red. An OBS that dies
// is in red too: its machine names no problem (it cannot read whether the
// operator's unit starts at boot).
const DEVICE = "dc-e2e-device";
const MACHINE = SERVICE.machine;
const OBS = VIDEO.nodes;
const TWICE = `${routed.ip}:18781`;
const STOPPED = `${routed.ip}:18782`;
const DOWN = `${routed.ip}:18783`;
const CONFIG = [SERVICE.at, INTERCOM.at, VDISPLAY.at, NOSETTINGS.at];
const PROBLEM = "recording disk 95 % full";

type Unit = { name: string; load: string; enabled: string; active: string };
type Listed = { id: string; app: string; status_url: string | null; active: string; state: string | null; units: Unit[] };
type Status = { problems: string[]; services: Listed[] };
type Service = { id: string; listed_by?: string; error: string | null; age_s: number | null };

const real = (name: string): Status => JSON.parse(readFileSync(resolve(__dirname, `../fixtures/rig-status-2026-12-20/${name}.json`), "utf8"));

// The entry `id` of a real list, at another address (and app).
function entry(from: Status, id: string, at: string, app?: string): Listed {
  const e = from.services.find((s) => s.id === id);
  if (!e) throw new Error(`${id} is not listed`);
  return { ...e, app: app ?? e.app, status_url: `http://${at}/api/status` };
}

function watchConsole(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

test("a PC box has one row per app: the OBS's video node and service, the config's service a machine lists elsewhere, none for a stopped one", async ({ page }) => {
  test.setTimeout(480_000);
  const msgs = watchConsole(page);
  const fake = (path: string, data?: object) => page.request.post(`http://${SERVICE.at}${path}`, data ? { data } : {});
  const obs = (problem?: string) => page.request.get(`http://${VIDEO.nodes}/_test/obs${problem ? `?problem=${encodeURIComponent(problem)}` : ""}`);
  const obsDies = () => page.request.get(`http://${VIDEO.nodes}/_test/obs?dead=1`);
  const services = async (): Promise<Service[]> => page.request.get("/api/services").then((r) => r.json());
  const ids = async () => (await services()).map((s) => s.id).sort();
  const map = page.getByTestId("map");
  const frame = map.locator(`.node.machine[data-machine="${MACHINE}"]`);
  const row = (name: string) => map.locator(`.node.row[data-node="${name}"]`);
  const why = (name: string) => row(name).getByTestId("map-row-why");
  const rows = async () =>
    map.locator(`.node.row:not(.leg)[data-drag="${MACHINE}"]`).evaluateAll((all) =>
      all
        .map((n) => ({ name: n.getAttribute("data-node"), y: (n.querySelector("rect") as SVGRectElement).getBBox().y }))
        .sort((a, b) => a.y - b.y)
        .map((n) => n.name),
    );

  const [strih, cam2, cam5] = ["strih-snv-machine", "cam2-machine", "cam5-machine"].map(real);
  const stopped = entry(cam2, "intercom-cambox", STOPPED, "e2e-stopped");
  expect([stopped.active, stopped.state]).toEqual(["inactive", null]);
  const machine = (listed: Listed[]) => ({ ...cam2, machine: { name: MACHINE, addresses: [routed.ip] }, services: listed });

  expect((await fake("/_test/reset")).ok()).toBe(true);
  expect((await obs()).ok()).toBe(true);
  await expect.poll(ids, { timeout: 30_000 }).toEqual([...CONFIG].sort());
  try {
    // Its own status service too, as every real one lists itself: a problem
    // under that id is the PC's own.
    const own = entry(cam2, "mediabox-status", SERVICE.at);
    const listed = [entry(strih, "obs", OBS), entry(strih, "strih-tally", TWICE, NOSETTINGS.app), stopped, entry(cam5, "bkshading-relay", DOWN), own];
    expect((await fake("/_test/status", machine(listed))).ok()).toBe(true);
    // Found: the OBS and the one that does not answer, nothing else.
    await expect.poll(ids, { timeout: 30_000 }).toEqual([...CONFIG, OBS, DOWN].sort());
    await expect.poll(async () => (await services()).find((s) => s.id === OBS)?.error ?? null, { timeout: 30_000 }).toBeNull();
    const now = await services();
    for (const id of [OBS, NOSETTINGS.at, DOWN]) expect(now.find((s) => s.id === id)?.listed_by).toBe(SERVICE.at);

    await page.setViewportSize({ width: 1600, height: 1000 });
    await page.goto("/#map");
    await page.getByTestId("map-layer-video").click();
    await expect(frame).toBeVisible({ timeout: 40_000 });
    // The OBS's node comes with the first good read of the node list.
    await expect(row(VIDEO.obs)).toBeVisible({ timeout: 90_000 });
    const all = [VIDEO.obs, DOWN, SERVICE.at, INTERCOM.at, DEVICE, VDISPLAY.at, NOSETTINGS.at];
    // Each view its own rows (#345); the machine's own service only while
    // it says something is wrong (a minute long), its own failed unit
    // beside whichever part of it stands there; the hub's Dante device in
    // Intercom only while its leg is in trouble.
    const shown: [string, string[]][] = [
      ["audio", [DEVICE, SERVICE.at]],
      ["intercom", [INTERCOM.at, SERVICE.at]],
      ["video", [VIDEO.obs, DOWN, SERVICE.at, VDISPLAY.at, NOSETTINGS.at]],
    ];
    for (const [v, its] of shown) {
      await page.getByTestId(`map-layer-${v}`).click();
      await expect(page.getByTestId(`map-layer-${v}`)).toHaveAttribute("aria-pressed", "true");
      await expect.poll(rows, { timeout: 100_000, message: v }).toEqual(expect.arrayContaining(its));
      const others = all.filter((id) => !its.includes(id) && id !== SERVICE.at);
      expect((await rows()).filter((id) => others.includes(id ?? "")), v).toEqual([]);
    }

    // The OBS's one row: its node's name, ok, the service's version in its
    // hover.
    const one = row(VIDEO.obs);
    const fine = async () => {
      await expect(one.locator("circle.dot")).toHaveClass(/\bok\b/, { timeout: 40_000 });
      await expect(one.getByTestId("map-row-words")).toHaveCount(0);
    };
    await expect(one).toHaveAttribute("data-service", OBS);
    await expect(one.locator("text.name")).toHaveText(VIDEO.obs);
    await expect(one.locator(":scope > title")).toContainText("v0.4.90");
    // Fine: its dot green and no word (#345).
    await fine();
    await expect(map.locator(`[data-node="${OBS}"]`)).toHaveCount(0);
    await expect(map.locator(`[data-service="${OBS}"]`)).toHaveCount(1);

    // The stopped one: its machine's row says it in its own view, in amber,
    // and the machine's own problem in every one. The line under a row says
    // why, so no word stands at its right (#345).
    const failed = /^rig-awake\.service is failed /;
    await expect(row(SERVICE.at).locator("circle.dot")).toHaveClass(/\bwarn\b/);
    await expect(why(SERVICE.at)).toHaveText([failed]);
    await page.getByTestId("map-layer-intercom").click();
    await expect(row(SERVICE.at).locator("circle.dot")).toHaveClass(/\bwarn\b/);
    await expect(why(SERVICE.at)).toHaveCount(2);
    await expect(why(SERVICE.at).first()).toHaveText(/^intercom-cambox: /);
    await expect(why(SERVICE.at).last()).toHaveText(failed);
    await expect(why(SERVICE.at).first()).toHaveClass(/\bwarn\b/);
    expect(await row(SERVICE.at).locator("title").first().textContent()).toContain(cam2.problems[0]);
    // The one that runs and does not answer is a problem from its first
    // minute on.
    await page.getByTestId("map-layer-video").click();
    await expect(row(DOWN).getByTestId("map-row-words")).toHaveText("not answering", { timeout: 90_000 });

    // The OBS's own problem under its one row, once it has lasted a minute.
    expect((await obs(PROBLEM)).ok()).toBe(true);
    await expect(one.locator("circle.dot")).toHaveClass(/\bwarn\b/, { timeout: 90_000 });
    const said = why(VIDEO.obs).filter({ hasText: PROBLEM });
    await expect(said).toHaveCount(1);
    await expect(said).toHaveClass(/\bwarn\b/);

    // Its links: the service's and the node's choose the one row, each
    // panel leads to the other; the line's and the Dante device's open.
    await page.goto(`/#map/service/${encodeURIComponent(OBS)}`);
    await expect(page.getByTestId("map-title")).toHaveText(`obs · ${OBS}`);
    await expect(one).toHaveClass(/\bsel\b/);
    await expect(page.getByTestId("map-state")).toHaveText(PROBLEM);
    await expect(page.locator(`[data-testid="machine-join"][data-part="${VIDEO.obs}"]`)).toHaveAttribute("data-held", MACHINE);
    await page.getByTestId("map-act-device").click();
    await expect(page).toHaveURL(new RegExp(`#map/device/${VIDEO.obs}$`));
    await expect(one).toHaveClass(/\bsel\b/);
    await expect(page.getByTestId("map-fig-health")).toContainText("warn");
    await expect(page.getByTestId("map-fig-health")).toContainText(PROBLEM);
    await expect(page.getByTestId("map-fig-version")).toContainText("v0.4.90");
    await expect(page.getByTestId("map-fig-encoder")).toBeVisible();
    await expect(page.getByTestId("svc-problems")).toContainText(PROBLEM);
    await page.getByTestId("map-act-service").click();
    await expect(page.getByTestId("map-title")).toHaveText(`obs · ${OBS}`);
    await page.goto(`/#map/video/${encodeURIComponent(VIDEO.conn)}`);
    await expect(page.getByTestId("map-title")).toHaveText(`${VIDEO.cam} → ${VIDEO.obs}`);
    await page.goto(`/#map/device/${DEVICE}`);
    await expect(page.getByTestId("map-title")).toHaveText(DEVICE);

    // Its machine's panel: one part, switched as the OBS.
    await page.goto(`/#map/machine/${MACHINE}`);
    await expect(page.locator(`[data-testid="map-machine-part"][data-part="${VIDEO.obs}"]`)).toContainText(`video · obs v0.4.90 · rig service · ${OBS}`);
    await expect(page.getByTestId("map-machine-part")).toHaveCount(all.length);
    const sw = page.locator(`[data-testid="svc-switch-row"][data-service="${OBS}"]`);
    await expect(sw).toHaveAttribute("data-state", "on");
    await expect(sw).toContainText("obs v0.4.90");

    // The problem gone, the row is ok again, in its own view (the Dante
    // device's panel opened Audio).
    await page.getByTestId("map-layer-video").click();
    expect((await obs()).ok()).toBe(true);
    await fine();

    // The OBS dies: its machine says its unit is inactive and no problem of
    // it. Its row stays (one slot, its age counted on) and says it.
    const [alive, ...rest] = listed;
    expect(alive.units[0].enabled).toBe("unknown");
    const dead = { ...alive, active: "inactive", state: null, health: null, units: [{ ...alive.units[0], active: "inactive" }] };
    expect((await obsDies()).ok()).toBe(true);
    expect((await fake("/_test/status", machine([dead, ...rest]))).ok()).toBe(true);
    await expect(one.getByTestId("map-row-words")).toHaveText("not answering", { timeout: 90_000 });
    await expect.poll(async () => (await services()).find((s) => s.id === OBS)?.age_s ?? -1, { timeout: 30_000 }).toBeGreaterThan(14);
    await expect(one.getByTestId("map-row-words")).toHaveText("not answering");
    // It is back.
    expect((await obs()).ok()).toBe(true);
    expect((await fake("/_test/status", machine(listed))).ok()).toBe(true);
    await fine();
  } finally {
    await obs();
    // Listed no more (it lists itself alone, as a machine service always
    // lists at least itself), then an older service again: what it found
    // goes.
    await fake("/_test/status", machine([entry(cam2, "mediabox-status", SERVICE.at)]));
    await expect.poll(ids, { timeout: 30_000 }).toEqual([...CONFIG].sort());
    await fake("/_test/reset");
    await expect.poll(async () => (await services()).filter((s) => s.id === SERVICE.at && !("machine" in s && (s as { machine: unknown }).machine)).length, { timeout: 30_000 }).toBe(1);
  }
  expect(msgs).toEqual([]);
});
