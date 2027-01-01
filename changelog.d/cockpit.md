- **Code is getting a Cockpit: the one session that needs you, in front.** The
  rules behind it are in place and tested; the screen itself follows. A decision
  (Allow once, Always allow, Deny, an answer) waits 5 seconds with **Cancel**
  before it is sent, while the next session that waits comes in front. A new
  request never takes the screen while you type or while another session is in
  front; it shows as one line instead. A key pressed in the moment after the
  screen moved answers nothing, and nothing is sent for a request that was
  already answered elsewhere.
