# Who works in a set: the contract for programs (#406)

dcontroller keeps a lock for each set of the venue that only one may work in at a time. At SNV: `band-live` (the band's Ableton with AbleSet, which drives it) and `master-live` (the master's Ableton), both on the hall's sound computer. A restart of that computer or of its driver needs both.

People come first (owner, 28.12.2026). A person (the sound engineer, the owner) takes a lock at once, whoever has it, and it has no end: only a person's press gives it back. An event of the plan (`GET /api/events`) holds every lock by itself, from its start to its end.

At SNV: `https://dcontroller.newlevel.media/api/locks`, on the venue's network with no login.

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

**No answer, an error or an answer that does not read is never `free`.**

## A program

1. `POST /api/locks/take` `{"locks": ["band-live"], "who": "zbynekdrlik/dasio", "reason": "driver 1.0.23", "minutes": 30}`: all the named locks or none, for 1 to 240 minutes.
   - `200 {"lease": "…", "until": 1798458660}`
   - `409 {"why": "Band Ableton is held by sound engineer: …", "lock": {…}}`: somebody has one of them, or an event begins inside the minutes.
   - `400` and words: the request itself is wrong.
2. Read the lock before each thing done in the set, and at least every 10 s while at work there. `state` is `program` and `holder.who` is you: go on. Anything else: stop, put back what a few seconds allow, and give the lock back.
3. `POST /api/locks/give` `{"lease": "…"}` as soon as the work is over, also after a failure: `{"given": true}`, or `false` when it was over already. A lock nobody gives back is free when its minutes are over.

When a person gives the lock back while the program has not, it is the program's again until its minutes are over. A program that gave it back takes it anew.

## A person

`POST /api/locks/person` `{"lock": "band-live", "held": true, "who": "sound engineer", "by": "fohmixer tablet"}` takes it, `"held": false` gives it back; the answer is the locks as they stand after. `by` says where it was pressed. A second press the same way changes nothing.

Two places have the press: fohmixer's tablet page and dcontroller's page Events. A session writes it only on the owner's or the engineer's own word, and says so in `by` (`fohmixer's session, the owner's word`).

Every take, give and press is in dcontroller's Changes. The machine gateway (`fleet`) does not know these locks: it refuses by machine, not by program.
