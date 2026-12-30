import { test, expect, type ConsoleMessage, type Dialog } from "@playwright/test";
import { spawn, type ChildProcess } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import type { AddressInfo } from "node:net";
import { join, resolve } from "node:path";
import { nav, root, run } from "../env";

// The broadcast's sound beside its picture (#457): how late it is and the
// button that puts it right, with a server of its own, because the suite's
// one has no broadcast. The three services of a stream PC are doubles on
// loopback: restreamer (it is on the air), OBS (it holds the sound back)
// and the lip-sync measurement (a clip measured every few minutes; here
// each has its time in its answer, so no test waits for one).

type Status = Record<string, unknown>;

/** A rig service: its status, and a config that takes a `PUT` with `If-Match`. */
class Double {
  puts: string[] = [];
  private rev = 1;
  private server: Server;
  constructor(public status: Status, public config: Status | null = null) {
    this.server = createServer((req, res) => {
      let raw = "";
      req.on("data", (c: Buffer) => (raw += c.toString()));
      req.on("end", () => {
        const send = (code: number, body: object) => {
          res.writeHead(code, { "content-type": "application/json", etag: `"r${this.rev}"` });
          res.end(JSON.stringify(body));
        };
        const at = `${req.method} ${req.url}`;
        if (at === "GET /api/status") return send(200, this.status);
        if (at === "GET /api/config" && this.config) return send(200, this.config);
        if (at === "PUT /api/config" && this.config) {
          if (req.headers["if-match"] !== `"r${this.rev}"`) return send(412, { error: "changed since it was read" });
          this.config = JSON.parse(raw);
          this.puts.push(raw);
          this.rev += 1;
          return send(200, this.config!);
        }
        send(404, { error: "not found" });
      });
    });
  }
  async start(): Promise<string> {
    await new Promise<void>((ok) => this.server.listen(0, "127.0.0.1", ok));
    return `127.0.0.1:${(this.server.address() as AddressInfo).port}`;
  }
  stop() {
    this.server.close();
    this.server.closeAllConnections();
  }
}

const now = () => Math.floor(Date.now() / 1000);
const machine = { name: "stream-e2e", addresses: ["127.0.0.1"] };
const service = (app: string, more: object = {}) => ({ app, version: "1.0.0", run_id: "1", health: "ok", problems: [], contract: 2, state: "on", machine, ...more });
/** What the measurement says of a clip: the picture minus the sound. */
const clip = (epoch: number, offset: number | null) => {
  const bad = offset !== null && Math.abs(offset) >= 30;
  const problems = bad ? ["E2E: the sound is behind the picture"] : [];
  return service("lipsync", {
    machine: { name: "gpu-e2e", addresses: ["127.0.0.9"] },
    health: bad ? "bad" : "ok",
    problems,
    venues: { e2e: { health: bad ? "bad" : "ok", problems, epoch, offset_ms: offset, confidence: offset === null ? null : 5.7 } },
  });
};

test("a sound beside its picture is said in ms and put right by one confirmed press", async ({ page }) => {
  test.setTimeout(240_000);
  const msgs: string[] = [];
  page.on("console", (m: ConsoleMessage) => {
    if (m.type() === "error" || m.type() === "warning") msgs.push(`${m.type()}: ${m.text()}`);
  });
  page.on("pageerror", (e) => msgs.push(`pageerror: ${e.message}`));

  const restreamer = new Double(service("restreamer", { event_live: true, obs_streaming: true }));
  const obs = new Double(service("obs"), { version: 1, inputs: { "JXS PGM src": { pin_ms: 163 } }, program_audio_offset_ms: 364 });
  const measure = new Double(clip(now(), null));
  const [r, o, m] = [await restreamer.start(), await obs.start(), await measure.start()];
  const dir = mkdtempSync(join(run, "lipsync-"));
  const probe = createServer();
  await new Promise<void>((ok) => probe.listen(0, "127.0.0.1", ok));
  const port = (probe.address() as AddressInfo).port;
  await new Promise((ok) => probe.close(ok));
  const config = join(dir, "config.toml");
  writeFileSync(
    config,
    `bind = "127.0.0.1:${port}"\nweb_dir = "${resolve(root, "crates/web/dist")}"\nchanges_log = "${join(dir, "changes.jsonl")}"\nhistory_db = "${join(dir, "history.db")}"\n` +
      [r, o, m].map((at) => `[[services]]\naddress = "${at}"\n`).join("") +
      `[[event]]\nname = "lip-sync"\nservice = "${m}"\npointer = "/venues/e2e/health"\nequals = "ok"\n` +
      `[alarms]\nproduction = { service = "${r}", pointer = "/event_live", on_air = "/obs_streaming" }\n` +
      `[lipsync]\nservice = "${m}"\nvenue = "e2e"\n`,
  );
  const server: ChildProcess = spawn(resolve(root, "target/debug/mcontrol"), [config], { stdio: "ignore" });
  const url = `http://127.0.0.1:${port}`;
  const get = async (path: string) => (await page.request.get(`${url}${path}`)).json();
  try {
    await expect.poll(() => page.request.get(`${url}/healthz`).then((x) => x.ok(), () => false), { timeout: 30_000 }).toBe(true);
    await page.goto(`${url}/#map`);
    const head = page.getByTestId("map-tiles-top");
    const tile = head.getByTestId("tile-lipsync");
    const fix = head.getByTestId("lipsync-fix");
    const slow = { timeout: 45_000 };
    await expect(head.getByTestId("tile-on-air")).toBeVisible(slow);
    await expect(tile).toHaveText("Lip syncbeing measured", slow);
    await expect(tile).toHaveClass(/\bidle\b/);

    // One clip beside the band: said, nothing offered.
    measure.status = clip(now() - 5, -80);
    await expect(tile).toHaveText("Lip syncsound 80 ms late, measured once", slow);
    await expect(tile).toHaveClass(/\bwarn\b/);
    await expect(fix).toHaveCount(0);
    // A second one: sure, and said once in the head. The measurement's own
    // red word about it stands in the event set and not beside the tile.
    measure.status = clip(now(), -80);
    await expect(tile).toHaveText("Lip syncsound 80 ms late", slow);
    await expect(tile).toHaveClass(/\bbad\b/);
    await expect(fix).toHaveText("Fix it…");
    expect((await get("/api/readiness")).items[0]).toMatchObject({ name: "lip-sync", state: "idle", why: "E2E: the sound is behind the picture" });
    await expect(head.getByText("lip-sync", { exact: true })).toHaveCount(0);

    // Asked first; a no sends nothing.
    const asked: string[] = [];
    const answer = (yes: boolean) =>
      page.once("dialog", (d: Dialog) => {
        asked.push(d.message());
        void (yes ? d.accept() : d.dismiss());
      });
    answer(false);
    await fix.click();
    const question = "Move the broadcast's sound on obs · stream-e2e: 364 ms → 284 ms?";
    expect(asked).toEqual([question]);
    expect(obs.puts).toEqual([]);
    await expect(fix).toBeEnabled();
    answer(true);
    await fix.click();
    await expect(head.getByTestId("lipsync-note")).toHaveText("saved and read back: 1 field changed", slow);
    expect(asked).toEqual([question, question]);
    // OBS holds the new value, and nothing else of its config moved.
    expect(obs.config).toEqual({ version: 1, inputs: { "JXS PGM src": { pin_ms: 163 } }, program_audio_offset_ms: 284 });
    expect(obs.puts).toHaveLength(1);
    // What was measured before says nothing any more.
    await expect(tile).toHaveText("Lip syncbeing measured", slow);
    await expect(fix).toHaveCount(0);

    // The next clip that counts was made long enough after the change.
    measure.status = clip(now() + 300, 0);
    await expect(tile).toHaveText("Lip syncok", slow);
    await expect(tile).toHaveClass(/\bok\b/);
    await expect(head.getByTestId("lipsync-note")).toHaveCount(0);

    // Off the air: nothing is said of a sound nobody hears.
    restreamer.status = service("restreamer", { event_live: true, obs_streaming: false });
    await expect(tile).toHaveCount(0, slow);

    // The change is in Changes, with both values.
    await nav(page, "changes");
    const row = page.getByTestId("change-row").first();
    await expect(row).toContainText("program_audio_offset_ms: 364");
    await expect(row).toContainText("program_audio_offset_ms: 284");
    expect(msgs).toEqual([]);
  } finally {
    server.kill();
    for (const d of [restreamer, obs, measure]) d.stop();
    rmSync(dir, { recursive: true, force: true });
  }
});
