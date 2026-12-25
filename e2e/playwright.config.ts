import { defineConfig } from "@playwright/test";
import { chmodSync, rmSync, writeFileSync } from "node:fs";
import { networkInterfaces } from "node:os";
import { resolve } from "node:path";
import { DSYNC, EVENT, FAR, INTERCOM, NAMES, NOSETTINGS, PIN, RIG, SERVICE, SWITCHES, TLS, VDISPLAY, VIDEO, root, routed, run } from "./env";

// The suite sends real Dante and mDNS packets (a test device, fake dstack
// peers, floods, 96 s browsers): only inside isolated.sh's network
// namespace, never on a real network (dcontroller #95: a run on dev1 put
// them on the site's Dante network). Checked before the server starts.
const seen = Object.keys(networkInterfaces()).sort();
if (process.env.DC_E2E_NETNS !== "1" || seen.join(",") !== "e2e0,e2e1,lo") {
  throw new Error(
    `E2E runs only inside e2e/isolated.sh (dcontroller #95): this one sees ${seen.join(", ")}, so its packets would reach a real network`,
  );
}

// The real server binary serves the real trunk build and discovers a real
// Dante device (global-setup.ts); nothing is mocked.
const port = 18080;
const config = resolve(run, "config.toml");
const changes = resolve(run, "changes.jsonl");
const history = resolve(run, "history.db");
// Only the run's own process starts afresh: each test worker loads this
// file again while the server runs, and deleting its files then cut the
// server's history DB from under it (#215: its second, reading connection
// opened a new WAL index, "disk I/O error") and the changes logged so far.
if (!process.env.TEST_WORKER_INDEX) {
  rmSync(changes, { force: true });
  // No far bridge status from an earlier run (#190).
  rmSync(resolve(run, "far"), { recursive: true, force: true });
  for (const f of [history, `${history}-wal`, `${history}-shm`]) rmSync(f, { force: true });
  // No tally drivers (#246) and no names of the services (#345) remembered
  // from an earlier run: kept beside the history DB.
  for (const f of ["tally-drivers.json", "services-seen.json"]) rmSync(resolve(run, f), { force: true });
  // A fresh ACME double each run (#247): no certificate, account or test
  // CA from an earlier run, so the server gets its certificate anew.
  rmSync(TLS.store, { recursive: true, force: true });
  rmSync(TLS.caPem, { force: true });
  writeFileSync(TLS.tokenFile, `${TLS.token}\n`, { mode: 0o600 });
  // The rig service's switch token (#260), as a box keeps it: others may
  // not read it (`writeFileSync`'s mode is only a new file's, so set it).
  writeFileSync(SERVICE.tokenFile, `${SERVICE.token}\n`);
  chmodSync(SERVICE.tokenFile, 0o640);
  // The rig test's token (#259), kept the same way.
  writeFileSync(RIG.tokenFile, `${RIG.token}\n`);
  chmodSync(RIG.tokenFile, 0o640);
}
writeFileSync(
  config,
  `bind = "127.0.0.1:${port}"\nweb_dir = "${resolve(root, "crates/web/dist")}"\ndante_interface = "${routed.iface}"\nchanges_log = "${changes}"\nhistory_db = "${history}"\ndsync_nodes = ["${DSYNC.up}", "${DSYNC.down}", "${DSYNC.old}", "${DSYNC.newer}"]\nvideo_nodes_url = "http://${VIDEO.list}/video-nodes.json"\nother_networks = ["e2e1"]\ntally_wifi = ["${VIDEO.cam}-hand"]\n` +
    `far_dir = "${resolve(run, "far")}"\nfar_control = ["${resolve(root, "e2e/far-ctl.sh")}", "{action}", "{sender}"]\n` +
    `[[far_bridges]]\nsender = "${FAR.sender}"\nsender_ip = "${FAR.senderIp}"\nstream = "${FAR.stream}"\nports = [4441, 8801, 4456]\nprocess_id = 1\nclock = "system"\n` +
    `[[services]]\naddress = "${SERVICE.at}"\ntoken_file = "${SERVICE.tokenFile}"\n[[services]]\naddress = "${INTERCOM.at}"\n[[services]]\naddress = "${VDISPLAY.at}"\n[[services]]\naddress = "${NOSETTINGS.at}"\n` +
    // The rig's pin file (#277): the stand-in global-setup.ts serves.
    `[[dstack_pins]]\nmodel = "${PIN.model}"\nurl = "http://${PIN.at}${PIN.path}"\nkey = "${PIN.key}"\n` +
    // A page of what is no rig service (#345).
    `[[pages]]\non = "${FAR.device}"\nname = "${NAMES.page.name}"\nurl = "${NAMES.page.url}"\nlocal = ${JSON.stringify(NAMES.page.local)}\n` +
    // The venue's event set (#294): stand-ins that answer, and one device
    // nobody runs.
    `[[event]]\nname = "${EVENT.display}"\nservice = "${SERVICE.at}"\n` +
    `[[event]]\nname = "${EVENT.device}"\ndevice = "${SERVICE.device}"\n` +
    `[[event]]\nname = "${EVENT.obs}"\nvideo = "${VIDEO.obs}"\n` +
    `[[event]]\nname = "${EVENT.line}"\nvideo_line = "${VIDEO.conn}"\n` +
    `[[event]]\nname = "${EVENT.missing}"\ndevice = "${EVENT.missingDevice}"\n` +
    `[[event]]\nname = "${EVENT.link}"\nlink = "${SWITCHES.sw2}/ether3"\nmbit = 1000\n` +
    `[[event]]\nname = "${EVENT.deviceLink}"\nlink = "${SERVICE.device}"\nmbit = 1000\n` +
    // The rig test (#259 step 3): the stand-in rig server.
    `[rig_test]\nurl = "http://${RIG.at}"\nvenue = "${RIG.venue}"\ntoken_file = "${RIG.tokenFile}"\n` +
    // The venue's alarms (#259): judged only while the hub's double says a
    // production runs, which it does for `alarms.spec.ts` alone.
    `[alarms]\nproduction = { service = "${INTERCOM.at}", pointer = "/event_live", equals = true }\n` +
    // The switch ports (#215): the stand-in switches on e2e1.
    `[switches]\ncommunity = "${SWITCHES.community}"\ninterface = "e2e1"\n` +
    // The web UI's own TLS (#247): the ACME and Cloudflare doubles.
    `[tls]\nlisten = ["${routed.ip}:${TLS.port}", "127.0.0.1:${TLS.port}"]\nname = "${TLS.name}"\n` +
    `token_file = "${TLS.tokenFile}"\nstore = "${TLS.store}"\ndirectory = "http://${TLS.acme}/directory"\n` +
    `cloudflare_api = "http://${TLS.cloudflare}/client/v4"\npropagation_s = 0\n`,
);

export default defineConfig({
  testDir: "tests",
  globalSetup: "./global-setup.ts",
  forbidOnly: !!process.env.CI,
  retries: 0,
  workers: 1,
  reporter: [["list"]],
  use: { baseURL: `http://127.0.0.1:${port}` },
  projects: [{ name: "chromium", use: { browserName: "chromium" } }],
  // Started in this order (#247): the ACME and Cloudflare doubles answer
  // before the server's first certificate attempt.
  webServer: [
    {
      command: `${resolve(root, "target/debug/examples/acme_double")} ${TLS.acme} ${TLS.cloudflare} ${TLS.tokenFile} ${TLS.zone} ${TLS.caPem}`,
      url: `http://${TLS.acme}/directory`,
      reuseExistingServer: false,
      stdout: "pipe",
      stderr: "pipe",
    },
    {
      command: `${resolve(root, "target/debug/dcontroller")} ${config}`,
      url: `http://127.0.0.1:${port}/healthz`,
      reuseExistingServer: false,
      stdout: "pipe",
      stderr: "pipe",
    },
  ],
});
