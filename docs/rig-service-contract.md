# Rig-service contract, version 2

dcontroller defines this contract. Every rig service follows it, the existing ones too. The owner decided this on 14.12.2026 (airuleset#1484, dcontroller#260).

dcontroller's Map is the one place where every rig service is watched and set. To do that, it reads each service through this contract. The contract is a floor: a service keeps its own full API, and dcontroller keeps its richer views.

Version 2 adds two things to version 1 (airuleset#1448):
- The machine a service runs on (§2).
- Switching a service on and off (§3).

A reader ignores fields it does not know. A writer never changes the meaning of a field that is already here.

## 1. Status, settings, pickers (version 1, unchanged)

1. `GET /api/status` answers:

   ```
   {app, version, run_id, health: "ok"|"warn"|"bad", problems: [text], ...service fields}
   ```

   The service judges its own health; dcontroller never guesses it.

   A part of the status that has a `health` or another state of its own (one venue, one display, one camera's `control`) carries its `problems: [text]` beside it, in words that say what to switch on or plug in: dcontroller says the first of them when that part is not as the event needs it, and has only the state's word or the field's path and value where there is none.
2. `GET /api/config` answers with an `ETag`. `PUT /api/config` takes the whole object with `If-Match`. It answers:
   - 412 when the `If-Match` is stale;
   - 400 `{"error": "<field> ..."}` when it refuses;
   - the applied config when it succeeds.

   A top-level `version` in the config is its shape. A scene in dcontroller holds a service's config and puts it back only while the `version` is the one it was saved with (#252), so raise it only when the config's meaning changes, never per release.
3. `GET /api/schema` is the JSON Schema of the config: title, unit, min/max, enum. A field with `x-options: "<key>"` takes its picker list from `GET /api/sources[key]`. A key marked `readOnly: true` or `deprecated: true` (a retired key the service only tolerates) is no field in dcontroller's form: the save sends its value back as read, and a new item of a map never carries it (#267).
   A field marked `x-live: true` may be saved by itself while the program is on the air, with its `minimum` and `maximum`; any other save may be refused then. dcontroller offers its Lip sync button only for such a field, and sends that one save as `x-client: dcontroller-page`, because a person pressed it; every other save of its is `x-client: dcontroller` (#457).
4. `GET /api/sources` answers the picker lists plus `errors[]`.
5. Optional: `GET /api/ws` pushes the status.
6. Optional: `links` in the status, one entry per connection the service holds:

   ```
   links: [{id, to, kind, direction: "up"|"down"|"both", health, problems, detail, latency_ms, state: "on"|"off"}]
   ```

   - `to` is a name on the Map. An output that others take (an NDI source) is named the same by the service that sends it (`down`) and by each that takes it (`up`), with the same `kind`: dcontroller draws one line from the sender's row to the receiver.
   - `direction` is seen from the service: `up` comes to it, `down` leaves it.
   - `kind` is free text: vban, dante, hdmi and so on.
   - A web page the service takes from another one is `kind: "web"`, `direction: "up"`, one link per host: `to` is the host as the page's address names it, with its port when the address says one (`presenter-snv.lan`, `prsnv.newlevel.media`, `songs-snv.lan:8940`), its pages in `detail`. dcontroller finds the service behind the host; a host it does not know draws nothing.
   - A place the service shows its picture on is `kind: "stage"` (a display: `to` its address) or `kind: "resolume"` (a wall: `to` the host and port of the program there), `detail` its label. `health: "bad"` means that it is not connected: grey on the Map while no event needs it, red when the event set names it. The event set names it by its entry in the status, `/stage_displays/<id>` or `/walls/<id>`, found by the same `label`.
   - `latency_ms` is the leg's one-way latency in ms. Leave it out when unknown.
   - `state` is optional; without it the leg is `on`. Say `off` for a leg nobody uses now: what it reaches is not at this venue (a camera that has no address here), or it is switched off on purpose. dcontroller then draws a grey line to a box the Map has and no box where it has none, says "off" in the panels, and judges nothing by the leg's `health`. A picture leg that its receiver measures too is that receiver's line: the receiver's reading is what it shows. A tally lamp that is `off` is no light of its camera. A leg that is used and broken stays `on` with `health: "bad"` and its reason in `problems`: never `off`.

## 2. The machine it runs on (new)

The status carries:

- `contract: 2`
- `machine: {name, addresses}`, where:
  - `name` is the machine's rig name, the one the rig uses everywhere else: `strih-snv`, `cam2`, `mediabox-besiedka-snv`. It is not the OS hostname when the two differ.
  - `addresses` lists every IPv4 address the machine has on the rig's networks: the control LAN and the Dante network. Leave out loopback and link-local addresses.

Where a service takes them from:
- On a box that mediabox sets up, from the machine identity file `/etc/mediabox/machine.json`. Root writes it with `{name, venue, addresses}`; every service on the box reads it and never derives the name itself.
- Elsewhere, from the service's own config.

dcontroller groups services into machines by `machine.name`, never by a pattern in a name. Two services that give one name are one machine on the Map.

Whatever dcontroller reads at one of `machine.addresses` joins that machine: a Dante device (a dstack device, an OBS Dante input), a video node at that host, an older service matched by its host. So one service's word brings the machine's other parts with it.

## 3. On and off (new)

- The status carries `state: "on"|"off"`. It is the service's function, not its process.
- Off means the service:
  - uses no CPU beyond answering its API;
  - holds no device: no capture, no output, no audio interface;
  - sends nothing to the rig.

  Its API stays reachable and reports `off`. Off survives a restart and a reboot.
- `PUT /api/state` with `{"state": "on"|"off"}` answers:
  - 202 and the status read back after the change; dcontroller waits up to 85 s for it, then it reads the status itself;
  - 400 `{"error": "<text>"}` when the service refuses, for example when switching it off would cut the machine off the network;
  - 409 `{"error": "<text>"}` while another change runs. Nothing queues.
- `switchable: false` in the status tells dcontroller that this service never takes `PUT /api/state`. dcontroller then offers no switch.
- `health` keeps its meaning while the service is off. An off service that is fine is `ok`.

## 4. The machine-level service (new)

A machine may run one more service, the machine service, for what belongs to no single service. Its first job is the list of services, so that a switched-off or crashed service is still found.

- It follows §1-§3. Its `app` is `machine`.
- Its status adds `services: [{id, app, status_url}]`: every rig service this machine can run, also those that are off or down. An entry may also say:
  - `active`: the state of the service's unit, in systemd's word (`active`, `inactive`, `failed` and so on; `unknown` when it cannot be read);
  - `state`: the service's own `state` (§3) as the machine last read it, `null` when it read none;
  - `health`: the service's own `health` (§1) as the machine last read it, `null` when it read none;
  - `units: [{name, load, enabled, active}]`: the service's units in systemd's words (`enabled` is its `UnitFileState`, `unknown` when it cannot be read), the main one first.
- The machine service names in its `problems`, as `<id>: <what is wrong>` with the unit's name in it, a service whose unit is not installed, cannot be read, or does not run although it starts at boot (`enabled`, `enabled-runtime`), except one that is `inactive` because its own start condition refused its last start: that one stands aside on purpose and is no problem; and as `<id>: <what is wrong>` one that runs and whose status it cannot read. It names no other stopped unit: a `static` one that failed, or one whose `enabled` it cannot read (OBS's, a user unit).
- It always lists at least itself. An answer with an empty or no `services` says its list could not be read, and says nothing of any service.
- dcontroller asks every listed service, and one that does not answer says so on the Map. It leaves out only a service that does not run (`active` is `inactive`, `failed` or `deactivating`, and neither its `state` nor its `health` was read) while one of these holds:
  - it is switched off on purpose: `active` is `inactive` and its main unit is `disabled` or `masked` (whatever its other units do);
  - it stands aside: `active` is `inactive`, its main unit starts at boot, and `problems` (which the answer has to carry) do not name that unit (a problem of it that names none of its units counts as one of the service);
  - OBS has its place: `active` is `inactive`, its `app` is one of the programs that take OBS's place on a computer (`streamer`, `vswitcher`), the machine service names no problem of it, and the entry with the app `obs` in the same list has `active: active` and `state: on` (one of the two runs at a time; both are user units, whose `enabled` cannot be read);
  - the machine service's `problems` name its main unit (`<id>: …` with the main unit's name in it). A problem of another of its units, or one that names no unit, does not say that the service does not run.
- A row dcontroller has from a list goes only after three answers in a row that leave it out (one answer may land on a restart); one the list still names, never while the service answers itself.
- While the machine service does not answer, or answers with no list, its last list counts for nothing: dcontroller asks every service it listed, and counts its answers anew from its next list. One it last said is switched off on purpose gets its row once it answers; one it last said stands aside gets it at once, because its condition may have lifted since.
- `GET /api/machines` answers the venue's machines that this one knows: `[{name, status_url}]`. dcontroller's config can then hold one address per site. A machine it names no more goes after three answers in a row.

mediabox runs it on the boxes it sets up (camera-box#1602). On other PCs it stays open until it is agreed per PC.

## 5. Writing and logging

- Every dcontroller `PUT` is an explicit, confirmed change in dcontroller's UI, logged with who, the state before, the state asked and the state read back.
- The service logs every change it applied, with its caller.
- A write may need a bearer token. The service keeps it in a root-only file, dcontroller keeps it in a root-only file on the venue PC, and both come from the secret store. A token is never logged and never shown in a UI.

- Before an install, a restart or a test on the rig a project asks the venue's dcontroller, `GET /api/events`: while `stop` is true (an event runs, its preparation included, or a production still does) nothing is developed on the rig and no new version goes in. dcontroller tells every project of the rig of each change of the plan by itself.

## 6. Discovery

The list of what to read lives in dcontroller's config on each site box: one `host:port` per service, or a machine service's address. It never lives in code. A service never hard-codes another service's address.

## 7. How dcontroller treats an older service

- No `machine`: the Map groups it by an exact address match or by the operator's join (dcontroller#260 step 1).
- No `state`: dcontroller treats it as on and offers no switch.
- No answer: dcontroller shows it as unreachable, from its config entry.
