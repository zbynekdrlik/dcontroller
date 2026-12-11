import { test, expect, type ConsoleMessage } from "@playwright/test";
import { NOSETTINGS, nav, newEntries } from "../env";

// Tally lights (#246, owner 11.12.2026: on the Map, in strih-tally's box):
// the service's panel lists one line per letter; a WiFi light's number is
// changed through a confirmed dialog, sent by the server over the service's
// WebSocket, read back and logged; a light a cambox drives offers no
// change. The service is the suite's stand-in strih-tally
// (`global-setup.ts` `startNoSettings`).
const ID = NOSETTINGS.at;
const tally = (path: string, init?: RequestInit) => fetch(`http://${ID}${path}`, init);
const heard = async () => (await (await tally("/_test/heard")).json()) as { text: string; agent: string }[];

test("a tally light's number is set from the Map, read back and logged", async ({ page }) => {
  test.setTimeout(120_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));
  await tally("/_test/reset", { method: "POST" });
  try {
    // The server's read of the stand-in: three links, the lights first read.
    const links = async () =>
      ((await (await page.request.get("/api/services")).json()) as any[]).find((s) => s.id === ID)?.status?.links?.map((l: any) => l.to).join(",") ?? "";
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
    await row("B").getByTestId("tally-change").click();
    await dialog.getByTestId("tally-number").fill("100");
    await expect(dialog.getByTestId("tally-set")).toBeDisabled();
    await dialog.getByTestId("tally-number").fill("3");
    await expect(dialog.getByTestId("tally-set")).toHaveText("Set cam3");
    await expect(dialog.getByTestId("tally-set")).toBeEnabled();
    const answer = page.waitForResponse((r) => r.url().endsWith("/tally") && r.request().method() === "POST");
    await dialog.getByTestId("tally-set").click();
    const reply = await (await answer).json();
    expect([reply.ok, reply.sent, reply.message]).toEqual([true, true, "set and read back: light B shows cam3"]);
    await expect(dialog).toHaveCount(0);
    await expect(actions.getByTestId("tally-note")).toHaveText("set and read back: light B shows cam3");
    await expect(actions.getByTestId("tally-note")).toHaveClass(/\bok\b/);
    // The panel reads it back: camera and wanted both cam3.
    await expect(row("B").getByTestId("tally-camera")).toHaveText("cam3", { timeout: 15_000 });
    await expect(row("B").getByTestId("tally-wanted")).toHaveText("cam3");
    // The service got the one command, from dcontroller.
    const got = await heard();
    expect(got.map((h) => h.text)).toEqual(["SET-ID-OF B 3"]);
    expect(got[0].agent).toMatch(/^dcontroller\/\d/);
    // A light a cambox drives is refused by the server too, unsent.
    const refused = await (await page.request.post(`/api/services/${encodeURIComponent(ID)}/tally`, { data: { letter: "C", number: 4 } })).json();
    expect([refused.ok, refused.sent, refused.message]).toEqual([false, false, "refused: light C is driven by a cambox: it shows its cambox's camera"]);
    expect((await heard()).length).toBe(1);

    // Both are logged, newest first: who, the light, before, asked, after.
    const now = await (await page.request.get("/api/changes")).json();
    const mine = newEntries(before, now).filter((e: any) => e.kind === "tally");
    expect(mine.map((e: any) => [e.what, e.rx_device, e.rx_label, e.name_before, e.name_asked, e.name_after, e.ok])).toEqual([
      ["C", ID, NOSETTINGS.app, "cam2", "cam4", null, false],
      ["B", ID, NOSETTINGS.app, "cam5", "cam3", "cam3", true],
    ]);
    // The Changes page says it in words.
    await nav(page, "changes");
    const logged = page.getByTestId("change-row").filter({ hasText: `tally light B @ ${NOSETTINGS.app} ${ID}` });
    await expect(logged.first()).toContainText("cam5", { timeout: 15_000 });
    await expect(logged.first()).toContainText("set and read back: light B shows cam3");
  } finally {
    await tally("/_test/reset", { method: "POST" });
  }
  expect(msgs).toEqual([]);
});
