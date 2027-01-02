# May this computer change now: the contract for updaters (#478)

The computers of both halls bring themselves to the pinned versions (owner, 1.1.2027, zbynekdrlik/mediabox#1791). Before one restarts a program it asks its hall's dcontroller, which knows the plan of events and the rig's lease, and holds itself for the few minutes, so that no test starts meanwhile.

Address: `https://dcontroller.newlevel.media` in each hall, by that name, no login on the hall's network. The names a hall knows are in its box's config (`[rig_test.computers]`).

## Ask: `GET /api/may-change/<computer>?who=<owner/name>`

```json
{"computer": "stream-snv", "may": true, "why": null, "until": 1798308000, "hold": null, "now": 1798293600}
{"computer": "cam2", "may": false, "why": "held by zbynekdrlik/restreamer: its release test", "until": 1798297200,
 "hold": {"who": "zbynekdrlik/restreamer", "reason": "its release test", "since": 1798290000, "until": 1798297200}, "now": 1798293600}
```

| `may` | `until` |
|---|---|
| `true`: nothing is in the way | until when: 2 hours before the next event, or the next booking of this computer; in hours booked for the asker their end; `null`: nothing in sight |
| `false`, and `why` in words | when that is over by the plan; `null`: nobody can say |

It is a no while an event or a production runs, from 2 hours before an event (#484; the plan's event begins with its preparation, a Sunday service at 08:00), and while somebody holds the computer or has it booked.

**In hours booked for the asker it is a yes** (#484), also within the 2 hours: whoever made the booking decided that hour. `who` is the project the booking is for (`zbynekdrlik/mediabox`), the same as in `take`; without it, or with another name, the booking is a no as for everybody. `until` is then the end of the booking, or what comes before it: the next event or somebody else's booking. An event or a production that runs and a hold of anybody stay a no, so the project does not hold the computer itself while its updater is to work.

**No answer, any status but 200 and an answer that does not read are a no too.** `404`: this hall has no such computer. `503` `{"why", "until"}`: the plan or the lease does not read now, also for up to two minutes after the box started while its hall's stream computer does not answer, and in Poprad while its line to dev1 is down. A stream computer that is switched off is no production.

The box does not see everything: a broadcast or a recording that no service says is for the computer itself to look at. Times are unix seconds.

## Take it and give it back

- `POST /api/may-change/<computer>/take` `{"minutes": 5, "who": "zbynekdrlik/mediabox", "reason": "vswitcher 1.14.4"}`, 1 to 15 minutes.
  - `200 {"lease": "…", "until": 1798293900}`: the computer is yours until then.
  - `409 {"why": "…", "until": …}`: something is in the way, or begins within the minutes. Ask again in some minutes; a refusal keeps no place in the line.
  - `400`: the request itself is wrong.
- `POST /api/may-change/give` `{"lease": "…"}` as soon as it is done, also after a failure: `200 {"given": true}`, `false` when it was over already.

It is a hold of the rig's ordinary lease (`rig/README.md`), so the release test, every project and the machine gateway respect it as any other. It needs no beat and ends by itself when its minutes are over, also when the computer died. It is not made longer: take few minutes, one program at a time. The cameras of a hall are one part of the lease, so one of them changes at a time.

## Switching a computer off

Poprad's computers go off after the service, when the last work is done. Before that read each one's answer: while its `hold` is not `null`, wait, at most until the hold's `until`. A `503` says nothing about a hold: wait 15 minutes, the longest one there is, from the last answer that said one.
