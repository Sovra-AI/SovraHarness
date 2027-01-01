- **Code is getting a Cockpit: the one session that needs you, in front.** The
  rules behind it are in place and tested; the screen itself follows. A decision
  (Allow once, Always allow, Deny, an answer) waits 5 seconds with **Cancel**
  before it is sent, while the next session that waits comes in front. A new
  request never takes the screen while you type or while another session is in
  front; it shows as one line instead. A key pressed in the moment after the
  screen moved answers nothing, and nothing is sent for a request that was
  already answered elsewhere. Words you typed for an answer that could not be
  sent come back to the message box with a line that says why, and a request you
  just answered is not offered a second time.
- **Code has a Cockpit tab.** **Code → Cockpit**, `/cockpit`, or **See which coding
  session needs you** on Skills opens it for the project in front. The title row
  names the project and its branch and counts the sessions that need an answer, are
  stuck, have failing checks or are ready; pressing a count shows the first one.
  Under it every session of the project is listed in number order, with the one
  that has waited longest for you in front. The tab shows how many wait. The rest
  of the page (the request, the changes, the message box) follows. Phone apps that
  read the Code page see one more button, **Cockpit**; the fixtures in
  `crates/sovra-ui/tests/fixtures/phone/` are rewritten.
- **The Cockpit keeps up when you come back to it, and says what it sent.** Returning
  to the Cockpit looks at the sessions again, so one that was archived or answered
  on another page is no longer in front. A decision that is sent because you left
  the page or changed project is said above the page you went to ("Sent: Allow
  once for #1 Claude."), and is sent rather than dropped when the project changes
  first. With another tab in front nothing comes in front and the keyboard stays
  where you are typing. Before any project exists, Code's shortcuts keep working on
  the Cockpit. A long branch name is cut so the project's name stays readable, and
  a narrow window still shows how many sessions wait in other projects. Words a
  shortcut or a phone puts into the open session's message box open that
  conversation instead of waiting unseen behind the Cockpit.
- **The Cockpit shows the session in front and what it needs decided.** Under the
  row of sessions stands the one that has waited longest: who it is and on which
  model, how long it has waited, the folder and branch it works in, its goal and
  the last thing you told it, and "Needs you 1 of 3" with previous and next. Its
  card shows the exact request, never shortened, with why Sovra asks and the
  change it would make, and the answers **Allow once**, **Always allow**, **Tell
  it what to do instead** and **Deny**. A question with a few answers is answered
  with one press; a stuck session offers **Give a hint** and **Leave it for now**;
  an interrupted one **Carry on** and **Leave it**; a finished one says whether its
  changes are saved and offers **Save changes** under a message proposed from its
  goal, and **Bring into project** for a session that worked in its own copy. An
  answer is held 5 seconds before it is sent, and one pressed in the moment after
  the screen moved to another session is not taken. **More** opens the full
  conversation or the Sessions list. The message box these cards point to, the
  line that cancels a held answer, the files beside the card and the conversation
  under it follow.
- **Tell it what to do instead, from a session's card on Sessions, opens the
  conversation with its other choices showing.** They stayed folded before.
