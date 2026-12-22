// Two stand-in MikroTik switches for the switch ports (#215): each
// announces itself by MNDP (UDP 5678) to the server's LAN address and
// answers SNMP v2c GET, GETNEXT and GETBULK (read-only, its community
// only) on UDP 161 of its own address, serving the tables RouterOS serves:
// IF-MIB names, kinds, states, speeds and 64-bit octet counters,
// ifInErrors, ifOutDiscards, the MIKROTIK-MIB FCS column, the bridge's
// ports, the Q-BRIDGE MAC table and the MikroTik neighbour table. The
// counters grow with time; one port's FCS errors rise from its sixth
// second on; one device can be moved to the other switch
// (`POST /_test/move?to=sw2|sw1`), and the speed of sw2's ether3 set
// (`POST /_test/speed?mbit=10`); `POST /_test/reset` undoes both.
import { createSocket, type Socket } from "node:dgram";
import { createServer, type Server } from "node:http";
import { readFileSync } from "node:fs";
import { SWITCHES } from "./env";

type Value =
  | { t: "int"; v: number }
  | { t: "str"; v: Buffer }
  | { t: "c32"; v: bigint }
  | { t: "g32"; v: number }
  | { t: "c64"; v: bigint };

// ---- BER -------------------------------------------------------------------

function len(n: number): Buffer {
  if (n < 128) return Buffer.from([n]);
  const b: number[] = [];
  for (let x = n; x > 0; x >>= 8) b.unshift(x & 0xff);
  return Buffer.from([0x80 | b.length, ...b]);
}

const tlv = (tag: number, body: Buffer) => Buffer.concat([Buffer.from([tag]), len(body.length), body]);

// An unsigned value as BER's two's-complement INTEGER body.
function unsigned(v: bigint): Buffer {
  const b: number[] = [];
  for (let x = v; x > 0n; x >>= 8n) b.unshift(Number(x & 0xffn));
  if (b.length === 0) b.push(0);
  if (b[0] & 0x80) b.unshift(0);
  return Buffer.from(b);
}

function signed(v: number): Buffer {
  if (v >= 0) return unsigned(BigInt(v));
  const b: number[] = [];
  let x = BigInt(v);
  do {
    b.unshift(Number(x & 0xffn));
    x >>= 8n;
  } while (!(x === -1n && b[0] & 0x80));
  return Buffer.from(b);
}

function oidBody(o: number[]): Buffer {
  const out = [40 * o[0] + o[1]];
  for (const n of o.slice(2)) {
    const b = [n & 0x7f];
    for (let x = n >>> 7; x > 0; x >>>= 7) b.unshift(0x80 | (x & 0x7f));
    out.push(...b);
  }
  return Buffer.from(out);
}

function value(v: Value): Buffer {
  switch (v.t) {
    case "int":
      return tlv(0x02, signed(v.v));
    case "str":
      return tlv(0x04, v.v);
    case "c32":
      return tlv(0x41, unsigned(v.v & 0xffffffffn));
    case "g32":
      return tlv(0x42, unsigned(BigInt(v.v)));
    case "c64":
      return tlv(0x46, unsigned(v.v));
  }
}

type Node = { tag: number; body: Buffer };

function read(b: Buffer, at = 0): { node: Node; next: number } {
  const tag = b[at];
  let l = b[at + 1];
  let i = at + 2;
  if (l & 0x80) {
    const n = l & 0x7f;
    l = 0;
    for (let k = 0; k < n; k++) l = (l << 8) | b[i + k];
    i += n;
  }
  return { node: { tag, body: b.subarray(i, i + l) }, next: i + l };
}

function children(b: Buffer): Node[] {
  const out: Node[] = [];
  for (let i = 0; i < b.length; ) {
    const { node, next } = read(b, i);
    out.push(node);
    i = next;
  }
  return out;
}

// A BER INTEGER: its bytes unsigned, less 256^n when its top bit is set.
function int(b: Buffer): number {
  const u = b.reduce((a, x) => a * 256 + x, 0);
  return b.length && b[0] & 0x80 ? u - 256 ** b.length : u;
}

function oidOf(b: Buffer): number[] {
  const o = [Math.floor(b[0] / 40), b[0] % 40];
  let x = 0;
  for (const c of b.subarray(1)) {
    x = x * 128 + (c & 0x7f);
    if (!(c & 0x80)) {
      o.push(x);
      x = 0;
    }
  }
  return o;
}

function cmp(a: number[], b: number[]): number {
  for (let i = 0; i < Math.min(a.length, b.length); i++) if (a[i] !== b[i]) return a[i] - b[i];
  return a.length - b.length;
}

const oid = (s: string) => s.split(".").map(Number);

// ---- The switches ------------------------------------------------------------

const IF_NAME = oid("1.3.6.1.2.1.31.1.1.1.1");
const IF_ALIAS = oid("1.3.6.1.2.1.31.1.1.1.18");
const IF_TYPE = oid("1.3.6.1.2.1.2.2.1.3");
const IF_OPER = oid("1.3.6.1.2.1.2.2.1.8");
const IF_SPEED = oid("1.3.6.1.2.1.31.1.1.1.15");
const IF_IN = oid("1.3.6.1.2.1.31.1.1.1.6");
const IF_OUT = oid("1.3.6.1.2.1.31.1.1.1.10");
const IF_ERR = oid("1.3.6.1.2.1.2.2.1.14");
const IF_DISC = oid("1.3.6.1.2.1.2.2.1.19");
const MT_FCS = oid("1.3.6.1.4.1.14988.1.1.14.1.1.45");
const BASE_IF = oid("1.3.6.1.2.1.17.1.4.1.2");
const FDB_PORT = oid("1.3.6.1.2.1.17.7.1.2.2.1.2");
const FDB_STATUS = oid("1.3.6.1.2.1.17.7.1.2.2.1.3");
const NB_MAC = oid("1.3.6.1.4.1.14988.1.1.11.1.1.3");
const NB_ID = oid("1.3.6.1.4.1.14988.1.1.11.1.1.6");

type Iface = {
  index: number;
  name: string;
  kind: number;
  alias?: string;
  up: boolean;
  speed: number;
  // Bytes per second each way; FCS errors per second from `fcsFrom` s on.
  inBps?: number;
  outBps?: number;
  fcsFrom?: number;
};

type Sw = {
  key: "sw1" | "sw2";
  identity: string;
  ip: string;
  mac: string;
  board: string;
  ifaces: Iface[];
};

const macBytes = (m: string) => Buffer.from(m.split(":").map((x) => parseInt(x, 16)));

// The test device's NIC: every dstack device of the suite runs on e2e0, so
// one MAC carries several Dante devices, as on a PC.
const danteMac = readFileSync("/sys/class/net/e2e0/address", "utf8").trim().toLowerCase();

const sw1: Sw = {
  key: "sw1",
  identity: SWITCHES.sw1,
  ip: SWITCHES.sw1Ip,
  mac: "74:4d:28:00:00:01",
  board: "CRS310-8G+2S+",
  ifaces: [
    { index: 1, name: "lo", kind: 24, up: true, speed: 0 },
    { index: 2, name: "ether1", kind: 6, up: true, speed: 1000, inBps: 12_500_000, outBps: 1_250_000, alias: "dante" },
    { index: 3, name: "ether2", kind: 6, up: true, speed: 2500, inBps: 2_500_000, outBps: 250_000 },
    { index: 4, name: "ether3", kind: 6, up: false, speed: 0 },
    { index: 10, name: "sfp-sfpplus1", kind: 6, up: true, speed: 10_000, inBps: 3_000_000, outBps: 20_000_000, alias: "uplink" },
    { index: 12, name: "bridge", kind: 209, up: true, speed: 0 },
  ],
};

const sw2: Sw = {
  key: "sw2",
  identity: SWITCHES.sw2,
  ip: SWITCHES.sw2Ip,
  mac: "74:4d:28:00:00:02",
  board: "CRS310-8G+2S+",
  ifaces: [
    { index: 1, name: "lo", kind: 24, up: true, speed: 0 },
    { index: 2, name: "ether3", kind: 6, up: true, speed: 1000, inBps: 36_000_000, outBps: 200_000 },
    { index: 3, name: "ether5", kind: 6, up: true, speed: 1000, inBps: 500_000, outBps: 100_000, fcsFrom: 6 },
    { index: 10, name: "sfp-sfpplus1", kind: 6, up: true, speed: 10_000, inBps: 20_000_000, outBps: 3_000_000 },
    { index: 12, name: "bridge", kind: 209, up: true, speed: 0 },
  ],
};

// Where each device is: the switch and the bridge port (port n = ifaces[n]).
type Place = { sw: "sw1" | "sw2"; port: number };
const first = (): Record<string, Place> => ({
  [danteMac]: { sw: "sw1", port: 1 },
  [SWITCHES.mover]: { sw: "sw1", port: 2 },
  [SWITCHES.cam]: { sw: "sw2", port: 1 },
});
let places = first();
const UPLINK = 9;
// The camera's port, as declared in the event set.
const CAM_SPEED = 1000;
const camPort = sw2.ifaces[1];

function table(s: Sw, t: number): Array<[number[], Value]> {
  const rows: Array<[number[], Value]> = [];
  const other = s === sw1 ? sw2 : sw1;
  for (const i of s.ifaces) {
    const fcs = i.fcsFrom !== undefined ? Math.max(0, Math.floor(t - i.fcsFrom)) : 0;
    rows.push([[...IF_NAME, i.index], { t: "str", v: Buffer.from(i.name) }]);
    rows.push([[...IF_ALIAS, i.index], { t: "str", v: Buffer.from(i.alias ?? "") }]);
    rows.push([[...IF_TYPE, i.index], { t: "int", v: i.kind }]);
    rows.push([[...IF_OPER, i.index], { t: "int", v: i.up ? 1 : 2 }]);
    rows.push([[...IF_SPEED, i.index], { t: "g32", v: i.speed }]);
    rows.push([[...IF_IN, i.index], { t: "c64", v: 1_000_000_000n + BigInt(Math.floor((i.inBps ?? 0) * t)) }]);
    rows.push([[...IF_OUT, i.index], { t: "c64", v: 2_000_000_000n + BigInt(Math.floor((i.outBps ?? 0) * t)) }]);
    rows.push([[...IF_ERR, i.index], { t: "c32", v: BigInt(fcs) }]);
    rows.push([[...IF_DISC, i.index], { t: "c32", v: 0n }]);
    rows.push([[...MT_FCS, i.index], { t: "c64", v: BigInt(fcs) }]);
  }
  for (let p = 1; p < s.ifaces.length - 1; p++) {
    if (s.ifaces[p].kind === 6 && s.ifaces[p].index !== 10) rows.push([[...BASE_IF, p], { t: "int", v: s.ifaces[p].index }]);
  }
  rows.push([[...BASE_IF, UPLINK], { t: "int", v: 10 }]);
  // The MAC table, by (VLAN, MAC): the switch's own, each device on its
  // port here or on the uplink, the other switch on the uplink.
  const fdb: Array<[string, number, number]> = [[s.mac, 0, 4]];
  for (const [mac, at] of Object.entries(places)) fdb.push([mac, at.sw === s.key ? at.port : UPLINK, 3]);
  fdb.push([other.mac, UPLINK, 3]);
  for (const [mac, port, status] of fdb) {
    const idx = [89, ...macBytes(mac)];
    rows.push([[...FDB_PORT, ...idx], { t: "int", v: port }]);
    rows.push([[...FDB_STATUS, ...idx], { t: "int", v: status }]);
  }
  rows.push([[...NB_MAC, 1], { t: "str", v: macBytes(other.mac) }]);
  rows.push([[...NB_ID, 1], { t: "str", v: Buffer.from(other.identity) }]);
  rows.sort((a, b) => cmp(a[0], b[0]));
  return rows;
}

function answer(s: Sw, msg: Buffer, start: number): Buffer | null {
  const top = children(read(msg).node.body);
  if (top.length < 3 || top[2].tag < 0xa0) return null;
  // Another community is not answered, as RouterOS does.
  if (top[1].body.toString() !== SWITCHES.community) return null;
  const kind = top[2].tag;
  const [reqId, a, b, vbl] = children(top[2].body);
  const asked = children(vbl.body).map((vb) => oidOf(children(vb.body)[0].body));
  const rows = table(s, (Date.now() - start) / 1000);
  const after = (o: number[]) => rows.find(([k]) => cmp(k, o) > 0);
  const out: Buffer[] = [];
  const bind = (o: number[], v: Buffer) => out.push(tlv(0x30, Buffer.concat([tlv(0x06, oidBody(o)), v])));
  const end = Buffer.from([0x82, 0x00]);
  if (kind === 0xa0) {
    for (const o of asked) {
      const r = rows.find(([k]) => cmp(k, o) === 0);
      bind(o, r ? value(r[1]) : Buffer.from([0x81, 0x00]));
    }
  } else if (kind === 0xa1) {
    for (const o of asked) {
      const r = after(o);
      if (r) bind(r[0], value(r[1]));
      else bind(o, end);
    }
  } else if (kind === 0xa5) {
    const reps = Math.min(int(b.body), 64);
    const nonRep = int(a.body);
    asked.slice(0, nonRep).forEach((o) => {
      const r = after(o);
      if (r) bind(r[0], value(r[1]));
      else bind(o, end);
    });
    let cur = asked.slice(nonRep);
    for (let n = 0; n < reps && cur.length; n++) {
      cur = cur.map((o) => {
        const r = after(o);
        if (r) {
          bind(r[0], value(r[1]));
          return r[0];
        }
        bind(o, end);
        return o;
      });
    }
  } else {
    return null;
  }
  const pdu = tlv(
    0xa2,
    Buffer.concat([tlv(0x02, reqId.body), tlv(0x02, Buffer.from([0])), tlv(0x02, Buffer.from([0])), tlv(0x30, Buffer.concat(out))]),
  );
  return tlv(0x30, Buffer.concat([tlv(0x02, Buffer.from([1])), tlv(0x04, top[1].body), pdu]));
}

// An MNDP announcement as RouterOS sends it (fields as read on SNV).
function mndp(s: Sw, seq: number): Buffer {
  const f = (k: number, v: Buffer) => {
    const h = Buffer.alloc(4);
    h.writeUInt16BE(k, 0);
    h.writeUInt16BE(v.length, 2);
    return Buffer.concat([h, v]);
  };
  const head = Buffer.alloc(4);
  head.writeUInt16BE(seq & 0xffff, 2);
  return Buffer.concat([
    head,
    f(1, macBytes(s.mac)),
    f(5, Buffer.from(s.identity)),
    f(7, Buffer.from("7.23.3 (stable)")),
    f(8, Buffer.from("MikroTik")),
    f(12, Buffer.from(s.board)),
    f(16, Buffer.from("vlan::89::basic")),
    f(17, Buffer.from(s.ip.split(".").map(Number))),
  ]);
}

function bind(sock: Socket, port: number, address: string): Promise<void> {
  return new Promise((ok, fail) => {
    sock.once("error", fail);
    sock.bind(port, address, () => {
      sock.removeListener("error", fail);
      ok();
    });
  });
}

export async function startSwitches(): Promise<() => Promise<void>> {
  const start = Date.now();
  const socks: Socket[] = [];
  for (const s of [sw1, sw2]) {
    const agent = createSocket("udp4");
    agent.on("message", (msg, from) => {
      try {
        const out = answer(s, msg, start);
        if (out) agent.send(out, from.port, from.address);
      } catch (e) {
        process.stderr.write(`fake switch ${s.identity}: bad request: ${e}\n`);
      }
    });
    await bind(agent, 161, s.ip);
    socks.push(agent);
    const announcer = createSocket("udp4");
    await bind(announcer, 0, s.ip);
    socks.push(announcer);
  }
  let seq = 0;
  const announce = () => {
    seq += 1;
    socks
      .filter((_, i) => i % 2 === 1)
      .forEach((sock, i) => sock.send(mndp([sw1, sw2][i], seq), 5678, SWITCHES.lan));
  };
  announce();
  const timer = setInterval(announce, 2000);
  const control: Server = createServer((req, res) => {
    const url = new URL(req.url ?? "/", "http://x");
    if (req.method === "POST" && url.pathname === "/_test/move") {
      const to = url.searchParams.get("to") === "sw1" ? { sw: "sw1" as const, port: 2 } : { sw: "sw2" as const, port: 2 };
      places[SWITCHES.mover] = to;
      res.writeHead(204).end();
    } else if (req.method === "POST" && url.pathname === "/_test/speed") {
      camPort.speed = Number(url.searchParams.get("mbit"));
      res.writeHead(204).end();
    } else if (req.method === "POST" && url.pathname === "/_test/reset") {
      places = first();
      camPort.speed = CAM_SPEED;
      res.writeHead(204).end();
    } else {
      res.writeHead(404).end();
    }
  });
  const [host, port] = SWITCHES.control.split(":");
  await new Promise<void>((ok, fail) => {
    control.once("error", fail);
    control.listen(Number(port), host, () => ok());
  });
  return async () => {
    clearInterval(timer);
    for (const s of socks) s.close();
    await new Promise((done) => control.close(done));
  };
}
