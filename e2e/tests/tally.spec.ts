import { test, expect, type ConsoleMessage, type Locator } from "@playwright/test";
import { NOSETTINGS, nav, newEntries } from "../env";

// Tally lights (#246, owner 11.12.2026: on the Map, in strih-tally's box):
// the service's panel lists one line per letter; a WiFi light's number is
// changed through a confirmed dialog, sent by the server over the service's
// WebSocket, read back and logged; a letter with no light connected is
// stored as wanted (never said set); a light a cambox drives offers no
// change, also once switched off (the driver last seen); a refusal shows
// its words on the page. The service is the suite's stand-in strih-tally
// (`global-setup.ts` `startNoSettings`).
const ID = NOSETTINGS.at;
const tally = (path: string, init?: RequestInit) => fetch(`http://${ID}${path}`, init);
const heard = async () => (await (await tally("/_test/heard")).json()) as { text: string; agent: string }[];

test("a tally light's number is set from the Map, read back and logged", async ({ page }) => {
  test.setTimeout(150_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await tally("/_test/reset", { method: "POST" });
  try {
    // The server's read of the stand-in: three links, the lights first read.
    const services = async () => ((await (await page.request.get("/api/services")).json()) as any[]).find((s) => s.id === ID);
    const links = async () => (await services())?.status?.links?.map((l: any) => l.to).join(",") ?? "";
    await expect.poll(links, { timeout: 30_000, intervals: [1_000] }).toBe("cam5,cam2,cam8");
    const before = await (await page.request.get("/api/changes")).json();

    await page.goto(`/#map/service/${encodeURIComponent(ID)}`);
    const detail = page.getByTestId("map-detail");
    await expect(detail.getByTestId("map-title")).toContainText(NOSETTINGS.app, { timeout: 30_000 });
    const actions = detail.getByTestId("map-actions");
    const row = (letter: string) => actions.locator(`[data-testid="tally-light"][data-letter="${letter}"]`);
    // One line per letter, by letter: A wanted with no light, B on WiFi, C
    // a cambox's; the old light with no letter is none.
    await expect(actions.getByTestId("tally-light")).toHaveCount(3, { timeout: 15_000 });
    expect(await actions.getByTestId("tally-light").evaluateAll((rs) => rs.map((r) => r.getAttribute("data-letter")))).toEqual(["A", "B", "C"]);
    const cells = (letter: string) =>
      Promise.all(["tally-camera", "tally-wanted", "tally-driven", "tally-board"].map((t) => row(letter).getByTestId(t).innerText()));
    expect(await cells("A")).toEqual(["not connected", "cam7", "unknown", ""]);
    expect(await cells("B")).toEqual(["cam5", "cam5", "wifi", "esp32s3 · fw 10"]);
    expect(await cells("C")).toEqual(["cam2", "cam2", "cambox", "esp8266 · fw 9"]);
    // A light a cambox drives offers no change; the others do.
    await expect(row("C").getByTestId("tally-change")).toHaveCount(0);
    await expect(row("B").getByTestId("tally-change")).toHaveCount(1);
    await expect(row("A").getByTestId("tally-change")).toHaveCount(1);
    // The lights show `wanted` and `set_number`: no plain field repeats
    // them, and the service's how-to sentence is on no page.
    await expect(detail).not.toContainText("set number");
    await expect(detail).not.toContainText("WebSocket");

    // Cancel sends nothing.
    await row("B").getByTestId("tally-change").click();
    const dialog = page.getByTestId("tally-dialog");
    await expect(dialog.getByTestId("tally-title")).toHaveText("Light B");
    await expect(dialog.getByTestId("tally-now")).toHaveText("camera cam5 · wanted cam5");
    await expect(dialog.getByTestId("tally-number")).toHaveValue("5");
    await dialog.getByTestId("tally-cancel").click();
    await expect(dialog).toHaveCount(0);
    expect(await heard()).toEqual([]);

    // A number outside 1-99 cannot be set; 3 is set on its confirm.
    const answer = () => page.waitForResponse((r) => r.url().endsWith("/tally") && r.request().method() === "POST");
    await row("B").getByTestId("tally-change").click();
    await dialog.getByTestId("tally-number").fill("100");
    await expect(dialog.getByTestId("tally-set")).toBeDisabled();
    // A half-typed entry stays as typed.
    await dialog.getByTestId("tally-number").fill("");
    await dialog.getByTestId("tally-number").pressSequentially("3");
    await expect(dialog.getByTestId("tally-number")).toHaveValue("3");
    await expect(dialog.getByTestId("tally-set")).toHaveText("Set cam3");
    await expect(dialog.getByTestId("tally-set")).toBeEnabled();
    let reply = answer();
    await dialog.getByTestId("tally-set").click();
    let r = await (await reply).json();
    expect([r.ok, r.sent, r.message]).toEqual([true, true, "set and read back: light B shows cam3"]);
    await expect(dialog).toHaveCount(0);
    const note = actions.getByTestId("tally-note");
    await expect(note).toHaveText("set and read back: light B shows cam3");
    await expect(note).toHaveClass(/\bok\b/);
    // The panel reads it back: camera and wanted both cam3.
    await expect(row("B").getByTestId("tally-camera")).toHaveText("cam3", { timeout: 15_000 });
    await expect(row("B").getByTestId("tally-wanted")).toHaveText("cam3");
    // The service got the one command, from dcontroller.
    let got = await heard();
    expect(got.map((h) => h.text)).toEqual(["SET-ID-OF B 3"]);
    expect(got[0].agent).toMatch(/^dcontroller\/\d/);

    // A letter with no light connected: stored as wanted, never "set". A
    // dialog that opens clears the last answer.
    await row("A").getByTestId("tally-change").click();
    await expect(note).toHaveCount(0);
    await expect(dialog.getByTestId("tally-now")).toHaveText("camera not connected · wanted cam7");
    await dialog.getByTestId("tally-number").fill("4");
    reply = answer();
    await dialog.getByTestId("tally-set").click();
    r = await (await reply).json();
    expect([r.ok, r.sent, r.message]).toEqual([true, true, "stored as wanted: light A takes cam4 when it joins"]);
    await expect(note).toHaveText("stored as wanted: light A takes cam4 when it joins");
    await expect(note).not.toContainText("set");
    await expect(row("A").getByTestId("tally-wanted")).toHaveText("cam4", { timeout: 15_000 });
    await expect(row("A").getByTestId("tally-camera")).toHaveText("not connected");
    expect((await heard()).map((h) => h.text)).toEqual(["SET-ID-OF B 3", "SET-ID-OF A 4"]);

    // A light a cambox drives is refused by the server too, unsent; once
    // it is switched off, the driver last seen still refuses it, and the
    // page shows it so, with no change.
    const post = async (letter: string, number: number) =>
      (await page.request.post(`/api/services/${encodeURIComponent(ID)}/tally`, { data: { letter, number } })).json();
    r = await post("C", 4);
    expect([r.ok, r.sent, r.message]).toEqual([false, false, "refused: light C is driven by a cambox: it shows its cambox's camera"]);
    await tally("/_test/off?letter=C", { method: "POST" });
    await expect.poll(async () => (await services())?.status?.links?.length, { timeout: 15_000 }).toBe(2);
    await expect(row("C").getByTestId("tally-camera")).toHaveText("not connected", { timeout: 30_000 });
    // The lines moved after A's answer: the answer is gone.
    await expect(note).toHaveCount(0);
    // The service's own `drivers` (camera-box issue 1587) says C is a
    // cambox's while it is off.
    expect((await services())?.status?.drivers?.C).toBe("cambox");
    await expect(row("C").getByTestId("tally-driven")).toHaveText("cambox (last seen)");
    await expect(row("C").getByTestId("tally-change")).toHaveCount(0);
    r = await post("C", 4);
    expect([r.ok, r.sent, r.message]).toEqual([false, false, "refused: light C was last seen driven by a cambox: it shows its cambox's camera"]);
    // A strih-tally without `drivers`: the server's own memory stands in.
    await tally("/_test/drivers?on=0", { method: "POST" });
    await expect.poll(async () => {
      const s = await services();
      return [s?.status && "drivers" in s.status, s?.tally_drivers?.C];
    }, { timeout: 15_000 }).toEqual([false, "cambox"]);
    // The page's next read of the services, after the change.
    await page.waitForResponse((res) => res.url().endsWith("/api/services"), { timeout: 30_000 });
    await expect(row("C").getByTestId("tally-driven")).toHaveText("cambox (last seen)");
    await expect(row("C").getByTestId("tally-change")).toHaveCount(0);
    r = await post("C", 5);
    expect([r.ok, r.sent, r.message]).toEqual([false, false, "refused: light C was last seen driven by a cambox: it shows its cambox's camera"]);

    // A refusal through the page: B is plugged into a cambox while its
    // dialog is open; the server reads it now, refuses, and the words show.
    await row("B").getByTestId("tally-change").click();
    await expect(dialog.getByTestId("tally-number")).toHaveValue("3");
    await tally("/_test/driver?letter=B&by=cambox", { method: "POST" });
    await dialog.getByTestId("tally-number").fill("6");
    reply = answer();
    await dialog.getByTestId("tally-set").click();
    r = await (await reply).json();
    expect([r.ok, r.sent]).toEqual([false, false]);
    await expect(dialog).toHaveCount(0);
    await expect(note).toHaveText("refused: light B is driven by a cambox: it shows its cambox's camera");
    await expect(note).toHaveClass(/\berror\b/);
    await expect(row("B").getByTestId("tally-driven")).toHaveText("cambox", { timeout: 15_000 });
    await expect(row("B").getByTestId("tally-change")).toHaveCount(0);
    expect((await heard()).length).toBe(2);

    // Every set and refusal is logged, newest first: the light, before,
    // asked, after.
    const now = await (await page.request.get("/api/changes")).json();
    const mine = newEntries(before, now).filter((e: any) => e.kind === "tally");
    expect(mine.map((e: any) => [e.what, e.rx_device, e.rx_label, e.name_before, e.name_asked, e.name_after, e.ok])).toEqual([
      ["B", ID, NOSETTINGS.app, "cam3", "cam6", null, false],
      ["C", ID, NOSETTINGS.app, "not connected", "cam5", null, false],
      ["C", ID, NOSETTINGS.app, "not connected", "cam4", null, false],
      ["C", ID, NOSETTINGS.app, "cam2", "cam4", null, false],
      ["A", ID, NOSETTINGS.app, "not connected", "cam4", "not connected", true],
      ["B", ID, NOSETTINGS.app, "cam5", "cam3", "cam3", true],
    ]);
    // The Changes page says it in words.
    await nav(page, "changes");
    const logged = page
      .getByTestId("change-row")
      .filter({ hasText: `tally light B @ ${NOSETTINGS.app} ${ID}` })
      .filter({ hasText: "set and read back: light B shows cam3" });
    await expect(logged.first()).toContainText("cam5", { timeout: 15_000 });
    // Before, asked and after as cells: a refusal has no after (a dash,
    // never "default"); a stored number's light is not connected either side.
    const cells4 = async (r: Locator) => (await r.locator("td").allInnerTexts()).slice(3, 6).map((t) => t.trim());
    expect(await cells4(logged.first())).toEqual(["cam5", "cam3", "cam3"]);
    const refusedRow = page
      .getByTestId("change-row")
      .filter({ hasText: `tally light B @ ${NOSETTINGS.app} ${ID}` })
      .filter({ hasText: "refused: light B is driven by a cambox" });
    expect(await cells4(refusedRow.first())).toEqual(["cam3", "cam6", "—"]);
    const stored = page.getByTestId("change-row").filter({ hasText: `tally light A @ ${NOSETTINGS.app} ${ID}` });
    await expect(stored.first()).toContainText("stored as wanted: light A takes cam4 when it joins");
    expect(await cells4(stored.first())).toEqual(["not connected", "cam4", "not connected"]);
    await expect(page.getByTestId("change-row").filter({ hasText: `tally light ` }).filter({ hasText: "default" })).toHaveCount(0);
  } finally {
    await tally("/_test/reset", { method: "POST" });
  }
  expect(msgs).toEqual([]);
});
