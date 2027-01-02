# Who works in a set: the contract for programs (#406)

mcontrol keeps a lock for each set of the venue that only one may work in at a time. At SNV: `band-live` (the band's Ableton with AbleSet, which drives it) and `master-live` (the hall's mix: master-mixer from 3.1.2027 on, #480; until then, and as its way back, the master's Ableton), both on the hall's sound computer. A restart of that computer or of its driver needs both. The rig's release test takes `master-live` while it has the rig (`zbynekdrlik/mcontrol`, #437): its tones go through that set. It asks for the longest a test may take, 95 minutes or 117 with YouTube, so it gets none when an event begins within them, and gives it back as soon as its tones are off, as a rule after 15 to 40.

People come first (owner, 28.12.2026). A person (the sound engineer, the owner) takes a lock at once, whoever has it, and it has no end: only a person's press gives it back. An event of the plan (`GET /api/events`) holds every lock by itself, from its start to its end.

At SNV: `https://dcontroller.newlevel.media/api/locks`, by that name with no login on the venue's network and from dev1.

## Read it: `GET /api/locks`

```json
{"now": 1798456860, "next_event": 1798732800, "locks": [
  {"id": "band-live", "name": "Band Ableton", "machine": "foh-snv", "state": "person",
   "holder": {"who": "sound engineer", "reason": "fohmixer tablet", "since": 1798456860, "until": null},
   "leaving": {"who": "zbynekdrlik/dasio", "reason": "driver 1.0.23", "since": 1798456000, "until": 1798457800}}]}
```

| `state` | Who has it | May a program work there |
|---|---|---|
| `free` | nobody | only after it took the lock |
| `person` | a person, `until` null: no end | no |
| `event` | the people in the hall, by the plan (`until` null: a production runs past its event) | no |
| `program` | `holder.who` = `<owner>/<repo>` | only that one |

`leaving` is a program whose lock a person or an event took and which has not given it back yet.

**No answer, an error or an answer that does not read is never `free`.** Right after mcontrol starts the answer is an error until it knows whether a production runs: a second as a rule, at most two minutes when the service that says it is silent. Ask again every second; only 10 s without an answer are a reason to stop. A venue with nothing to lock answers `"locks": []`.

## A program

1. `POST /api/locks/take` `{"locks": ["band-live"], "who": "zbynekdrlik/dasio", "reason": "driver 1.0.23", "minutes": 30}`: all the named locks or none, for 1 to 240 minutes.
   - `200 {"lease": "…", "until": 1798458660}`
   - `409 {"why": "Band Ableton is held by sound engineer: …", "lock": {…}}`: somebody has one of them, or an event begins inside the minutes.
   - `400` or `422` and words: the request itself is wrong.
2. Read the lock before each thing done in the set, and at least every 10 s while at work there. `state` is `program`, `holder.who` is you and `holder.until` is the `until` you were given: go on (another run of the same project has another `until`). Anything else: stop, put back what a few seconds allow, and give the lock back.
3. `POST /api/locks/give` `{"lease": "…"}` as soon as the work is over, also after a failure: `{"given": true}`, or `false` when it was over already. A lock nobody gives back is free when its minutes are over. A hold is not made longer: give it back and take it again. Without its lease a hold cannot be given back and its own project gets `409` too, so keep the lease where a crash does not lose it, or ask for few minutes.

**A release test that waits for your lock tells you so** (#442): a message from `mcontrol` in the peer channel, once per hold, when nothing but the set is in the test's way and your hold has more than 10 minutes left. Bring the work to a safe point, give the lock back and take it again when the test has given it back: it looks every 20 s, so one who gives and takes at once has not let it in. Who cannot stop goes on; the test is asked for again later.

When a person gives the lock back while the program has not, it is the program's again until its minutes are over. A program that gave it back takes it anew.

## A person

Take: `POST /api/locks/person` `{"lock": "band-live", "held": true, "who": "sound engineer", "by": "fohmixer tablet"}`. `by` says where it was pressed. A lock another person has already stays theirs: the answer says whose it is.

Give back: the same with `"held": false` and `"since"`, the `holder.since` that was on the screen. `409` and words when the hold is another one by now, so a screen that is behind never ends another person's.

`200` is the locks as they stand after the press, for the screen; a program asks `GET /api/locks`. A press is stored also while the plan of events does not read; an error that begins `stored` says so.

Two places have the press: fohmixer's tablet page and mcontrol's page Events. A session writes it only on the owner's or the engineer's own word, and says so in `by` (`fohmixer's session, the owner's word`).

Every take, give and press is in mcontrol's Changes. The machine gateway (`fleet`) does not know these locks: it refuses by machine, not by program.
