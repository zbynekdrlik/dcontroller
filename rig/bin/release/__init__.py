"""dcontroller#259 -- the parts of the release test (rig_release.py runs them), one module a part:

  box          one command on a machine of the venue, one paced copy from it
  painter      the test camera's painter and its marker are proved, its marker log is read
  tones        the two quiet tones under the marker, asked for and taken off; what they say of the recorded sound
  live_lock    the sets the tones go through, taken at the venue's dcontroller and given back (docs/work-locks.md)
  cuts         vswitcher on the strih: the marker's code, the crew's NDI, the cuts, the recording, everything back
  stream_obs   the stream PC's OBS: its marker, its recording and what it sends (a command of its own, as obs_outputs.py is)
  stream_streamer  the same where streamer has the PC; outcome = how the commands of both end
  decode       the recordings copied to this machine, decoded and merged by vstack's recording-verdict, the evidence kept
  judge        every gate with its figure and its limit
  program_audio_tones   camera-box's judge of the steady tones (../PROVENANCE.md)

A module's decisions are pure; what reaches a machine goes through the runner's Ports, so a test replaces it."""
