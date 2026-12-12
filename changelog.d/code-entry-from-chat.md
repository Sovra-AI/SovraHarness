- **Starting a coding project from chat understands everyday words and the
  conversation.** "I want to start a new coding project", "let's code", "program my
  Arduino" and "take me to the coding page" now open Code. So does "start a new project
  on it" just after the chat talked about your Raspberry Pi; before, that stayed in
  chat. Code still asks where to save first, and the new project is set up for that
  board: the most recently discussed Pi in the recent conversation, or your only
  paired one when the conversation hasn't identified a different Pi, with its real
  address. If a Pi was named but not paired in the chat, Sovra doesn't guess another
  paired device.
  Talk that only mentions code ("I used a Mac to build them both", "how do I start a
  project?") stays in chat. When the chat helper understands you want to make software
  in words Sovra didn't catch, its reply gets an **Open in Code** button. `/code` words
  and the Pi card's **Build a project** button take the same path; the button used to
  write code in chat instead. These paths use the same recent-board rules and never
  guess a different paired Pi when the chat names an unpaired one.
