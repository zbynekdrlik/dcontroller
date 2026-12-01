import { test, expect, type ConsoleMessage } from "@playwright/test";
import { nav } from "../env";

// The device global-setup.ts runs: RX "Stage L" takes its own TX "Mix L".
const DEVICE = "dc-e2e-device";

test.describe("routing matrix", () => {
  let console_msgs: string[];

  test.beforeEach(async ({ page }) => {
    console_msgs = [];
    page.on("console", (m: ConsoleMessage) => {
      if (m.type() === "error" || m.type() === "warning") console_msgs.push(`${m.type()}: ${m.text()}`);
    });
    page.on("pageerror", (e) => console_msgs.push(`pageerror: ${e.message}`));
  });

  test("shows the subscription at device and channel level", async ({ page }) => {
    await page.goto("/#routing");
    await expect(page.getByTestId("tab-routing")).toHaveClass(/\bon\b/);
    const matrix = page.getByTestId("matrix");
    const devCell = matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}"][data-tx="${DEVICE}"]`);
    // Discovery plus the first ARC read.
    await expect(devCell).toHaveText("1", { timeout: 30_000 });
    await expect(devCell).toHaveClass(/\bcell\b/);
    // Since #123 the device cell also carries the connection's last hour,
    // and the suite's device loses packets as it starts: any state is a
    // coloured cell (the next test checks which colour).
    await expect(devCell).toHaveClass(/\b(ok|warn|err)\b/);

    // Open the receiver: one row per RX channel; the collapsed TX device names the source channel.
    await matrix.locator(`[data-testid="rx-device"][data-name="${DEVICE}"]`).click();
    const stageL = matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}/Stage L"][data-tx="${DEVICE}"]`);
    await expect(stageL).toHaveText("1 · Mix L");
    await expect(matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}/Stage R"][data-tx="${DEVICE}"]`)).toHaveText("");

    // Open the transmitter: one column per TX channel; the dot sits at Stage L × Mix L only.
    await matrix.locator(`[data-testid="tx-device"][data-name="${DEVICE}"]`).click();
    const hit = matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}/Stage L"][data-tx="${DEVICE}/Mix L"]`);
    await expect(hit).toHaveText("●");
    await expect(matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}/Stage L"][data-tx="${DEVICE}/Mix R"]`)).toHaveText("");
    const dots = matrix.locator('[data-testid="cell"]', { hasText: "●" });
    await expect(dots).toHaveCount(1);

    // Opened devices stay open across two refreshes (3 s each).
    await page.waitForTimeout(7_000);
    await expect(hit).toHaveText("●");

    // Closing the receiver hides its channel rows again.
    await matrix.locator(`[data-testid="rx-device"][data-name="${DEVICE}"]`).click();
    await expect(hit).toHaveCount(0);
    expect(console_msgs).toEqual([]);
  });

  test("a device cross-point carries the connection's state and leads to it on the Map", async ({ page }) => {
    // #123: the matrix said how many subscriptions and whether they receive
    // now; the connection's last hour (late packets) was on the Map alone.
    await page.goto("/#routing");
    const matrix = page.getByTestId("matrix");
    const devCell = matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}"][data-tx="${DEVICE}"]`);
    await expect(devCell).toHaveText("1", { timeout: 30_000 });
    // Once the latency reader has the connection, the cell names its state
    // in the Map's words.
    await expect(devCell).toHaveAttribute("data-link", /^(ok|warn|bad)$/, { timeout: 40_000 });
    // What the receiver reports now comes first (the suite's device takes
    // its own channel, which other tests stop and start), then the last hour.
    await expect(devCell).toHaveAttribute(
      "title",
      /^1 subscription, (receiving|not receiving) · [^·]+ · click: this connection on the Map$/,
    );
    const state = await devCell.getAttribute("data-link");
    const now = (await devCell.getAttribute("title"))!.includes("not receiving");
    // The colour is the worse of the two.
    if (state === "bad") await expect(devCell).toHaveClass(/\berr\b/);
    else if (state === "ok" && !now) await expect(devCell).toHaveClass(/\bok\b/);
    else await expect(devCell).toHaveClass(/\b(warn|err)\b/);
    // A cell with no subscription is no link.
    const empty = matrix.locator('[data-testid="cell"]:not([data-link])').first();
    await expect(empty.locator("a")).toHaveCount(0);
    // The click opens that connection on the Map, with the same state.
    await devCell.locator("a").click();
    await expect(page).toHaveURL(new RegExp(`#map/link/${DEVICE}/${DEVICE}$`));
    await expect(page.getByTestId("tab-map")).toHaveClass(/\bon\b/);
    await expect(page.getByTestId("map-title")).toHaveText(`${DEVICE} → ${DEVICE}`, { timeout: 30_000 });
    await expect(page.getByTestId("map-auto")).toHaveCount(0);
    const line = page.locator(`[data-testid="map-edge"][data-from="${DEVICE}"][data-to="${DEVICE}"]`);
    await expect(line).toHaveAttribute("data-state", state!);
    expect(console_msgs).toEqual([]);
  });

  test("the hovered cross-point lights its row and column up to both names", async ({ page }) => {
    await page.goto("/#routing");
    const matrix = page.getByTestId("matrix");
    await expect(matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}"][data-tx="${DEVICE}"]`)).toHaveText("1", {
      timeout: 30_000,
    });
    await matrix.locator(`[data-testid="rx-device"][data-name="${DEVICE}"]`).click();
    await matrix.locator(`[data-testid="tx-device"][data-name="${DEVICE}"]`).click();
    const lit = (loc: ReturnType<typeof matrix.locator>) => loc.evaluate((e) => getComputedStyle(e).backgroundImage !== "none");
    const rxHead = matrix.locator(`[data-testid="rx-channel-head"][data-name="${DEVICE}/Stage R"]`);
    const txHead = matrix.locator(`[data-testid="tx-channel-head"][data-name="${DEVICE}/Talkback"]`);
    const otherRx = matrix.locator(`[data-testid="rx-channel-head"][data-name="${DEVICE}/Stage L"]`);
    const rowCell = matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}/Stage R"][data-tx="${DEVICE}/Mix L"]`);
    const colCell = matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}/Spare 3"][data-tx="${DEVICE}/Talkback"]`);
    const away = matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}/Spare 3"][data-tx="${DEVICE}/Mix L"]`);
    expect(await lit(rxHead)).toBe(false);

    await matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}/Stage R"][data-tx="${DEVICE}/Talkback"]`).hover();
    await expect.poll(() => lit(rxHead)).toBe(true);
    expect(await lit(txHead)).toBe(true);
    expect(await lit(rowCell)).toBe(true);
    expect(await lit(colCell)).toBe(true);
    expect(await lit(otherRx)).toBe(false);
    expect(await lit(away)).toBe(false);
    // The device headers of that row and column light too.
    expect(await lit(matrix.locator(`[data-testid="rx-device"][data-name="${DEVICE}"]`))).toBe(true);
    expect(await lit(matrix.locator(`[data-testid="tx-device"][data-name="${DEVICE}"]`))).toBe(true);

    // It stays on the hovered cell across a refresh, and goes when the mouse leaves.
    await page.waitForResponse((r) => r.url().endsWith("/api/devices"));
    expect(await lit(rxHead)).toBe(true);
    await page.getByTestId("status").hover();
    await expect.poll(() => lit(rxHead)).toBe(false);
    expect(console_msgs).toEqual([]);
  });

  test("headers carry live levels: the loudest channel folded, each channel open", async ({ page }) => {
    // dstack's device answers a meter subscription with silence (-126 dBFS).
    await page.goto("/#routing");
    const matrix = page.getByTestId("matrix");
    const txDev = matrix.locator(`[data-testid="tx-device"][data-name="${DEVICE}"]`);
    const rxDev = matrix.locator(`[data-testid="rx-device"][data-name="${DEVICE}"]`);
    const txBar = txDev.getByTestId("lvl");
    const rxBar = rxDev.getByTestId("lvl");
    // Folded: one bar each, naming the loudest channel and its level.
    await expect(txBar).toHaveAttribute("title", /^(1 · Mix L|2 · Mix R|3 · Talkback|4 · Click) < -60 dB$/, { timeout: 30_000 });
    await expect(rxBar).toHaveAttribute("title", /^(1 · Stage L|2 · Stage R|3 · Spare 3|4 · Spare 4) < -60 dB$/);
    await expect(txBar).toHaveAttribute("data-dir", "tx");
    await expect(rxBar).toHaveAttribute("data-dir", "rx");
    // Silence fills nothing.
    // A folded TX device is a narrow column (#123): its bar stands upright.
    await expect(txBar.locator("span")).toHaveAttribute("style", "height: 0.0%");

    // The page reads what the server has for the device.
    const lv = await page.evaluate((d) => fetch(`/api/levels?devices=${d}`).then((r) => r.json()), DEVICE);
    expect(lv.map((m: { device: string }) => m.device)).toEqual([DEVICE]);
    expect(lv[0].tx.map((c: { label: string }) => c.label)).toEqual(["Mix L", "Mix R", "Talkback", "Click"]);

    // Unfolded: the device's bar moves to a bar per channel.
    await txDev.click();
    await rxDev.click();
    await expect(txBar).toHaveCount(0);
    await expect(rxBar).toHaveCount(0);
    const mixL = matrix.locator(`[data-testid="tx-channel-head"][data-name="${DEVICE}/Mix L"]`).getByTestId("lvl");
    await expect(mixL).toHaveAttribute("title", "1 · Mix L < -60 dB");
    await expect(mixL).toHaveClass(/\bv\b/);
    await expect(mixL.locator("span")).toHaveAttribute("style", "height: 0.0%");
    await expect(matrix.locator('[data-testid="tx-channel-head"] [data-testid="lvl"]')).toHaveCount(4);
    const stageR = matrix.locator(`[data-testid="rx-channel-head"][data-name="${DEVICE}/Stage R"]`).getByTestId("lvl");
    await expect(stageR).toHaveAttribute("title", "2 · Stage R < -60 dB");
    await expect(matrix.locator('[data-testid="rx-channel-head"] [data-testid="lvl"]')).toHaveCount(4);
    expect(console_msgs).toEqual([]);
  });

  test("an unfolded matrix keeps its scroll position across refreshes", async ({ page }) => {
    // A small window, so the unfolded matrix scrolls inside its box.
    await page.setViewportSize({ width: 480, height: 330 });
    await page.goto("/#routing");
    const matrix = page.getByTestId("matrix");
    await expect(matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}"][data-tx="${DEVICE}"]`)).toHaveText("1", {
      timeout: 30_000,
    });
    await matrix.locator(`[data-testid="rx-device"][data-name="${DEVICE}"]`).click();
    await matrix.locator(`[data-testid="tx-device"][data-name="${DEVICE}"]`).click();
    const wrap = page.locator(".matrix-wrap");
    await expect(matrix.locator('[data-testid="cell"]', { hasText: "●" })).toHaveCount(1);
    const room = await wrap.evaluate((e) => ({ y: e.scrollHeight - e.clientHeight, x: e.scrollWidth - e.clientWidth }));
    expect(room.y).toBeGreaterThan(20);
    await wrap.evaluate((e) => {
      e.scrollTop = 20;
      e.scrollLeft = Math.min(30, e.scrollWidth - e.clientWidth);
    });
    const at = await wrap.evaluate((e) => ({ y: e.scrollTop, x: e.scrollLeft }));
    // Two device refreshes (3 s each) later, the box shows the same place.
    for (let i = 0; i < 2; i++) await page.waitForResponse((r) => r.url().endsWith("/api/devices"));
    await page.waitForTimeout(300);
    expect(await page.locator(".matrix-wrap").evaluate((e) => ({ y: e.scrollTop, x: e.scrollLeft }))).toEqual(at);
    expect(console_msgs).toEqual([]);
  });

  test("every channel shows its number, the confirm dialog names both and the search finds a number (#176)", async ({ page }) => {
    await page.goto("/#routing");
    const matrix = page.getByTestId("matrix");
    await expect(matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}"][data-tx="${DEVICE}"]`)).toHaveText("1", {
      timeout: 30_000,
    });
    await matrix.locator(`[data-testid="rx-device"][data-name="${DEVICE}"]`).click();
    await matrix.locator(`[data-testid="tx-device"][data-name="${DEVICE}"]`).click();
    // TX and RX headers: `n · name`, in the device's own numbering.
    await expect(matrix.locator('[data-testid="tx-channel-head"] > span:first-child')).toHaveText([
      "1 · Mix L",
      "2 · Mix R",
      "3 · Talkback",
      "4 · Click",
    ]);
    await expect(matrix.locator('[data-testid="rx-channel-head"] > span:first-child')).toHaveText([
      "1 · Stage L",
      "2 · Stage R",
      "3 · Spare 3",
      "4 · Spare 4",
    ]);
    // A click on a cross-point: the question names both channel numbers. Cancelled, nothing changes.
    await matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}/Spare 4"][data-tx="${DEVICE}/Talkback"]`).click();
    await expect(page.getByTestId("confirm-text")).toHaveText(`Subscribe ${DEVICE} 4 · Spare 4 to ${DEVICE} 3 · Talkback?`);
    await page.getByTestId("cancel-change").click();
    await expect(page.getByTestId("confirm-dialog")).toHaveCount(0);
    // Changing the source of Stage L: the current one is numbered too.
    await matrix.locator(`[data-testid="cell"][data-rx="${DEVICE}/Stage L"][data-tx="${DEVICE}/Click"]`).click();
    await expect(page.getByTestId("confirm-text")).toHaveText(
      `Change ${DEVICE} 1 · Stage L from ${DEVICE} 1 · Mix L to ${DEVICE} 4 · Click?`,
    );
    await page.getByTestId("cancel-change").click();

    // Search by number: channel 3 on each side, nothing else; the box
    // keeps its focus while each keystroke rebuilds the matrix.
    const find = page.getByTestId("routing-find");
    await find.fill("3");
    await expect(matrix.locator('[data-testid="tx-channel-head"] > span:first-child')).toHaveText(["3 · Talkback"]);
    await expect(matrix.locator('[data-testid="rx-channel-head"] > span:first-child')).toHaveText(["3 · Spare 3"]);
    await page.waitForResponse((r) => r.url().endsWith("/api/devices"));
    await expect(find).toBeFocused();
    // By name, case aside; a search for nothing says so.
    await find.fill("mix");
    await expect(matrix.locator('[data-testid="tx-channel-head"] > span:first-child')).toHaveText(["1 · Mix L", "2 · Mix R"]);
    // No RX channel answers: every receiver stays, to route the found source to.
    await expect(matrix.locator('[data-testid="rx-channel-head"]')).toHaveCount(4);
    await find.fill("no such channel");
    await expect(page.getByTestId("routing-find-none")).toHaveText("No channel or device answers “no such channel”.");
    // Emptied: everything as the user left it (both devices open).
    await find.fill("");
    await expect(matrix.locator('[data-testid="tx-channel-head"]')).toHaveCount(4);
    await expect(matrix.locator('[data-testid="rx-channel-head"]')).toHaveCount(4);
    // The device card numbers its source and its TX channels the same way.
    await page.goto(`/#map/device/${DEVICE}`);
    const card = page.getByTestId("map-device-body");
    await expect(card.getByTestId("rx-channel").first().getByTestId("rx-source")).toHaveText(`${DEVICE} 1 · Mix L`, {
      timeout: 30_000,
    });
    expect(console_msgs).toEqual([]);
  });

  test("tabs switch between routing and the map and keep the view in the URL", async ({ page }) => {
    await page.goto("/#routing");
    await nav(page, "map");
    await expect(page).toHaveURL(/#map$/);
    await expect(page.locator(`[data-testid="map-node"][data-node="${DEVICE}"]`)).toBeVisible({ timeout: 30_000 });
    await page.reload();
    await expect(page.getByTestId("tab-map")).toHaveClass(/\bon\b/);
    await nav(page, "routing");
    await expect(page.getByTestId("matrix")).toBeVisible();
    expect(console_msgs).toEqual([]);
  });
});
