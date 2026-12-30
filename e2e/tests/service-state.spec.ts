import { test, expect, type ConsoleMessage, type Page } from "@playwright/test";
import { INTERCOM, NOSETTINGS, SERVICE, VDISPLAY, newEntries } from "../env";

// Rig-service contract v2 on the Map (#260 step 2c and 3,
// `docs/rig-service-contract.md`): the rig service's test double, turned
// to v2, says its machine (`e2e-rack`, the test device's address among its
// addresses) and its state. The Map puts it, the test device at that
// address and the services that hang from the device in one machine, named
// by that word; a part of it takes no other name (the join-name line);
// the machine's panel switches the service off and on (confirmed, sent
// with the box's token, read back, logged) and shows a refusal in the
// service's own words. A machine the operator named and placed before its
// service spoke v2 keeps that place under its new name until the new name
// has a place of its own (read, nothing moved in the store); its rows
// joined to the word in their panels take the place along with the last.
const DEVICE = "dc-e2e-device";
const MACHINE = SERVICE.machine;

type Entry = { kind: string; what: string; rx_device: string; rx_label: string; name_before: string | null; name_asked: string | null; name_after: string | null; ok: boolean; user: string; message: string };
type Service = { id: string; machine: { name: string } | null; state: string | null };

function watchConsole(page: Page): string[] {
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  return msgs;
}

test("a service that names its machine stands in it; it is switched off and on in the machine's panel, confirmed, read back and logged; a refusal is the service's own words", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs = watchConsole(page);
  const fake = (path: string) => page.request.post(`http://${SERVICE.at}${path}`);
  const services = async (): Promise<Service[]> => page.request.get("/api/services").then((r) => r.json());
  const ours = async () => (await services()).find((s) => s.id === SERVICE.at);
  const changes = async (): Promise<Entry[]> => page.request.get("/api/changes").then((r) => r.json());
  const joins = async () => (await page.request.get("/api/places").then((r) => r.json())).machines;
  const map = page.getByTestId("map");
  const frame = map.locator(`.node.machine[data-machine="${MACHINE}"]`);
  const row = (name: string) => map.locator(`.node.row[data-node="${name}"]`);
  const join = page.locator(`[data-testid="machine-join"][data-part="${DEVICE}"]`);
  const switchOf = (id: string) => page.locator(`[data-testid="svc-switch-row"][data-service="${id}"]`);
  const sw = switchOf(SERVICE.at);
  let asked = "";
  let dialogs = 0;
  page.on("dialog", (d) => {
    dialogs += 1;
    asked = d.message();
    void d.accept();
  });

  expect((await fake("/_test/reset")).ok()).toBe(true);
  expect(await joins()).toEqual([]);
  const before = await changes();
  try {
    expect((await fake("/_test/v2?on=1")).ok()).toBe(true);
    await expect.poll(async () => (await ours())?.machine?.name ?? null, { timeout: 30_000 }).toBe(MACHINE);

    // Its word names the machine: the service, the test device at an
    // address it lists and the services that hang from the device are its
    // rows, with no join stored. Each view shows the rows of its own
    // network only (#345, owner 24.12.2026: with Audio chosen, no service
    // that has nothing to do with audio).
    await page.goto("/#map");
    const everywhere = [DEVICE, SERVICE.at, VDISPLAY.at, NOSETTINGS.at, INTERCOM.at];
    const shown: [string, string[]][] = [
      ["audio", [DEVICE]],
      ["video", [SERVICE.at, VDISPLAY.at, NOSETTINGS.at]],
      // The hub's screen leg ends at the double's service.
      ["intercom", [INTERCOM.at, SERVICE.at]],
    ];
    for (const [view, rows] of shown) {
      await page.getByTestId(`map-layer-${view}`).click();
      await expect(frame, view).toBeVisible({ timeout: 40_000 });
      for (const id of rows) await expect(row(id), `${view}: ${id}`).toHaveAttribute("data-drag", MACHINE);
      const other = everywhere.filter((id) => !rows.includes(id) && !(view === "intercom" && id === DEVICE));
      for (const id of other) await expect(row(id), `${view}: ${id}`).toHaveCount(0);
    }
    expect(await joins()).toEqual([]);

    // A part of it takes no other machine name: the server refuses it (a
    // 200 with its reason, nothing stored, logged) and the page asks
    // nothing.
    const refused = await page.request.post("/api/machine", { data: { parts: [DEVICE], machine: "e2e-other" } });
    expect(refused.status()).toBe(200);
    const reply = await refused.json();
    expect(reply.ok).toBe(false);
    expect(reply.message).toBe(`${DEVICE} is in the machine ${MACHINE}, which its services name`);
    expect(await joins()).toEqual([]);
    await page.goto(`/#map/device/${DEVICE}`);
    await expect(join).toHaveAttribute("data-held", MACHINE, { timeout: 30_000 });
    await expect(join.locator('[data-testid="machine-names"] option')).toHaveCount(1);
    await join.getByTestId("machine-input").fill("e2e-other");
    await join.getByTestId("machine-set").click();
    await expect(join.getByTestId("machine-note")).toHaveText(`${DEVICE} is in the machine ${MACHINE}, which its services name`);
    expect(dialogs).toBe(0);
    expect(await joins()).toEqual([]);

    // The machine's panel: its name is its services' (not set here); its
    // services with their state; only the one that takes a switch has one.
    await page.goto(`/#map/machine/${MACHINE}`);
    const name = page.getByTestId("machine-name");
    await expect(name).toHaveAttribute("data-said", "true", { timeout: 30_000 });
    await expect(name.getByTestId("machine-name-set")).toHaveCount(0);
    await expect(name.getByTestId("machine-said")).toHaveText("named by its services");
    await expect(sw).toHaveAttribute("data-state", "on");
    await expect(sw.getByTestId("svc-switch")).toHaveText("Switch off…");
    // The service's row stands in the Video view, the panel stays open.
    await page.getByTestId("map-layer-video").click();
    await expect(row(SERVICE.at)).toBeVisible();
    for (const id of [INTERCOM.at, VDISPLAY.at, NOSETTINGS.at]) {
      await expect(switchOf(id)).toHaveAttribute("data-state", "on");
      await expect(switchOf(id).getByTestId("svc-switch")).toHaveCount(0);
    }

    // Switched off: asked, read back, its row dimmed with a hollow dot,
    // still in its machine; the service holds it.
    await sw.getByTestId("svc-switch").click();
    expect(asked).toBe(`Switch off e2e-display 1.2.3 on ${MACHINE}?`);
    await expect(sw.getByTestId("svc-switch-note")).toHaveText("switched off, read back off");
    await expect(sw).toHaveAttribute("data-state", "off", { timeout: 30_000 });
    await expect(sw.getByTestId("svc-switch")).toHaveText("Switch on…");
    await expect(row(SERVICE.at)).toHaveClass(/\boff\b/, { timeout: 30_000 });
    await expect(row(SERVICE.at)).toHaveAttribute("data-drag", MACHINE);
    expect(await row(SERVICE.at).locator("circle.dot").evaluate((c) => getComputedStyle(c).fill)).toBe("none");
    expect((await (await page.request.get(`http://${SERVICE.at}/api/status`)).json()).state).toBe("off");

    // A refusal (409) is the service's own words; nothing changes.
    expect((await fake(`/_test/busy?error=${encodeURIComponent("e2e: another change runs")}`)).ok()).toBe(true);
    await sw.getByTestId("svc-switch").click();
    expect(asked).toBe(`Switch on e2e-display 1.2.3 on ${MACHINE}?`);
    await expect(sw.getByTestId("svc-switch-note")).toHaveText("refused by the service: HTTP 409: e2e: another change runs");
    await expect(sw).toHaveAttribute("data-state", "off");

    // Switched on again: a program that takes 12 s to start (#449). The
    // page says that it switches, and nothing can be switched meanwhile.
    // What is wrong with it stands beside its state for as long as it says it.
    expect((await fake("/_test/slow?ms=12000")).ok()).toBe(true);
    await sw.getByTestId("svc-switch").click();
    await expect(sw.getByTestId("svc-switch-note")).toHaveText("switching on…");
    await expect(sw.getByTestId("svc-switch")).toBeDisabled();
    await expect(sw.getByTestId("svc-switch-note")).toHaveText("switched on, read back on", { timeout: 20_000 });
    await expect(sw).toHaveAttribute("data-state", "on", { timeout: 2_000 });
    const wrong = sw.getByTestId("svc-switch-problem");
    await expect(wrong).toHaveText("NDI source not found: CAM 1");
    const well = { app: "e2e-display", version: "1.2.3", health: "ok", problems: [], contract: 2, state: "on", machine: { name: MACHINE, addresses: [SERVICE.at.split(":")[0]] } };
    expect((await page.request.post(`http://${SERVICE.at}/_test/status`, { data: well })).ok()).toBe(true);
    await expect(wrong).toHaveCount(0, { timeout: 30_000 });
    expect((await page.request.post(`http://${SERVICE.at}/_test/status`, { data: "null", headers: { "content-type": "application/json" } })).ok()).toBe(true);
    await expect(row(SERVICE.at)).not.toHaveClass(/\boff\b/, { timeout: 30_000 });

    // Every switch is in Changes: who, the service and its machine, before,
    // asked and read back (after the refusal: what it holds, read again).
    // So is the refused join.
    const mine = newEntries(before, await changes());
    const switched = mine
      .filter((e) => e.kind === "service" && e.what === "state" && e.rx_device === SERVICE.at)
      .map((e) => `${e.rx_label}: ${e.name_before} > ${e.name_asked} > ${e.name_after} ${e.ok}`);
    expect(switched.sort()).toEqual(
      [
        `e2e-display · ${MACHINE}: on > off > off true`,
        `e2e-display · ${MACHINE}: off > on > off false`,
        `e2e-display · ${MACHINE}: off > on > on true`,
      ].sort(),
    );
    expect(mine.filter((e) => e.kind === "service" && e.what === "state").every((e) => e.user !== "")).toBe(true);
    const join_refused = mine.filter((e) => e.kind === "place" && e.what === "machine" && e.rx_device === DEVICE);
    expect(join_refused.map((e) => [e.ok, e.name_asked])).toEqual([[false, "e2e-other"]]);
    expect(JSON.stringify(mine)).not.toContain(SERVICE.token);
  } finally {
    await fake("/_test/reset");
    // Later specs meet the older service again.
    await expect.poll(async () => (await ours())?.machine ?? null, { timeout: 30_000 }).toBeNull();
  }
  expect(msgs).toEqual([]);
});

test("a machine the operator named and placed keeps its place when its services name it anew, until the new name has one; nothing is moved in the store by reading", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs = watchConsole(page);
  const fake = (path: string) => page.request.post(`http://${SERVICE.at}${path}`);
  const services = async (): Promise<Service[]> => page.request.get("/api/services").then((r) => r.json());
  const ours = async () => (await services()).find((s) => s.id === SERVICE.at);
  const places = async () => page.request.get("/api/places").then((r) => r.json());
  const placeOf = async (name: string): Promise<string | null> =>
    ((await places()).places as { device: string; place: string }[]).find((p) => p.device === name)?.place ?? null;
  const map = page.getByTestId("map");
  const frame = (name: string) => map.locator(`.node.machine[data-machine="${name}"]`);
  const place = (name: string) => page.locator(`[data-testid="place-edit"][data-device="${name}"]`);
  // The operator's name for the machine of the test device and the
  // services that hang from it, and the places this test sets.
  const NAMED = "e2e-desk";
  const DESK = "E2E desk";
  const RACK = "E2E rack";

  expect((await fake("/_test/reset")).ok()).toBe(true);
  expect((await places()).machines).toEqual([]);
  try {
    // Named by the operator (the test device and the service joined to
    // one name, the services hanging from the device with them) and put
    // in a place in its panel.
    expect((await page.request.post("/api/machine", { data: { parts: [DEVICE, SERVICE.at], machine: NAMED } })).status()).toBe(200);
    await page.goto("/#map");
    await page.getByTestId("map-layer-video").click();
    await expect(frame(NAMED)).toBeVisible({ timeout: 40_000 });
    // Its panel once the Map has it (a choice made before the first read
    // finds no machine of that name and is let go).
    await page.goto(`/#map/machine/${NAMED}`);
    await expect(place(NAMED)).toBeVisible({ timeout: 30_000 });
    await place(NAMED).getByTestId("place-input").fill(DESK);
    await place(NAMED).getByTestId("place-save").click();
    await expect(place(NAMED).getByTestId("place-note")).toHaveText(`${NAMED}: in ${DESK}`);
    await expect(frame(NAMED)).toHaveAttribute("data-place", DESK);

    // Its service then speaks contract v2 and names its machine anew: the
    // machine goes by that word and still stands where the operator put
    // it; its panel says so; the store still keeps the place under the
    // operator's name only.
    expect((await fake("/_test/v2?on=1")).ok()).toBe(true);
    await expect.poll(async () => (await ours())?.machine?.name ?? null, { timeout: 30_000 }).toBe(MACHINE);
    await expect(frame(MACHINE)).toBeVisible({ timeout: 30_000 });
    await expect(frame(NAMED)).toHaveCount(0);
    await expect(frame(MACHINE)).toHaveAttribute("data-place", DESK);
    await page.goto(`/#map/machine/${MACHINE}`);
    await expect(place(MACHINE).getByTestId("place-input")).toHaveValue(DESK, { timeout: 30_000 });
    await expect(page.getByTestId("machine-said")).toHaveText(`named by its services · stored name ${NAMED}`);
    expect(await placeOf(NAMED)).toBe(DESK);
    expect(await placeOf(MACHINE)).toBeNull();

    // Put in another place, the new name has a place of its own, which
    // wins; the operator's name keeps its row.
    await place(MACHINE).getByTestId("place-input").fill(RACK);
    await place(MACHINE).getByTestId("place-save").click();
    await expect(place(MACHINE).getByTestId("place-note")).toHaveText(`${MACHINE}: in ${RACK}`);
    await expect(frame(MACHINE)).toHaveAttribute("data-place", RACK);
    expect(await placeOf(MACHINE)).toBe(RACK);
    expect(await placeOf(NAMED)).toBe(DESK);

    // Its place taken away: both go, or it would stand in the old one.
    await place(MACHINE).getByTestId("place-input").fill("");
    await place(MACHINE).getByTestId("place-save").click();
    await expect(place(MACHINE).getByTestId("place-note")).toHaveText(`${MACHINE}: no place`);
    await expect(frame(MACHINE)).toHaveAttribute("data-place", "");
    expect(await placeOf(MACHINE)).toBeNull();
    expect(await placeOf(NAMED)).toBeNull();

    // Placed again under the operator's name (as before the word), its
    // rows are joined to the services' word in their panels, one by one:
    // the first asks for itself alone (the other still carries the name);
    // the last gives that name up, so the place moves to the word in the
    // same confirmed change, and the machine stands where it stood.
    expect((await page.request.post("/api/place", { data: { device: NAMED, place: DESK } })).status()).toBe(200);
    await expect(frame(MACHINE)).toHaveAttribute("data-place", DESK, { timeout: 30_000 });
    const asked: string[] = [];
    page.on("dialog", (d) => {
      asked.push(d.message());
      void d.accept();
    });
    const joinOf = (part: string) => page.locator(`[data-testid="machine-join"][data-part="${part}"]`);
    const rows: [string, string, string | null][] = [
      [DEVICE, `/#map/device/${DEVICE}`, DESK],
      [SERVICE.at, `/#map/service/${encodeURIComponent(SERVICE.at)}`, null],
    ];
    for (const [part, hash, left] of rows) {
      await page.goto(hash);
      await expect(joinOf(part)).toHaveAttribute("data-held", MACHINE, { timeout: 30_000 });
      await joinOf(part).getByTestId("machine-input").fill(MACHINE);
      await joinOf(part).getByTestId("machine-set").click();
      await expect(joinOf(part).getByTestId("machine-note")).toHaveText(`${part}: joined to ${MACHINE}`);
      expect(asked[asked.length - 1]).toBe(`Join ${part} to the machine ${MACHINE}?`);
      expect(await placeOf(NAMED)).toBe(left);
    }
    expect(asked.length).toBe(2);
    expect(await placeOf(MACHINE)).toBe(DESK);
    await expect(frame(MACHINE)).toHaveAttribute("data-place", DESK);
  } finally {
    // The store first (a take-out is never refused), so a slow read of the
    // double below can leave no join or place for later specs.
    await fake("/_test/reset");
    const parts = ((await places()).machines as { part: string }[]).map((j) => j.part);
    if (parts.length > 0) await page.request.post("/api/machine", { data: { parts, machine: "" } });
    for (const device of [NAMED, MACHINE]) await page.request.post("/api/place", { data: { device, place: "" } });
    await expect.poll(async () => (await ours())?.machine ?? null, { timeout: 30_000 }).toBeNull();
  }
  expect(msgs).toEqual([]);
});
