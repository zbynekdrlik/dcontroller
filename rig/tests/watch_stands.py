"""dcontroller#259 -- airuleset's two commands as the watches' tests stand them in, with the real ones' answers (read
and run 20.12.2026). Each notes its calls beside itself; `sessions` and `word` beside it say how it answers."""
from __future__ import annotations

PEER_STUB = r"""
import json, os, pathlib, signal, sys, time
here, to, text = pathlib.Path(__file__).parent, sys.argv[-1], sys.stdin.buffer.read().decode()
with (here / "peer-calls").open("a") as f:
    f.write(json.dumps({"args": sys.argv[1:], "text": text, "isolated": sys.flags.isolated}) + "\n")
how = json.loads((here / "sessions").read_text()).get(to, "offline")
if how == "kill":
    os.kill(os.getppid(), signal.SIGKILL)
if how == "hang":
    time.sleep(60)
print({"live": f"delivered to 1 {to} session(s)", "offline": f"{to} has no live session: only the owner starts sessions.",
       "no link": f"{to} is not linked with dcontroller (peer-links.json)"}.get(how, how), file=sys.stderr)
sys.exit(0 if how == "live" else 1)
"""
NOTIFY_STUB = r"""
import json, os, pathlib, signal, sys, time
here = pathlib.Path(__file__).parent
with (here / "notify-calls").open("a") as f:
    f.write(json.dumps(sys.argv[1:]) + "\n")
word, code = (here / "word").read_text().split()
if word == "hang":
    time.sleep(60)
if word == "kill":
    os.kill(os.getppid(), signal.SIGKILL)
print("clear-owner-notice" if "--clear-owner-notice" in sys.argv and code == "0" else word)
sys.exit(int(code))
"""
