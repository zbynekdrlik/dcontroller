import { spawn, type ChildProcess } from "node:child_process";
import { copyFileSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { resolve } from "node:path";
import { createServer, type Server } from "node:http";
import { DSYNC, INTERCOM, NOSETTINGS, SERVICE, VDISPLAY, VIDEO, run, root, routed } from "./env";
import { startSwitches } from "./fake-switch";

// The stand-in dsync service node: its status, as dsync's contract names
// the fields (the ones it says are no health, `offset_ns` and `settled`,
// included: the server must not read them). `schema` is the contract's
// version: absent on an older dsync, 2 on one this dcontroller does not read.
// A spec can make it lose its lock and get it back (`GET /lock?locked=0`,
// `?locked=1`), for the alarm a lost lock raises on every page (#124).
// camera-box's node list and its two nodes (#124 phase 1), as its draft
// contract names the fields (camera-box#1540). The OBS node's input loses
// one frame per read from its fourth read on; the cambox loses one frame
// per read at its own capture from its fourth read on.
function startVideo(): Promise<Server[]> {
  const listen = (at: string, answer: (url: string) => object | null): Promise<Server> => {
    const [host, port] = at.split(":");
    return new Promise((ok, fail) => {
      const server = createServer((req, res) => {
        const body = answer(req.url ?? "");
        if (body === null) {
          res.writeHead(404).end();
          return;
        }
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify(body));
      });
      server.once("error", fail);
      server.listen(Number(port), host, () => ok(server));
    });
  };
  let reads = 0;
  let camReads = 0;
  const list = listen(VIDEO.list, (url) =>
    url === "/video-nodes.json"
      ? {
          schema: 1,
          venue: "e2e",
          nodes: [
            { name: VIDEO.cam, kind: "cambox", url: `http://${VIDEO.nodes}/cam.json` },
            { name: VIDEO.obs, kind: "obs", url: `http://${VIDEO.nodes}/obs.json` },
          ],
        }
      : null,
  );
  const nodes = listen(VIDEO.nodes, (url) => {
    const head = { schema: 1, read_at: new Date().toISOString(), run_start: "2026-11-20T00:00:00Z", run_id: "e2e:1" };
    // A cambox's read as camera-box 1.8.19 serves it: its outputs, the same
    // flows their receivers report, and an NDI output whose sink is null.
    if (url === "/cam.json") {
      camReads += 1;
      return {
        ...head,
        node: VIDEO.cam,
        kind: "cambox",
        counters_since: "2026-11-20T00:00:01Z",
        capture_frames: camReads * 500,
        capture_lost: Math.max(0, camReads - 3),
        capture_dropped: 0,
        capture_corrupted: 0,
        connections: [
          { id: `ndi:${VIDEO.cam}->usb`, kind: "ndi", direction: "out", source: VIDEO.cam, sink: null, sink_input: null, stream_name: "usb", latency_ms: null, frames_sent: 1000, frames_skipped: 0, frames_duplicated: 0, counters_since: "2026-11-20T00:00:01Z" },
          { id: `jxs:${VIDEO.cam}->10.199.0.9:7002`, kind: "jxs", direction: "out", source: VIDEO.cam, sink: "10.199.0.9:7002", sink_input: null, stream_name: null, latency_ms: 16, frames_sent: 1000, counters_since: "2026-11-20T00:00:01Z" },
        ],
      };
    }
    if (url !== "/obs.json") return null;
    reads += 1;
    return {
      ...head,
      node: VIDEO.obs,
      kind: "obs",
      connections: [
        {
          id: VIDEO.conn,
          source: VIDEO.cam,
          sink: VIDEO.obs,
          sink_input: "JXS cam-e2e src",
          kind: "jxs",
          direction: "in",
          latency_ms: 40 + (reads % 3),
          frames_received: reads * 500,
          frames_duplicated: 0,
          frames_skipped: 0,
          // camera-box's OBS read names a JPEG XS loss in lost slices.
          slices_lost: Math.max(0, reads - 3),
          slices_concealed: 0,
          relocks: 0,
          decoder_opens: 1,
          counters_since: "2026-11-20T00:00:02Z",
        },
        // OBS's Dante audio, as camera-box reports it: no video line (#124,
        // owner 5.12); its loss is said on the OBS box.
        {
          id: `dante:${VIDEO.obs}:dante-input`,
          source: null,
          sink: VIDEO.obs,
          sink_input: "dante-input",
          kind: "dante",
          direction: "in",
          latency_ms: null,
          frames_received: reads * 500,
          frames_lost: reads * 7,
          frames_duplicated: 0,
          frames_skipped: 0,
          counters_since: "2026-11-20T00:00:02Z",
        },
      ],
    };
  });
  return Promise.all([list, nodes]);
}

// The rig service's test double (#197): the common contract as small as
// it gets. Its health is its own: "warn" while its NDI source is "CAM 1"
// (not found), "ok" on "CAM 2". A save takes If-Match (412 when stale) and
// refuses the mode 1280x720@50 with a 400 naming the field (a rule its
// schema does not state, so only the service can refuse it).
function startService(at: string): Promise<Server> {
  const first = () => ({ ndi: { source: "CAM 1" }, output: { mode: "1920x1080@50" }, volume_db: -6, mute: false });
  let config: any = first();
  let rev = 1;
  const etag = () => `"rev${rev}"`;
  const schema = {
    title: "Config",
    type: "object",
    properties: {
      ndi: { title: "NDI", type: "object", properties: { source: { title: "Source", type: ["string", "null"], "x-options": "ndi", description: "The NDI source shown" } } },
      output: { title: "Output", type: "object", properties: { mode: { title: "Mode", type: "string", "x-options": "modes" } } },
      volume_db: { title: "Volume", type: "number", minimum: -60, maximum: 12, unit: "dB" },
      mute: { title: "Mute", type: "boolean" },
    },
  };
  const status = () => {
    const found = config.ndi.source === "CAM 2";
    return {
      app: "e2e-display",
      version: "1.2.3",
      run_id: "e2e-run",
      health: found ? "ok" : "warn",
      problems: found ? [] : [`NDI source not found: ${config.ndi.source}`],
      ndi_connected: found,
      fps: found ? 50 : 0,
    };
  };
  const [host, port] = at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      const send = (code: number, body: object, tag = false) => {
        res.writeHead(code, { "content-type": "application/json", ...(tag ? { etag: etag() } : {}) });
        res.end(JSON.stringify(body));
      };
      let raw = "";
      req.on("data", (c: Buffer) => (raw += c.toString()));
      req.on("end", () => {
        const at = `${req.method} ${req.url}`;
        if (at === "GET /api/status") send(200, status());
        else if (at === "GET /api/config") send(200, config, true);
        else if (at === "GET /api/schema") send(200, schema);
        else if (at === "GET /api/sources")
          send(200, { ndi: [{ name: "CAM 1", address: "a" }, { name: "CAM 2", address: "b" }], modes: ["1920x1080@50", "1280x720@50"], errors: [] });
        else if (at === "PUT /api/config") {
          const asked = JSON.parse(raw);
          if (req.headers["if-match"] !== etag()) send(412, { error: "config changed since it was read; read it again" });
          else if (asked.output.mode === "1280x720@50") send(400, { error: "output.mode 1280x720@50 is not offered by this display" });
          else {
            config = asked;
            rev += 1;
            send(200, config, true);
          }
        } else if (at === "POST /_test/touch") {
          rev += 1;
          send(200, { rev });
        } else if (at === "POST /_test/reset") {
          config = first();
          rev += 1;
          send(200, { rev });
        } else send(404, { error: "not found" });
      });
    });
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

// A rig service that serves no settings (#202): strih-tally's lamps'
// WebSocket port (SNV, 9.12.2026) answers its status as JSON and every
// other path with HTTP 426 and a text body.
function startNoSettings(at: string): Promise<Server> {
  const [host, port] = at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      req.resume();
      req.on("end", () => {
        if (`${req.method} ${req.url}` === "GET /api/status") {
          res.writeHead(200, { "content-type": "application/json" });
          res.end(JSON.stringify({ app: NOSETTINGS.app, version: "sha256:e2e", run_id: "e2e-run", health: "ok", problems: [], links: [] }));
        } else {
          res.writeHead(426, { "content-type": "text/plain" });
          res.end("Failed to open a WebSocket connection: missing Connection header.\n\nYou cannot access a WebSocket server directly with a browser. You need a WebSocket client.\n");
        }
      });
    });
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

// vdisplay's test double (#197): vdisplay's own schema and sources, its
// defaults (every output field `auto`, the NDI source null = the fleet
// default), an ETag per revision and a PUT that takes If-Match (412 when
// stale). It keeps each request's User-Agent for `GET /_test/agents`.
function startVdisplay(at: string): Promise<Server> {
  const schema = JSON.parse(readFileSync(resolve(__dirname, "fixtures/vdisplay-schema.json"), "utf8"));
  const sources = JSON.parse(readFileSync(resolve(__dirname, "fixtures/vdisplay-sources.json"), "utf8"));
  const first = () => ({
    version: 1,
    video: { ndi_source: null },
    audio: { source: "ndi", dante_channel: null, pcm: "default", latency_ms: 60, gain_db: 0.0, limiter_ceiling_dbfs: -1.0 },
    output: { card: "auto", connector: "auto", mode: "auto" },
  });
  let config: any = first();
  let rev = 1;
  let agents: string[] = [];
  const etag = () => `"vd${rev}"`;
  const [host, port] = at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      const send = (code: number, body: object, tag = false) => {
        res.writeHead(code, { "content-type": "application/json", ...(tag ? { etag: etag() } : {}) });
        res.end(JSON.stringify(body));
      };
      let raw = "";
      req.on("data", (c: Buffer) => (raw += c.toString()));
      req.on("end", () => {
        const at = `${req.method} ${req.url}`;
        if (!req.url?.startsWith("/_test/")) agents.push(`${at} ${req.headers["user-agent"] ?? ""}`);
        if (at === "GET /api/status")
          send(200, {
            app: "vdisplay",
            version: "0.1.33",
            run_id: "e2e-vdisplay",
            health: "ok",
            problems: [],
            // vdisplay 0.1.34's own fields (a live one, 8.12.2026): its
            // config again, counters, rates with long floats, a window.
            config,
            config_error: null,
            ndi_connected: true,
            ndi_source_name: config.video.ndi_source ?? "the fleet default",
            totals: { video_received: 37955, video_presented: 37949, video_dropped: 6, audio_underruns: 7165 },
            rates: { video_received_fps: 28.994724033030778, video_presented_fps: 28.994724033030778, audio_underruns_ps: 6.998726490731567 },
            av_offset_ms: 99.189,
            window: {
              secs: 5.0000293939999665,
              rates: { video_received_fps: 29.79982481279009, audio_underruns_ps: 5.599967078913574 },
              av_offset_ms: 106.748,
            },
          });
        else if (at === "GET /api/config") send(200, config, true);
        else if (at === "GET /api/schema") send(200, schema);
        else if (at === "GET /api/sources") send(200, sources);
        else if (at === "PUT /api/config") {
          const body = JSON.parse(raw);
          if (req.headers["if-match"] !== etag()) send(412, { error: "config changed since it was read; read it again" });
          // vdisplay's schema requires its config format (`version`, const 1).
          else if (body.version !== 1) send(400, { error: "version: must be 1" });
          else {
            config = body;
            rev += 1;
            send(200, config, true);
          }
        } else if (at === "GET /_test/agents") send(200, agents);
        else if (at === "POST /_test/reset") {
          config = first();
          agents = [];
          rev += 1;
          send(200, { rev });
        } else send(404, { error: "not found" });
      });
    });
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

// The intercom hub's test double (#198): its legs in `links`. Each leg's
// health is the hub's own word; `POST /_test/link?id=<leg>&health=<word>`
// sets one (a "bad" leg carries a problem). Two legs name their latency
// (`latency_ms`, airuleset#1453), two do not. Its settings are the real
// hub's (#213, intercom-hub 1.9.51's own `/api/schema` and a config of
// that shape, `e2e/fixtures/intercom-*.json`): a group of items with the
// same fields, an ETag per revision, a PUT that takes If-Match. `POST
// /_test/reset` puts every leg back to "ok" and the first config back.
function startIntercom(at: string): Promise<Server> {
  const legs = () => [
    { id: "desk", to: SERVICE.device, kind: "dante", direction: "both", health: "ok", problems: [] as string[], detail: "48 kHz · RX 4 / TX 0" },
    { id: "screen", to: "e2e-display", kind: "hdmi", direction: "down", health: "ok", problems: [] as string[], detail: "1920x1080@50" },
    { id: "cam", to: VIDEO.cam, kind: "vban", direction: "both", health: "ok", problems: [] as string[], detail: "48 kHz · 12 ms · loss 0%", latency_ms: 12 },
    { id: "phone", to: INTERCOM.phone, kind: "webrtc", direction: "up", health: "ok", problems: [] as string[], detail: "opus 32 kbit/s · 40 ms", latency_ms: 40.5 },
  ];
  const schema = JSON.parse(readFileSync(resolve(__dirname, "fixtures/intercom-schema.json"), "utf8"));
  const first = () => JSON.parse(readFileSync(resolve(__dirname, "fixtures/intercom-config.json"), "utf8"));
  let config: any = first();
  let rev = 1;
  const etag = () => `"ic${rev}"`;
  let links = legs();
  const [host, port] = at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      const send = (code: number, body: object, tag = false) => {
        res.writeHead(code, { "content-type": "application/json", ...(tag ? { etag: etag() } : {}) });
        res.end(JSON.stringify(body));
      };
      let raw = "";
      req.on("data", (c: Buffer) => (raw += c.toString()));
      req.on("end", () => {
        const url = new URL(req.url ?? "/", "http://x");
        const at = `${req.method} ${url.pathname}`;
        if (at === "GET /api/status")
          send(200, { app: "intercom", version: "0.4.0", run_id: "e2e-hub", health: "ok", problems: [], links, clients: 2 });
        else if (at === "GET /api/config") send(200, config, true);
        else if (at === "GET /api/schema") send(200, schema);
        else if (at === "GET /api/sources") send(200, { errors: [] });
        else if (at === "PUT /api/config") {
          if (req.headers["if-match"] !== etag()) send(412, { error: "config changed since it was read; read it again" });
          else {
            config = JSON.parse(raw);
            rev += 1;
            send(200, config, true);
          }
        } else if (at === "POST /_test/link") {
          const leg = links.find((l) => l.id === url.searchParams.get("id"));
          const health = url.searchParams.get("health") ?? "";
          if (!leg) send(404, { error: "no such leg" });
          else {
            leg.health = health;
            leg.problems = health === "bad" ? ["no packets for 4 s"] : [];
            send(200, { ok: true });
          }
        } else if (at === "POST /_test/reset") {
          links = legs();
          config = first();
          rev += 1;
          send(200, { ok: true });
        } else send(404, { error: "not found" });
      });
    });
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

function startDsync(at: string, schema: number | null): Promise<Server> {
  const status = {
    ...(schema === null ? {} : { schema }),
    version: "0.9.4",
    mode: "LOCK",
    ptp_phase_error_us: 3.25,
    ptp_phase_locked: true,
    last_ptp_rx_age_s: 0.4,
    ptp_rx_pps: 8,
    gm_uuid: [0, 29, 193, 170, 187, 204],
    gm_source_ip: "10.199.0.200",
    drift_ppm: -1.75,
    fallback_role: "none",
    clock_alarm: { active: false, since: null, reason: "" },
    offset_ns: 123456789012,
    settled: true,
  };
  const [host, port] = at.split(":");
  return new Promise((ok, fail) => {
    const server = createServer((req, res) => {
      const lock = /^\/lock\?locked=([01])$/.exec(req.url ?? "");
      if (lock) {
        status.ptp_phase_locked = lock[1] === "1";
        status.mode = lock[1] === "1" ? "LOCK" : "ACQ";
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ ok: true }));
      } else if (req.url === "/status") {
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify(status));
      } else {
        res.writeHead(404).end();
      }
    });
    server.once("error", fail);
    server.listen(Number(port), host, () => ok(server));
  });
}

// A real Dante device (dstack's dstack-dev) on the routed address, so
// the server discovers and reads it like any device on the Dante network.
export default async function globalSetup() {
  const bin = resolve(root, "target/debug/dstack-dev");
  const device = resolve(run, "device.toml");
  const state = resolve(run, "state.toml");
  copyFileSync(resolve(__dirname, "fixtures/state.toml"), state);
  writeFileSync(
    device,
    readFileSync(resolve(__dirname, "fixtures/device.toml"), "utf8") + `state_file = "${state}"\n`,
  );
  // The device's local status endpoint (dtray's, on 127.0.0.1) takes a
  // free port and logs it: a spec asks it as a local client (#97).
  const portFile = resolve(run, "status_port");
  rmSync(portFile, { force: true });
  const child: ChildProcess = spawn(
    bin,
    ["--config", device, "--ip", routed.ip, "--clock", "system", "--control", resolve(run, "control.sock")],
    { stdio: ["ignore", "pipe", "pipe"] },
  );
  for (const [from, to] of [
    [child.stdout, process.stdout],
    [child.stderr, process.stderr],
  ] as const) {
    from?.on("data", (chunk: Buffer) => {
      to.write(chunk);
      const port = /local status endpoint on 127\.0\.0\.1.*port=(\d+)/.exec(chunk.toString())?.[1];
      if (port) writeFileSync(portFile, port);
    });
  }
  const failed = new Promise<never>((_, reject) => {
    child.once("error", reject);
    child.once("exit", (code) => reject(new Error(`dstack-dev exited with ${code}`)));
  });
  // Up once it answers on its control socket.
  const deadline = Date.now() + 20_000;
  for (;;) {
    const ok = await Promise.race([
      new Promise<boolean>((res) => {
        const c = spawn(bin, ["ctl", "--socket", resolve(run, "control.sock"), "status"], { stdio: "ignore" });
        c.once("exit", (code) => res(code === 0));
      }),
      failed,
    ]);
    if (ok) break;
    if (Date.now() > deadline) {
      child.kill("SIGTERM");
      throw new Error("dstack-dev did not come up in 20 s");
    }
    await new Promise((r) => setTimeout(r, 250));
  }
  child.removeAllListeners("exit");
  const bridge = await startBridge();
  const dsync = [
    await startDsync(DSYNC.up, 1),
    await startDsync(DSYNC.old, null),
    await startDsync(DSYNC.newer, 2),
  ];
  const video = await startVideo();
  const service = await startService(SERVICE.at);
  const intercom = await startIntercom(INTERCOM.at);
  const vdisplay = await startVdisplay(VDISPLAY.at);
  const nosettings = await startNoSettings(NOSETTINGS.at);
  const switches = await startSwitches();
  return async () => {
    await switches();
    for (const s of [...dsync, ...video, service, intercom, vdisplay, nosettings]) await new Promise((done) => s.close(done));
    for (const [c, what] of [
      [child, "dstack-dev"],
      [bridge, "bridge_device"],
    ] as const) {
      const exited = new Promise<number | null>((res) => c.once("exit", res));
      c.kill("SIGTERM");
      const code = await exited;
      if (code !== 0) throw new Error(`${what} stopped with ${code}`);
    }
  };
}

// The bridge test device (#108): a real dstack device holding bridge
// figures (crates/server/examples/bridge_device.rs), on the namespace's
// second address (isolated.sh), up once it says it serves.
async function startBridge(): Promise<ChildProcess> {
  const bin = resolve(root, "target/debug/examples/bridge_device");
  const config = resolve(run, "bridge-device.toml");
  writeFileSync(
    config,
    readFileSync(resolve(__dirname, "fixtures/bridge-device.toml"), "utf8") +
      `state_file = "${resolve(run, "bridge-state.toml")}"\n`,
  );
  rmSync(resolve(run, "bridge-state.toml"), { force: true });
  const child = spawn(bin, [config, BRIDGE_IP, resolve(run, "bridge-control.sock")], {
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stderr?.on("data", (c: Buffer) => process.stderr.write(c));
  await new Promise<void>((ok, fail) => {
    const timer = setTimeout(() => fail(new Error("bridge_device did not come up in 20 s")), 20_000);
    child.stdout?.on("data", (c: Buffer) => {
      process.stdout.write(c);
      if (c.toString().includes("bridge_device: serving")) {
        clearTimeout(timer);
        ok();
      }
    });
    child.once("error", fail);
    child.once("exit", (code) => fail(new Error(`bridge_device exited with ${code}`)));
  });
  child.removeAllListeners("exit");
  return child;
}

export const BRIDGE_IP = "10.199.0.2";
